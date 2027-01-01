//! Experimental Ampere GA10x relocation (`ampere-relocated-v1`).
//!
//! GA102-GA107 load the same GSP firmware receiver as AD10x (512 KiB counted from the
//! legacy image). The payload keeps the bank prefix, legacy image, and contiguous `E0`
//! images while dropping the EFI image and trailing bank bytes so the logical view stays
//! byte-identical at bias 0 without modifying any byte inside any image.

use crate::errors::{VbiosError, VbiosResult};
use crate::families::{is_ga100, Family};
use crate::rom::ada_relocation::recipe::{
    self, format_py_str_list, read_u32, ChainImage, PointerOffsets, ProofChainImage, RecipeBitToken, RelocationError,
    RelocationResult, POINTER_FIELDS, RECEIVER_LIMIT,
};
use crate::rom::ada_relocation::v2::{run_common_probe, strip_offsets, SemanticProbeError, PROBES};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Canonical representation name for Ampere GA10x relocation.
pub const REPRESENTATION: &str = "ampere-relocated-v1";
/// Audited GSP receiver limit (512 KiB).
pub const GSP_LIMIT: usize = RECEIVER_LIMIT;
/// Ampere power policy roles verified by [`semantic_probes`].
pub const POLICY_ROLES: &[&str] = &[
    "slot_power",
    "slot_current",
    "input_current",
    "connector_power",
    "connector_current",
    "connector_sum",
    "nvvdd_current",
];
/// Additional logical BIT pointer fields observed on the GA10x corpus.
pub const EXTRA_POINTER_FIELDS: &[(char, usize)] = &[('u', 0x0D), ('i', 0x58), ('B', 0x21)];

/// Source chain summary entry in [`AmpereVerifyProof`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceChainImage {
    #[serde(rename = "type")]
    pub image_type: u8,
    pub start: usize,
    pub length: usize,
}

/// Byte counts dropped when forming an `ampere-relocated-v1` payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedBytes {
    pub efi_bytes: usize,
    pub after_chain_bytes: usize,
}

/// Verification proof returned by [`verify_payload`] and [`relocate`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AmpereVerifyProof {
    pub chain: Vec<ProofChainImage>,
    pub source_chain: Vec<SourceChainImage>,
    pub gsp_bytes: usize,
    pub gsp_limit: usize,
    pub dropped: DroppedBytes,
    pub checks: Vec<String>,
    pub pointer_fields_checked: usize,
    pub preexisting_signatures_tolerated: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic_probes: Option<Map<String, Value>>,
}

/// Host-loader chain walk allowing only legacy [+ one EFI image] + one or more `E0` images.
pub fn walk(blob: &[u8], legacy_start: usize) -> RelocationResult<Vec<ChainImage>> {
    let images = recipe::walk_chain(blob, legacy_start)?;
    let types: Vec<u8> = images.iter().map(|i| i.image_type).collect();
    let data = if types.get(1) == Some(&3) {
        &types[2..]
    } else {
        &types[1..]
    };
    if types[0] != 0 || data.is_empty() || data.iter().any(|&t| t != 0xE0) {
        let formatted: Vec<String> = types.iter().map(|t| format!("'{t:#x}'")).collect();
        return Err(RelocationError::new(format!(
            "chain is not legacy [+ EFI] + NPDS images: [{}]",
            formatted.join(", ")
        )));
    }
    Ok(images)
}

/// Collects nonzero values of known BIT pointer fields (`P`/`C`/`M` extents follow token size)
/// plus [`EXTRA_POINTER_FIELDS`].
pub fn pointer_fields(
    view: &[u8],
    tokens: &BTreeMap<char, RecipeBitToken>,
) -> RelocationResult<BTreeMap<String, usize>> {
    let mut fields = BTreeMap::new();
    for spec in POINTER_FIELDS {
        let Some(token) = tokens.get(&spec.token) else {
            continue;
        };
        if token.version != spec.version {
            return Err(RelocationError::new(format!(
                "BIT token {} version {} is not {}",
                spec.token, token.version, spec.version
            )));
        }
        match spec.offsets {
            PointerOffsets::All => {
                let mut off = 0usize;
                while off + 4 <= token.size {
                    let value = read_u32(view, token.data + off)? as usize;
                    if value != 0 {
                        fields.insert(format!("{}+{off:#x}", spec.token), value);
                    }
                    off += 4;
                }
            }
            PointerOffsets::From5 => {
                let mut off = 5usize;
                while off + 4 <= token.size {
                    let value = read_u32(view, token.data + off)? as usize;
                    if value != 0 {
                        fields.insert(format!("{}+{off:#x}", spec.token), value);
                    }
                    off += 4;
                }
            }
            PointerOffsets::Explicit(list) => {
                let max_off = list.iter().copied().max().unwrap_or(0);
                if max_off + 4 > token.size {
                    return Err(RelocationError::new(format!(
                        "BIT token {} is too short for its pointer fields",
                        spec.token
                    )));
                }
                for &off in list {
                    let value = read_u32(view, token.data + off)? as usize;
                    if value != 0 {
                        fields.insert(format!("{}+{off:#x}", spec.token), value);
                    }
                }
            }
        }
    }
    for &(tid, off) in EXTRA_POINTER_FIELDS {
        if let Some(token) = tokens.get(&tid) {
            if off + 4 <= token.size {
                let value = read_u32(view, token.data + off)? as usize;
                if value != 0 {
                    fields.insert(format!("{tid}+{off:#x}"), value);
                }
            }
        }
    }
    Ok(fields)
}

