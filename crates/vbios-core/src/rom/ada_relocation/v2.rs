//! Experimental general Ada relocation (`ada-relocated-v2`).
//!
//! Layout pins are derived directly from the normalized Ada primary bank, including
//! reclaiming the unused `FWSEC_DBG` falcon ucode slot for `R_TAIL` on Ada laptop images
//! whose `R_TAIL` does not fit the legacy zero area.

use crate::errors::{FormatError, VbiosError, VbiosResult};
use crate::families::Family;
use crate::rom::ada_relocation::recipe::{
    self, RelocationError, RelocationPlan, VerifyProof, DEST_END_MARGIN, RECEIVER_LIMIT,
};
use crate::rom::tables::TableRom;
use serde_json::{Map, Value};

/// Canonical representation name for general Ada relocation.
pub const REPRESENTATION: &str = "ada-relocated-v2";
/// Audited GSP receiver limit (512 KiB).
pub const GSP_LIMIT: usize = RECEIVER_LIMIT;
/// Parser probes compared before and after relocation.
pub const PROBES: &[&str] = &[
    "power_rows",
    "notebook_base_tgp",
    "clock_ranges",
    "rail_limits",
    "rail_equations",
    "fan_coolers",
];

/// Error returned by [`semantic_probes`], distinguishing format errors from relocation mismatches.
#[derive(Debug, Clone, PartialEq)]
pub enum SemanticProbeError {
    Format(FormatError),
    Relocation(RelocationError),
}

impl From<FormatError> for SemanticProbeError {
    fn from(err: FormatError) -> Self {
        Self::Format(err)
    }
}

impl From<RelocationError> for SemanticProbeError {
    fn from(err: RelocationError) -> Self {
        Self::Relocation(err)
    }
}

/// Strips file-position keys (`*offset`, `*offsets`, and `rail_entry`) from serialized parser output.
pub fn strip_offsets(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if k.ends_with("offset") || k.ends_with("offsets") || k == "rail_entry" {
                    continue;
                }
                out.insert(k, strip_offsets(v));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(strip_offsets).collect()),
        other => other,
    }
}

/// Evaluates one named probe from [`PROBES`] on `rom` and serializes it to JSON.
pub(crate) fn run_common_probe(rom: &TableRom, name: &str) -> Result<Value, FormatError> {
    let value = match name {
        "power_rows" => serde_json::to_value(rom.power_rows()?),
        "notebook_base_tgp" => serde_json::to_value(rom.notebook_base_tgp()?),
        "clock_ranges" => serde_json::to_value(rom.clock_ranges()?),
        "rail_limits" => serde_json::to_value(rom.rail_limits()?),
        "rail_equations" => serde_json::to_value(rom.rail_equations()?),
        "fan_coolers" => serde_json::to_value(rom.fan_coolers()?),
        _ => return Err(FormatError::new(format!("unknown semantic probe {name}"))),
    };
    Ok(value.expect("TableRom probe serialization is infallible"))
}

/// Compares `TableRom` readings of `source` against the relocated `payload`.
///
/// When `source` has an EFI image, that EFI image is reinserted in memory so the table
/// parser restores the source logical-to-file mapping. An EFI-less source is parsed as is.
pub fn semantic_probes(
    source: &TableRom,
    plan: &RelocationPlan,
    payload: &[u8],
) -> Result<Map<String, Value>, SemanticProbeError> {
    let start = plan.pins.legacy_start;
    let legacy_length = plan.legacy_length;
    let split = start + legacy_length;
    let efi = source.efi();
    let rebuilt = match efi {
        None => payload.to_vec(),
        Some(efi_img) => {
            if split > payload.len() {
                return Err(RelocationError::new("payload shorter than legacy image").into());
            }
            let efi_bytes = &source.blob()[efi_img.start..efi_img.end];
            let mut buf = Vec::with_capacity(payload.len() + efi_bytes.len());
            buf.extend_from_slice(&payload[..split]);
            buf.extend_from_slice(efi_bytes);
            buf.extend_from_slice(&payload[split..]);
            buf
        }
    };
    let relocated = TableRom::parse_with_options(rebuilt, "<relocated payload>", Family::Ada, efi.is_none())?;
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
            return Err(RelocationError::new(format!("{name} readings differ after relocation")).into());
        }
        result.insert(name.to_string(), Value::String("equal".to_string()));
    }
    Ok(result)
}

/// Relocates the normalized primary bank of an Ada image (`ada-relocated-v2`), returning `(payload, proof)`.
pub fn relocate(bank_parser: &TableRom) -> VbiosResult<(Vec<u8>, VerifyProof)> {
    relocate_with_margin(bank_parser, DEST_END_MARGIN)
}

/// Variant of [`relocate`] with an explicit `dest_end_margin` for deterministic fit-failure tests.
pub fn relocate_with_margin(bank_parser: &TableRom, dest_end_margin: usize) -> VbiosResult<(Vec<u8>, VerifyProof)> {
    if bank_parser.family() != Family::Ada {
        return Err(VbiosError::new(
            "UNREVIEWED_RELOCATION_SOURCE",
            "Ada relocation applies only to Ada images",
        ));
    }
    let bank = bank_parser.blob();
    let legacy_start = bank_parser.legacy().start;

    let map_recipe_err = |exc: RelocationError| {
        match exc {
        RelocationError::LaptopDoesNotFit(msg) => VbiosError::new(
            "RELOCATION_DOES_NOT_FIT",
            format!(
                "this Ada laptop image cannot be relocated under the {GSP_LIMIT}-byte GSP limit, even with its unused FWSEC_DBG firmware slot: {msg}"
            ),
        ),
        RelocationError::DoesNotFit(msg) => VbiosError::new(
            "RELOCATION_DOES_NOT_FIT",
            format!("this Ada image cannot be relocated under the {GSP_LIMIT}-byte GSP limit: {msg}"),
        ),
        RelocationError::Error(msg) => VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!("experimental Ada relocation refused: {msg}"),
        ),
    }
    };

    let pins = recipe::derive_pins(bank, legacy_start).map_err(map_recipe_err)?;
    let plan = recipe::plan_for_with_margin(bank, Some(&pins), dest_end_margin).map_err(map_recipe_err)?;
    let payload = recipe::render(&plan, bank).map_err(map_recipe_err)?;
    let mut proof = recipe::verify_payload(bank, &payload, Some(&pins)).map_err(map_recipe_err)?;
    let probes = semantic_probes(bank_parser, &plan, &payload).map_err(|err| match err {
        SemanticProbeError::Format(f) => VbiosError::from(f),
        SemanticProbeError::Relocation(r) => map_recipe_err(r),
    })?;
    proof.semantic_probes = Some(probes);

    if payload.len().saturating_sub(legacy_start) > GSP_LIMIT {
        return Err(VbiosError::new(
            "RELOCATION_DOES_NOT_FIT",
            "relocated payload exceeds the GSP limit",
        ));
    }
    Ok((payload, proof))
}