/// Re-derives the source logical view and verifies `payload` against it.
pub fn verify_payload(bank: &[u8], payload: &[u8], legacy_start: usize) -> RelocationResult<AmpereVerifyProof> {
    verify_payload_with_limit(bank, payload, legacy_start, GSP_LIMIT)
}

/// Variant of [`verify_payload`] accepting an explicit `gsp_limit` for deterministic fit tests.
pub fn verify_payload_with_limit(
    bank: &[u8],
    payload: &[u8],
    legacy_start: usize,
    gsp_limit: usize,
) -> RelocationResult<AmpereVerifyProof> {
    let source = walk(bank, legacy_start)?;
    let (view, _, legacy_length) = recipe::logical_view(bank, &source)?;
    if view.len() > gsp_limit {
        return Err(RelocationError::does_not_fit(format!(
            "the legacy and NPDS images alone are {} bytes",
            view.len()
        )));
    }
    if payload.get(..legacy_start) != bank.get(..legacy_start) {
        return Err(RelocationError::new("bank prefix differs from the source bank"));
    }
    if payload.get(legacy_start..) != Some(view.as_slice()) {
        return Err(RelocationError::new("payload differs from the source logical view"));
    }
    let images = walk(payload, legacy_start)?;
    let expected_shape: Vec<(u8, usize)> = source
        .iter()
        .filter(|i| i.image_type != 3)
        .map(|i| (i.image_type, i.length))
        .collect();
    let actual_shape: Vec<(u8, usize)> = images.iter().map(|i| (i.image_type, i.length)).collect();
    if actual_shape != expected_shape {
        return Err(RelocationError::new(
            "payload chain shape differs from the source legacy and NPDS images",
        ));
    }
    let (view2, bias, _) = recipe::logical_view(payload, &images)?;
    if bias != 0 || view2 != view {
        return Err(RelocationError::new("payload logical view or bias is wrong"));
    }
    let sums: Vec<u8> = images
        .iter()
        .map(|i| {
            payload[i.start..i.start + i.length]
                .iter()
                .fold(0u8, |acc, &b| acc.wrapping_add(b))
        })
        .collect();
    if sums.iter().any(|&s| s != 0) {
        return Err(RelocationError::new(format!("image checksums are not zero: {sums:?}")));
    }
    let pci_id = read_u32(bank, source[0].ds + 4)?;
    if recipe::host_parser(payload, pci_id) != Some(legacy_start) {
        return Err(RelocationError::new("host loader parser rejects the payload"));
    }

    let (_, tokens) = recipe::parse_bit(&view, legacy_length)?;
    let mut fields = pointer_fields(&view, &tokens)?;
    for (&tid, t) in &tokens {
        if t.data != 0 {
            fields.insert(format!("{tid} data"), t.data);
        }
    }
    let beyond: Vec<&str> = fields
        .iter()
        .filter(|(_, &value)| value >= view.len())
        .map(|(name, _)| name.as_str())
        .collect();
    if !beyond.is_empty() {
        let sample: Vec<&str> = beyond.into_iter().take(8).collect();
        return Err(RelocationError::new(format!(
            "BIT pointers reach past the {}-byte logical view, into bytes the payload drops: {}",
            view.len(),
            format_py_str_list(&sample)
        )));
    }

    let starts: Vec<usize> = images[1..].iter().map(|i| i.start - legacy_start).collect();
    let (fake, tolerated) = recipe::unexpected_signatures(&view, &view, &starts, true);
    if !fake.is_empty() {
        let hexes: Vec<String> = fake.iter().map(|o| format!("{o:#x}")).collect();
        return Err(RelocationError::new(format!(
            "unexpected image signatures at logical {}",
            format_py_str_list(&hexes)
        )));
    }

    let efi_bytes = source.get(1).filter(|i| i.image_type == 3).map_or(0, |i| i.length);
    let end = source.last().unwrap().start + source.last().unwrap().length;
    Ok(AmpereVerifyProof {
        chain: images
            .iter()
            .map(|i| ProofChainImage {
                image_type: i.image_type,
                start: i.start,
                length: i.length,
                last: i.last,
            })
            .collect(),
        source_chain: source
            .iter()
            .map(|i| SourceChainImage {
                image_type: i.image_type,
                start: i.start,
                length: i.length,
            })
            .collect(),
        gsp_bytes: view.len(),
        gsp_limit,
        dropped: DroppedBytes {
            efi_bytes,
            after_chain_bytes: bank.len() - end,
        },
        checks: vec![
            "payload equals bank prefix + source logical view".to_string(),
            "chain legacy + NPDS, bias 0".to_string(),
            "image checksums zero".to_string(),
            "host loader parser selects the legacy image".to_string(),
            "one BIT header".to_string(),
            "known BIT pointers inside the logical view".to_string(),
            "no unexpected image signatures".to_string(),
        ],
        pointer_fields_checked: fields.len(),
        preexisting_signatures_tolerated: tolerated,
        semantic_probes: None,
    })
}

/// Compares `TableRom` readings of `source` against `payload` parsed at bias 0.
pub fn semantic_probes(
    source: &TableRom,
    payload: &[u8],
    legacy_ds: usize,
) -> Result<Map<String, Value>, SemanticProbeError> {
    let mut scratch = payload.to_vec();
    let flag_at = legacy_ds
        .checked_add(0x15)
        .ok_or_else(|| RelocationError::new("legacy PCIR flag offset overflow"))?;
    if flag_at >= scratch.len() {
        return Err(RelocationError::new("legacy PCIR flag outside payload").into());
    }
    scratch[flag_at] |= 0x80;
    let relocated = TableRom::parse(scratch, "<relocated payload>", Family::Ampere)?;

    let mut result = Map::new();
    for &name in PROBES {
        let before = match run_common_probe(source, name) {
            Ok(v) => v,
            Err(exc) => {
                result.insert(
                    name.to_string(),
                    Value::String(format!("not parsed ({exc}); bytes verified only")),
                );
                continue;
            }
        };
        let after = run_common_probe(&relocated, name)?;
        if strip_offsets(after) != strip_offsets(before) {
            return Err(RelocationError::new(format!("{name} readings differ in the payload")).into());
        }
        result.insert(name.to_string(), Value::String("equal".to_string()));
    }
    for &role in POLICY_ROLES {
        let label = format!("ampere_policies({role})");
        let before = match source.ampere_policies(role) {
            Ok(rows) => serde_json::to_value(rows).expect("AmperePolicy serialization is infallible"),
            Err(exc) => {
                result.insert(label, Value::String(format!("not parsed ({exc}); bytes verified only")));
                continue;
            }
        };
        let after_rows = relocated.ampere_policies(role)?;
        let after = serde_json::to_value(after_rows).expect("AmperePolicy serialization is infallible");
        if strip_offsets(after) != strip_offsets(before) {
            return Err(RelocationError::new(format!("{label} readings differ in the payload")).into());
        }
        result.insert(label, Value::String("equal".to_string()));
    }
    Ok(result)
}

/// Exports the normalized primary bank of a GA102-GA107 image (`ampere-relocated-v1`).
pub fn relocate(bank_parser: &TableRom) -> VbiosResult<(Vec<u8>, AmpereVerifyProof)> {
    relocate_with_limit(bank_parser, GSP_LIMIT)
}

/// Variant of [`relocate`] with an explicit `gsp_limit` for deterministic fit-failure tests.
pub fn relocate_with_limit(bank_parser: &TableRom, gsp_limit: usize) -> VbiosResult<(Vec<u8>, AmpereVerifyProof)> {
    let legacy = bank_parser.legacy();
    if bank_parser.family() != Family::Ampere || is_ga100(legacy.device) {
        return Err(VbiosError::new(
            "UNREVIEWED_RELOCATION_SOURCE",
            format!("{REPRESENTATION} applies only to Ampere GA102-GA107 images"),
        ));
    }
    let bank = bank_parser.blob();
    let start = legacy.start;

    let map_recipe_err = |exc: RelocationError| match exc {
        RelocationError::DoesNotFit(msg) | RelocationError::LaptopDoesNotFit(msg) => VbiosError::new(
            "RELOCATION_DOES_NOT_FIT",
            format!("this Ampere image does not fit the {gsp_limit}-byte GSP limit: {msg}"),
        ),
        RelocationError::Error(msg) => VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!("experimental Ampere relocation refused: {msg}"),
        ),
    };

    let images = walk(bank, start).map_err(map_recipe_err)?;
    let data: Vec<&ChainImage> = images.iter().filter(|i| i.image_type == 0xE0).collect();
    let legacy_end = start + images[0].length;
    let data_start = data[0].start;
    let data_last = data.last().unwrap();
    let data_end = data_last.start + data_last.length;

    let mut payload = Vec::with_capacity(legacy_end + (data_end - data_start));
    payload.extend_from_slice(&bank[..legacy_end]);
    payload.extend_from_slice(&bank[data_start..data_end]);

    let mut proof = verify_payload_with_limit(bank, &payload, start, gsp_limit).map_err(map_recipe_err)?;
    let probes = semantic_probes(bank_parser, &payload, images[0].ds).map_err(|err| match err {
        SemanticProbeError::Format(f) => VbiosError::from(f),
        SemanticProbeError::Relocation(r) => map_recipe_err(r),
    })?;
    proof.semantic_probes = Some(probes);

    Ok((payload, proof))
}
