//! Immutable offline edits, dry-run manifests, inspection, normalization, and no-overwrite publication.

use crate::editor::registry::common::{
    celsius_text, fan_stop_accepted, fan_stop_parameters, format_g, fxp_percent, rel_above_alt, value_to_decimal,
    ADVANCED_SEMANTICS, BATTERY_LIMIT_SEMANTICS, DNOTIFIER_SEMANTICS, DRAM_POINT_SEMANTICS, FACTORY_SEMANTICS,
    FAN_ZERO_RPM_BITS, FAN_ZERO_RPM_POWER_FLOOR, FAN_ZERO_RPM_POWER_SEMANTICS, FAN_ZERO_RPM_TEMP_CEILING,
    FAN_ZERO_RPM_TEMP_FLOOR, FIXED_SEMANTICS, FOLLOW_OV_SEMANTICS, FOLLOW_OV_VOLTAGE_SEMANTICS, GPC_CURVE_SEMANTICS,
    LPWR_ENABLED_ENTRIES, MAX_TEMP_SEMANTICS, PERF_CF_CONTROLLERS, REL_FLOOR_SEMANTICS, RUNTIME_LIMIT_SEMANTICS,
    RUNTIME_OFFSETS_SEMANTICS, VMIN_FIXED_SEMANTICS, VMIN_SEMANTICS, ZERO_RPM_PAIR_SEMANTICS,
};
use crate::editor::registry::{default_registry, REVIEWED_RESOLVERS};
use crate::editor::types::{
    EditResult, FieldBinding, FieldChanges, FieldDescriptor, FieldRegistry, LoaderSidecarResult, PackError,
    SavePublication, SaveTarget, SaveWithLoadersPublication, StoredValue,
};
use crate::errors::{VbiosError, VbiosResult};
use crate::families::{architecture, Family, GA100_DEVICE_IDS};
use crate::rom::ada_relocation;
use crate::rom::ampere_relocated;
use crate::rom::blackwell::{
    PowerProfileField, FAN_POLICY_FLAG_OFFSET, LPWR_TABLES, PERF_CF_CONTROLLERS as PERF_CF_TABLE_SPEC,
    PERF_CF_POLICIES as PERF_CF_POLICIES_SPEC,
};
use crate::rom::image::{backend, hex_encode, load as rom_load, metadata, sha256_hex, BiosImage, RomBackend};
use crate::rom::structure::scan_images;
use crate::rom::tables::{checksum_tail, TableRom, ADVANCED_TABLES, PROFILE_BYTES};
use crate::rom::turing;
use rust_decimal::Decimal;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Explicit normalization representation identifiers.
pub const REPRESENTATION_ADA_RELOCATED_V1: &str = "ada-relocated-v1";
pub const REPRESENTATION_ADA_RELOCATED_V2: &str = "ada-relocated-v2";
pub const REPRESENTATION_AMPERE_RELOCATED_V1: &str = "ampere-relocated-v1";
pub const REPRESENTATION_TURING_E0_END_V1: &str = "turing-e0-end-v1";

/// All recognized explicit override representations for [`normalize`].
pub const KNOWN_REPRESENTATIONS: [&str; 4] = [
    REPRESENTATION_ADA_RELOCATED_V1,
    REPRESENTATION_ADA_RELOCATED_V2,
    REPRESENTATION_AMPERE_RELOCATED_V1,
    REPRESENTATION_TURING_E0_END_V1,
];

/// Maximum payload size sent from the legacy image accepted by GSP on Turing/Ampere/Ada loaders.
pub const LOADER_GSP_LIMIT: usize = 512 * 1024;

/// Fields that share the first unused VFE slot or REL/ALT/OV selectors with runtime voltage-offset hooks.
pub const HOOK_SEPARATE_FIELDS: [&str; 3] = [
    "gpc_curve_offset_mhz",
    "nvvdd_rel_alt_follow_ov",
    "nvvdd_rel_alt_follow_ov_mv",
];

/// Value semantics whose fields must always use their canonical reviewed binding.
const COMPLETE_BINDING_SEMANTICS: [&str; 21] = [
    VMIN_SEMANTICS,
    VMIN_FIXED_SEMANTICS,
    FOLLOW_OV_SEMANTICS,
    FOLLOW_OV_VOLTAGE_SEMANTICS,
    FIXED_SEMANTICS,
    REL_FLOOR_SEMANTICS,
    DRAM_POINT_SEMANTICS,
    GPC_CURVE_SEMANTICS,
    MAX_TEMP_SEMANTICS,
    RUNTIME_LIMIT_SEMANTICS,
    RUNTIME_OFFSETS_SEMANTICS,
    BATTERY_LIMIT_SEMANTICS,
    DNOTIFIER_SEMANTICS,
    FACTORY_SEMANTICS[0],
    FACTORY_SEMANTICS[1],
    ADVANCED_SEMANTICS[0],
    ADVANCED_SEMANTICS[1],
    ADVANCED_SEMANTICS[2],
    ADVANCED_SEMANTICS[3],
    ADVANCED_SEMANTICS[4],
    ADVANCED_SEMANTICS[5],
];

/// Canonical key -> preserved power-row attribute it may change.
const PRESERVATION_EXCEPTIONS: &[(&str, &str)] = &[
    ("power_min_w", "minimum_raw"),
    ("power_default_w", "default_raw"),
    ("notebook_base_tgp_w", "base_tgp"),
    ("power_battery_w", "battery_limit"),
    ("input_current_rated_ma", "default_raw"),
    ("nvvdd_output_ocp_rated_ma", "default_raw"),
    ("msvdd_output_ocp_rated_ma", "default_raw"),
    ("slot_power_rated_w", "default_raw"),
    ("slot_current_threshold_rated_ma", "default_raw"),
    ("nvvdd_power_threshold_rated_w", "default_raw"),
    ("input_current_policy7_limit_ma", "linked_limit"),
    ("connector_1_power_rated_w", "default_raw"),
    ("connector_2_power_rated_w", "default_raw"),
    ("connector_3_power_rated_w", "default_raw"),
    ("connector_4_power_rated_w", "default_raw"),
    ("connector_sum_power_rated_w", "default_raw"),
    ("connector_1_current_threshold_rated_ma", "default_raw"),
    ("connector_2_current_threshold_rated_ma", "default_raw"),
    ("connector_3_current_threshold_rated_ma", "default_raw"),
    ("connector_4_current_threshold_rated_ma", "default_raw"),
];

/// x86 filler tail (`cs: mov eax, eax` x6 + `0x8b`) accepted before the checksum byte on Ada/Ampere data images.
pub const X86_FILLER_TAIL: [u8; 19] = [
    0x2E, 0x8B, 0xC0, 0x2E, 0x8B, 0xC0, 0x2E, 0x8B, 0xC0, 0x2E, 0x8B, 0xC0, 0x2E, 0x8B, 0xC0, 0x2E, 0x8B, 0xC0, 0x8B,
];

/// Fields bound to a GB20x top-level override profile -> its `(policy, field)` entries.
const TOP_PROFILE_ENTRIES: &[(&str, &[(usize, &str)])] = &[
    (
        "power_max_w",
        &[
            (2, "maximum"),
            (7, "maximum"),
            (8, "maximum"),
            (2, "default"),
            (7, "default"),
        ],
    ),
    ("power_default_w", &[(8, "default")]),
    ("input_current_max_ma", &[(9, "maximum")]),
    ("input_current_rated_ma", &[(9, "default")]),
];

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Public entry points: load, inspect, inspect_image, normalize, edit, plan, save
// ---------------------------------------------------------------------------

/// Loads an immutable [`BiosImage`] from `path`.
pub fn load(path: impl AsRef<Path>) -> VbiosResult<BiosImage> {
    rom_load(path)
}

/// Recognizes the pinned `ada-relocated-v1` runtime payloads outside `backend()`.
fn recognize_relocated_payload(blob: &[u8]) -> Option<Map<String, Value>> {
    let recognized = ada_relocation::recognize_payload(blob).ok()??;
    match recognized.to_json() {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// Produces the full schema-v1 inspection report for `image` using the default field registry.
pub fn inspect_image(image: &BiosImage) -> Value {
    inspect_image_with(image, &default_registry())
}

/// Produces the full schema-v1 inspection report for `image` using an explicit [`FieldRegistry`].
pub fn inspect_image_with(image: &BiosImage, field_registry: &FieldRegistry) -> Value {
    let meta = metadata(image);
    let mut info = serde_json::to_value(&meta).expect("ImageMetadata serialization cannot fail");
    let obj = info.as_object_mut().expect("ImageMetadata serializes as object");

    let checksums: Vec<Value> = meta
        .pci_images
        .iter()
        .chain(meta.npds_images.iter())
        .map(|p| {
            let sum = image.blob()[p.start..p.end]
                .iter()
                .fold(0u8, |acc, &b| acc.wrapping_add(b));
            json!({
                "start": p.start,
                "end": p.end,
                "checksum": sum,
            })
        })
        .collect();

    obj.insert(
        "integrity".to_string(),
        json!({
            "valid": Value::Null,
            "image_checksums": checksums,
            "cryptographic_signature": "not verified",
            "scope": "raw image checksums only; full format unrecognized",
        }),
    );
    obj.insert("format".to_string(), Value::Null);
    obj.insert(
        "capabilities".to_string(),
        json!({
            "inspect": { "status": "supported" },
            "edit": { "status": "unsupported" },
            "normalize": { "status": "unsupported" },
            "vbios": {
                "writable": "unknown",
                "editable_fields": [],
                "scope": "offline image bytes",
                "persistence": "unknown",
            },
            "runtime": {
                "writable": "unknown",
                "evaluated_values": Value::Null,
                "applied": "unknown",
                "reason": "offline inspection performs no GPU queries",
            },
        }),
    );
    obj.insert("fields".to_string(), json!([]));

    if let Some(runtime) = recognize_relocated_payload(image.blob()) {
        for (k, v) in runtime {
            obj.insert(k, v);
        }
        if let Some(caps) = obj.get_mut("capabilities").and_then(Value::as_object_mut) {
            caps.insert(
                "edit".to_string(),
                json!({
                    "status": "unsupported",
                    "reason": "reviewed relocated runtime payload is read-only",
                }),
            );
            caps.insert(
                "normalize".to_string(),
                json!({
                    "status": "supported",
                    "reason": "identity transformation",
                }),
            );
            if let Some(vbios) = caps.get_mut("vbios").and_then(Value::as_object_mut) {
                vbios.insert("writable".to_string(), json!("unsupported"));
                vbios.insert("editable_fields".to_string(), json!([]));
            }
        }
        obj.insert("duplicate_chain_count".to_string(), json!(1));
        return info;
    }

    let inspect_outcome = (|| -> VbiosResult<()> {
        let parser = backend(image, true)?;
        let format_name = parser.format_name();
        let mut integrity = parser.integrity();
        if let Some(iobj) = integrity.as_object_mut() {
            iobj.insert(
                "scope".to_string(),
                json!("recognized format integrity; cryptographic signatures unverified"),
            );
        }
        let resolved = field_registry.resolve(image, &parser)?;
        let editable = resolved.fields.iter().any(|f| f.editable);
        let editable_fields: Vec<String> = resolved
            .fields
            .iter()
            .filter(|f| f.editable)
            .map(|f| f.key.clone())
            .collect();
        let integrity_valid = integrity.get("valid").and_then(Value::as_bool) == Some(true);
        let directory_val = match &parser {
            RomBackend::Blackwell(bw) => serde_json::to_value(bw.directory).unwrap_or(Value::Null),
            RomBackend::Table(_) => Value::Null,
        };
        let chain_count = match &parser {
            RomBackend::Blackwell(_) => 1,
            RomBackend::Table(table) => table.chains().len(),
        };

        obj.insert("format".to_string(), json!(format_name));
        obj.insert("integrity".to_string(), integrity);
        obj.insert(
            "fields".to_string(),
            serde_json::to_value(&resolved.fields).expect("FieldDescriptor serialization cannot fail"),
        );
        if let Some(diags) = obj.get_mut("diagnostics").and_then(Value::as_array_mut) {
            diags.extend(resolved.diagnostics);
        }
        if let Some(caps) = obj.get_mut("capabilities").and_then(Value::as_object_mut) {
            caps.insert(
                "edit".to_string(),
                json!({
                    "status": if editable { "supported" } else { "unsupported" },
                    "reason": if editable {
                        "independently validated fields only"
                    } else {
                        "no editable field has validated format evidence"
                    },
                }),
            );
            caps.insert(
                "normalize".to_string(),
                json!({ "status": if integrity_valid { "supported" } else { "unsupported" } }),
            );
            if let Some(vbios) = caps.get_mut("vbios").and_then(Value::as_object_mut) {
                vbios.insert(
                    "writable".to_string(),
                    json!(if editable { "verified" } else { "unsupported" }),
                );
                vbios.insert("editable_fields".to_string(), json!(editable_fields));
            }
        }
        obj.insert("directory".to_string(), directory_val);
        obj.insert("duplicate_chain_count".to_string(), json!(chain_count));
        Ok(())
    })();

    if let Err(exc) = inspect_outcome {
        if let Some(diags) = obj.get_mut("diagnostics").and_then(Value::as_array_mut) {
            diags.push(exc.to_error_dict());
        }
        if let Some(caps) = obj.get_mut("capabilities").and_then(Value::as_object_mut) {
            if let Some(edit_cap) = caps.get_mut("edit").and_then(Value::as_object_mut) {
                edit_cap.insert("reason".to_string(), json!(exc.message));
            }
            if let Some(norm_cap) = caps.get_mut("normalize").and_then(Value::as_object_mut) {
                norm_cap.insert("reason".to_string(), json!(exc.message));
            }
        }
    }

    info
}

/// Loads `path` and produces its schema-v1 inspection report.
pub fn inspect(path: impl AsRef<Path>) -> VbiosResult<Value> {
    let image = load(path)?;
    Ok(inspect_image(&image))
}

/// Exports a validated single-chain driver payload (or an explicit relocation representation).
pub fn normalize(image: &BiosImage, representation: Option<&str>) -> VbiosResult<BiosImage> {
    if let Some(rep) = representation {
        if !KNOWN_REPRESENTATIONS.contains(&rep) {
            return Err(VbiosError::new(
                "UNKNOWN_REPRESENTATION",
                "unrecognized override representation",
            ));
        }
    }
    if ada_relocation::recognize_payload(image.blob())?.is_some() {
        return Ok(image.clone());
    }
    let parser = backend(image, true)?;
    if parser.integrity().get("valid").and_then(Value::as_bool) != Some(true) {
        return Err(VbiosError::new(
            "INTEGRITY_FAILED",
            "source integrity failed before normalization",
        ));
    }
    match &parser {
        RomBackend::Blackwell(_) => {
            if let Some(rep) = representation {
                return Err(VbiosError::new(
                    "UNREVIEWED_RELOCATION_SOURCE",
                    format!("{rep} does not apply to Blackwell"),
                ));
            }
            Ok(image.clone())
        }
        RomBackend::Table(table) => {
            let payload = table.override_blob()?;
            let result = image.with_bytes(payload.to_vec(), "<normalized>");
            let rebuilt = backend(&result, true)?;
            let valid = rebuilt.integrity().get("valid").and_then(Value::as_bool) == Some(true);
            let rebuilt_table = rebuilt.as_table();
            let same_device = rebuilt_table.is_some_and(|r| r.legacy().device == table.legacy().device);
            if !valid || !same_device {
                return Err(VbiosError::new(
                    "INTEGRITY_FAILED",
                    "normalized chain lost integrity or PCI identity",
                ));
            }
            let rebuilt_table = rebuilt_table.expect("same_device guarantees TableRom");
            match representation {
                None => Ok(result),
                Some(REPRESENTATION_ADA_RELOCATED_V1) => {
                    let relocated = ada_relocation::relocate_v1(image.blob(), result.blob())?;
                    Ok(image.with_bytes(relocated, "<normalized ada-relocated-v1>"))
                }
                Some(REPRESENTATION_ADA_RELOCATED_V2) => {
                    let (relocated, _) = ada_relocation::relocate_v2(rebuilt_table)?;
                    Ok(image.with_bytes(relocated, "<normalized ada-relocated-v2>"))
                }
                Some(REPRESENTATION_AMPERE_RELOCATED_V1) => {
                    let (relocated, _) = ampere_relocated::relocate(rebuilt_table)?;
                    Ok(image.with_bytes(relocated, "<normalized ampere-relocated-v1>"))
                }
                Some(REPRESENTATION_TURING_E0_END_V1) => {
                    let relocated = turing::e0_end(rebuilt_table)?;
                    Ok(image.with_bytes(relocated, "<normalized turing-e0-end-v1>"))
                }
                Some(_) => Err(VbiosError::new(
                    "UNKNOWN_REPRESENTATION",
                    "unrecognized override representation",
                )),
            }
        }
    }
}

/// Builds the schema-v1 manifest of a [`normalize`] export.
pub fn normalize_manifest(
    source: &BiosImage,
    result: &BiosImage,
    representation: Option<&str>,
    source_label: &str,
) -> Value {
    let base_note = "Transport export only. Deployment must bind and verify the original archival board identity.";
    let note = match representation {
        Some(REPRESENTATION_ADA_RELOCATED_V2) => format!(
            "Experimental, not hardware validated. Verified only while exporting from the source ROM; inspect and verify do not recognize this payload, so re-run normalize on the source to re-verify. {base_note}"
        ),
        Some(REPRESENTATION_AMPERE_RELOCATED_V1) => format!(
            "Experimental, not hardware validated. Verified only while exporting from the source ROM; inspect and verify may not recognize this payload, so re-run normalize on the source to re-verify. {base_note}"
        ),
        Some(REPRESENTATION_TURING_E0_END_V1) => format!(
            "Experimental, not hardware validated. The chain ends at its last data image: the type-0x70 image and the bytes after it are dropped and two last-image flags are set. {base_note}"
        ),
        _ => base_note.to_string(),
    };
    json!({
        "schema_version": 1,
        "operation": "normalize",
        "representation": representation,
        "source": source_label,
        "source_sha256": source.sha256(),
        "source_size": source.len(),
        "output_sha256": result.sha256(),
        "output_size": result.len(),
        "archival_identity_checked": false,
        "note": note,
    })
}

/// Stages and validates edits against `image` using the default field registry.
pub fn edit(image: &BiosImage, changes: &FieldChanges, dry_run: bool) -> VbiosResult<EditResult> {
    edit_with_registries(image, changes, dry_run, None, None)
}

/// Stages and validates edits against `image` using a custom [`FieldRegistry`].
///
/// Reviewed canonical bounds, read-only locks, and preservation gates remain enforced by the
/// built-in reviewed resolvers regardless of `field_registry`.
pub fn edit_with_registry(
    image: &BiosImage,
    changes: &FieldChanges,
    dry_run: bool,
    field_registry: &FieldRegistry,
) -> VbiosResult<EditResult> {
    edit_with_registries(image, changes, dry_run, Some(field_registry), None)
}

/// Fully builds and verifies staged bytes and a manifest without filesystem I/O.
pub fn plan(image: &BiosImage, changes: &FieldChanges) -> VbiosResult<EditResult> {
    edit(image, changes, true)
}

/// Fully builds and verifies staged bytes using a custom [`FieldRegistry`], without filesystem I/O.
pub fn plan_with_registry(
    image: &BiosImage,
    changes: &FieldChanges,
    field_registry: &FieldRegistry,
) -> VbiosResult<EditResult> {
    edit_with_registry(image, changes, true, field_registry)
}

// ---------------------------------------------------------------------------
// Core edit engine implementation (exact parity with api.py)
// ---------------------------------------------------------------------------

fn parse_amount(value: &Value, key: &str) -> VbiosResult<Decimal> {
    value_to_decimal(value).ok_or_else(|| VbiosError::new("INVALID_VALUE", format!("{key} requires a finite number")))
}

fn within(amount: Decimal, lo: Option<&Value>, hi: Option<&Value>) -> bool {
    if let Some(lo_val) = lo.filter(|v| !v.is_null()) {
        if let Some(lo_dec) = value_to_decimal(lo_val) {
            if amount < lo_dec {
                return false;
            }
        }
    }
    if let Some(hi_val) = hi.filter(|v| !v.is_null()) {
        if let Some(hi_dec) = value_to_decimal(hi_val) {
            if amount > hi_dec {
                return false;
            }
        }
    }
    true
}

fn encode_number(value: &Value, binding: &FieldBinding, joint: bool) -> VbiosResult<(Vec<u8>, StoredValue)> {
    let key = &binding.descriptor.key;
    let amount = parse_amount(value, key)?;
    let bounds = &binding.descriptor.bounds;
    let (lo, hi) = if joint {
        (bounds.encoding_minimum.as_ref(), bounds.encoding_maximum.as_ref())
    } else {
        (bounds.minimum.as_ref(), bounds.maximum.as_ref())
    };
    if !within(amount, lo, hi) {
        return Err(VbiosError::with_details(
            "OUT_OF_BOUNDS",
            format!("{key} exceeds supported bounds"),
            json!({ "field": key, "bounds": bounds }),
        ));
    }
    let stored = amount
        .checked_mul(binding.scale)
        .ok_or_else(|| VbiosError::new("UNREPRESENTABLE_VALUE", format!("{key} does not fit its encoding")))?;
    if !stored.fract().is_zero() {
        return Err(VbiosError::new(
            "UNREPRESENTABLE_VALUE",
            format!("{key} is not exact in stored units"),
        ));
    }
    let int_val = i64::try_from(stored)
        .map_err(|_| VbiosError::new("UNREPRESENTABLE_VALUE", format!("{key} does not fit its encoding")))?;
    binding.encoding.pack_i64(int_val).map_err(|err| match err {
        PackError::Overflow => VbiosError::new("UNREPRESENTABLE_VALUE", format!("{key} does not fit its encoding")),
        PackError::Inexact => VbiosError::new("UNREPRESENTABLE_VALUE", format!("{key} is not exact in its encoding")),
    })
}

fn collect_reviewed(
    image: &BiosImage,
    parser: &RomBackend,
    reviewed_override: Option<&FieldRegistry>,
) -> BTreeMap<String, FieldBinding> {
    let mut result = BTreeMap::new();
    if let Some(reg) = reviewed_override {
        if let Ok((bindings, _)) = reg.bindings(image, parser) {
            for b in bindings {
                result.insert(b.descriptor.key.clone(), b);
            }
        }
        return result;
    }
    for entry in REVIEWED_RESOLVERS {
        if let Ok(items) = (entry.resolver)(image, parser) {
            for b in items {
                result.insert(b.descriptor.key.clone(), b);
            }
        }
    }
    result
}

fn lpwr_off_without_switch(
    binding: Option<&FieldBinding>,
    value: &Value,
    key: &str,
    rebuilt: &RomBackend,
) -> VbiosResult<bool> {
    let Some(binding) = binding else {
        return Ok(false);
    };
    if binding.descriptor.extra_str("lpwr_coverage") != Some(LPWR_ENABLED_ENTRIES) {
        return Ok(false);
    }
    if !parse_amount(value, key)?.is_zero() {
        return Ok(false);
    }
    let Some(table_name) = binding.descriptor.extra_str("lpwr_table") else {
        return Ok(false);
    };
    let all_disabled = match rebuilt {
        RomBackend::Blackwell(bw) => match bw.lpwr_table(table_name) {
            Ok(Some(table)) => !table.entries.iter().any(|e| (e.value & 1) != 0),
            _ => false,
        },
        RomBackend::Table(table_rom) => match table_rom.lpwr_table(table_name) {
            Ok(Some(table)) => !table.entries.iter().any(|e| (e.value & 1) != 0),
            _ => false,
        },
    };
    Ok(all_disabled)
}

fn rated_ceiling_offsets(parser: &RomBackend, canonical: &BTreeMap<String, FieldBinding>) -> BTreeSet<usize> {
    let Some(binding) = canonical.get("power_max_w") else {
        return BTreeSet::new();
    };
    let indices = binding.descriptor.rated_policy_indices();
    if indices.is_empty() {
        return BTreeSet::new();
    }
    let RomBackend::Blackwell(bw) = parser else {
        return BTreeSet::new();
    };
    let Ok(rows) = bw.power_rows() else {
        return BTreeSet::new();
    };
    let Ok(profiles) = bw.power_profiles() else {
        return BTreeSet::new();
    };
    let mut rated = BTreeSet::new();
    for (i, row) in rows.iter().enumerate() {
        if indices.contains(&i) {
            rated.insert(row.offset + 17);
        }
    }
    for p in &profiles {
        for e in &p.entries {
            if indices.contains(&e.policy) && e.field == PowerProfileField::Default {
                rated.insert(e.value_offset);
            }
        }
    }
    let binding_offsets: BTreeSet<usize> = binding.offsets.iter().copied().collect();
    rated.intersection(&binding_offsets).copied().collect()
}

fn companion_bytes(bindings: &BTreeMap<String, FieldBinding>, semantics: &str) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    for binding in bindings.values() {
        if binding.descriptor.value_semantics == semantics {
            for (_, writes) in &binding.companion {
                for (start, data) in writes {
                    out.extend(*start..*start + data.len());
                }
            }
        }
    }
    out
}

fn value_as_requested_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn json_opt_numerically_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(va), Some(vb)) => {
            if let (Some(da), Some(db)) = (value_to_decimal(va), value_to_decimal(vb)) {
                da == db
            } else {
                va == vb
            }
        }
        _ => false,
    }
}

struct ZeroRpmEntryRef {
    index: usize,
    policy_offset: usize,
}

fn zero_rpm_start(
    image: &BiosImage,
    output: &BiosImage,
    entries: &[ZeroRpmEntryRef],
    reviewed: &BTreeMap<String, FieldBinding>,
    changes: &FieldChanges,
    ran: &BTreeSet<usize>,
) -> VbiosResult<()> {
    let word = |blob: &[u8], at: usize| -> u16 { u16::from_le_bytes([blob[at], blob[at + 1]]) };
    let mut keys: BTreeMap<usize, BTreeMap<&'static str, String>> = BTreeMap::new();
    for (key, binding) in reviewed {
        let desc = &binding.descriptor;
        if !desc.editable {
            continue;
        }
        let Some(policy) = desc.extra_usize("fan_policy") else {
            continue;
        };
        if desc.value_semantics == ZERO_RPM_PAIR_SEMANTICS[0] {
            keys.entry(policy).or_default().insert("lower", key.clone());
        } else if desc.value_semantics == ZERO_RPM_PAIR_SEMANTICS[1] {
            keys.entry(policy).or_default().insert("upper", key.clone());
        } else if desc.value_semantics == "stored-fan-curve-temperature" && key.ends_with("_curve_1_temp_c") {
            keys.entry(policy).or_default().insert("first", key.clone());
        }
    }
    let switch = reviewed.get("fan_zero_rpm");
    struct Found {
        field: Option<String>,
        bounds: Option<Value>,
        policy: usize,
        keys: Vec<String>,
        channel_count: Option<&'static str>,
        message: String,
    }
    let mut found: Vec<Found> = Vec::new();
    for entry in entries {
        let at = entry.policy_offset;
        let on = (output.blob()[at + FAN_POLICY_FLAG_OFFSET] & FAN_ZERO_RPM_BITS) == FAN_ZERO_RPM_BITS;
        let was_on = (image.blob()[at + FAN_POLICY_FLAG_OFFSET] & FAN_ZERO_RPM_BITS) == FAN_ZERO_RPM_BITS;
        let low = word(output.blob(), at + 30);
        let upper = word(output.blob(), at + 32);
        let first = word(output.blob(), at + 18);
        if !on || upper <= first {
            continue;
        }
        if !ran.contains(&entry.index) && changes.contains_key("fan_channels") {
            let prefix = format!("fan_{}", entry.index + 1);
            let count = value_as_requested_string(&changes["fan_channels"]);
            let stuck = low >= first;
            let (remedy, fix) = if switch.is_some_and(|s| s.descriptor.editable)
                && upper <= FAN_ZERO_RPM_TEMP_CEILING
                && fan_stop_parameters(output.blob(), at)
                && fan_stop_accepted(output.blob(), at)
            {
                let mut fix = format!(
                    "turn fan_zero_rpm off first, raise fan_channels on that copy, then turn fan_zero_rpm on with {prefix}_zero_rpm_high_temp_c at {} C or less",
                    celsius_text(first)
                );
                if stuck {
                    fix.push_str(&format!(" and {prefix}_zero_rpm_low_temp_c below it"));
                }
                fix.push_str(", each in its own edit");
                ("separate-edits", fix)
            } else {
                let why = if switch.is_none_or(|s| !s.descriptor.editable) {
                    "fan_zero_rpm is read-only on this image"
                } else {
                    "the editor shows no zero RPM pair for it"
                };
                (
                    "none",
                    format!(
                        "the stored entry would start above its curve, and {why}, so fan_channels cannot be raised on this image"
                    ),
                )
            };
            found.push(Found {
                field: Some("fan_channels".to_string()),
                bounds: None,
                policy: entry.index,
                keys: vec!["fan_channels".to_string()],
                channel_count: Some(remedy),
                message: format!(
                    "{prefix}: fan_channels {count} enables the stored fan policy entry {} with zero RPM on and its zero RPM upper (start) temperature ({} C) above point 1 of its fan curve ({} C); {fix}",
                    entry.index,
                    celsius_text(upper),
                    celsius_text(first)
                ),
            });
            continue;
        }
        let stored_same = word(image.blob(), at + 32) == upper && word(image.blob(), at + 18) == first;
        if was_on && ran.contains(&entry.index) && stored_same {
            continue;
        }
        let policy_keys = keys.get(&entry.index);
        let upper_key = policy_keys.and_then(|m| m.get("upper")).cloned();
        let first_key = policy_keys.and_then(|m| m.get("first")).cloned();
        let lower_key = policy_keys.and_then(|m| m.get("lower")).cloned();
        let written = upper_key.is_none() && output.blob()[at + 30..at + 47] != image.blob()[at + 30..at + 47];
        let stuck = low >= first && lower_key.is_some();
        let lowered = match &upper_key {
            Some(uk) => {
                let mut s = format!("set {uk} to {} C or less", celsius_text(first));
                if stuck {
                    if let Some(lk) = &lower_key {
                        s.push_str(&format!(" and {lk} below it"));
                    }
                }
                s
            }
            None => String::new(),
        };

        let (key, bounds, fix): (Option<String>, Option<Value>, String) = if let Some(uk) = upper_key
            .as_ref()
            .filter(|_| upper != word(image.blob(), at + 32) || !was_on || first_key.is_none())
        {
            let min_raw = if stuck {
                u32::from(FAN_ZERO_RPM_TEMP_FLOOR) + 1
            } else {
                u32::from(low) + 1
            };
            let max_raw = first.min(FAN_ZERO_RPM_TEMP_CEILING);
            (
                Some(uk.clone()),
                Some(json!({
                    "minimum": f64::from(min_raw) / 32.0,
                    "maximum": f64::from(max_raw) / 32.0,
                })),
                format!("{lowered} in the same edit"),
            )
        } else if let Some(fk) = first_key
            .as_ref()
            .filter(|_| upper_key.is_some() || was_on || !changes.contains_key("fan_zero_rpm"))
        {
            let second = word(output.blob(), at + 22);
            let max_raw = if upper < second {
                (second - 1).min(FAN_ZERO_RPM_TEMP_CEILING)
            } else {
                FAN_ZERO_RPM_TEMP_CEILING
            };
            let off = upper_key.is_none()
                && !changes.contains_key("fan_zero_rpm")
                && switch.is_some_and(|s| s.descriptor.editable);
            let mut fix = format!("keep {fk} at {} C or more", celsius_text(upper));
            if upper >= second {
                fix.push_str(&format!(" with {} above it", fk.replace("_curve_1_", "_curve_2_")));
            }
            if upper_key.is_some() {
                fix.push_str(&format!(", or {lowered} in the same edit"));
            } else if off {
                fix.push_str(", or turn fan_zero_rpm off in the same edit");
            }
            (
                Some(fk.clone()),
                Some(json!({
                    "minimum": f64::from(upper) / 32.0,
                    "maximum": f64::from(max_raw) / 32.0,
                })),
                fix,
            )
        } else {
            let key = if changes.contains_key("fan_zero_rpm") {
                Some("fan_zero_rpm".to_string())
            } else {
                None
            };
            let fix = if let Some(fk) = &first_key {
                let note = if written {
                    "(both can move lower together on the saved copy)"
                } else {
                    "(the zero RPM pair of this entry is not editable on this image, so its upper stays as stored)"
                };
                format!(
                    "keep {fk} at {} C or more in this edit {note}, or leave fan_zero_rpm off",
                    celsius_text(upper)
                )
            } else {
                "neither temperature of this entry is editable here".to_string()
            };
            (key, None, fix)
        };

        let name = upper_key
            .as_deref()
            .or(first_key.as_deref())
            .unwrap_or("")
            .split("_zero_rpm_")
            .next()
            .unwrap_or("")
            .split("_curve_")
            .next()
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("fan policy entry {}", entry.index));
        let what = if let Some(uk) = &upper_key {
            format!("{uk}, {} C", celsius_text(upper))
        } else if written {
            format!("{} C, written by fan_zero_rpm", celsius_text(upper))
        } else {
            format!("{} C", celsius_text(upper))
        };
        let point = if let Some(fk) = &first_key {
            format!("{fk}, {} C", celsius_text(first))
        } else {
            format!("{} C", celsius_text(first))
        };
        let mut entry_keys = Vec::new();
        if let Some(uk) = upper_key {
            entry_keys.push(uk);
        }
        if let Some(fk) = first_key {
            entry_keys.push(fk);
        }
        if stuck {
            if let Some(lk) = lower_key {
                entry_keys.push(lk);
            }
        }
        found.push(Found {
            field: key,
            bounds,
            policy: entry.index,
            keys: entry_keys,
            channel_count: None,
            message: format!(
                "{name}: with zero RPM on, the zero RPM upper (start) temperature ({what}) may be at most point 1 of the same fan curve ({point}); {fix}"
            ),
        });
    }

    if !found.is_empty() {
        let message = found.iter().map(|f| f.message.as_str()).collect::<Vec<_>>().join("; ");
        let fan_policies: Vec<usize> = found.iter().map(|f| f.policy).collect();
        let joint_fields: Vec<String> = found
            .iter()
            .flat_map(|f| f.keys.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let counts: BTreeSet<&str> = found.iter().filter_map(|f| f.channel_count).collect();
        let mut details = Map::new();
        details.insert("field".to_string(), json!(found[0].field));
        details.insert("bounds".to_string(), found[0].bounds.clone().unwrap_or(Value::Null));
        details.insert("fan_policies".to_string(), json!(fan_policies));
        details.insert("joint_fields".to_string(), json!(joint_fields));
        if !counts.is_empty() {
            details.insert(
                "channel_count".to_string(),
                json!(if counts.contains("none") {
                    "none"
                } else {
                    "separate-edits"
                }),
            );
        }
        return Err(VbiosError::with_details(
            "ZERO_RPM_ABOVE_CURVE",
            message,
            Value::Object(details),
        ));
    }
    Ok(())
}

fn keep_notebook_base(
    parser: &RomBackend,
    rebuilt: &RomBackend,
    output: &BiosImage,
    changes: &FieldChanges,
) -> VbiosResult<()> {
    if !changes.contains_key("notebook_base_tgp_w") {
        return Ok(());
    }
    let (source_offset, row_min, row_def, row_max) = match (parser, rebuilt) {
        (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) => {
            let Ok(Some(source)) = p.notebook_base_tgp() else {
                return Ok(());
            };
            if matches!(r.notebook_base_tgp(), Ok(Some(_))) {
                return Ok(());
            }
            let Ok(rows) = r.power_rows() else {
                return Ok(());
            };
            if rows.len() <= 2 {
                return Ok(());
            }
            (
                source.offset,
                rows[2].minimum_raw,
                rows[2].default_raw,
                rows[2].maximum_raw,
            )
        }
        (RomBackend::Table(p), RomBackend::Table(r)) => {
            let Ok(Some(source)) = p.notebook_base_tgp() else {
                return Ok(());
            };
            if matches!(r.notebook_base_tgp(), Ok(Some(_))) {
                return Ok(());
            }
            let Ok(rows) = r.power_rows() else {
                return Ok(());
            };
            if rows.len() <= 2 {
                return Ok(());
            }
            (
                source.offset,
                rows[2].minimum_raw,
                rows[2].default_raw,
                rows[2].maximum_raw,
            )
        }
        _ => return Ok(()),
    };
    let value = u32::from_le_bytes(output.blob()[source_offset..source_offset + 4].try_into().unwrap());
    if !(row_min <= row_def && row_def <= row_max) || (row_def <= value && value <= row_max) {
        return Ok(());
    }
    let joint_fields: Vec<String> = changes.keys().cloned().collect::<BTreeSet<_>>().into_iter().collect();
    Err(VbiosError::with_details(
        "OUT_OF_BOUNDS",
        "notebook_base_tgp_w violates the minimum/default/maximum ordering of the joint result: the notebook base TGP stays between the boot default and the ceiling",
        json!({
            "field": "notebook_base_tgp_w",
            "bounds": {
                "minimum": f64::from(row_def) / 1000.0,
                "maximum": f64::from(row_max) / 1000.0,
            },
            "joint_fields": joint_fields,
        }),
    ))
}

fn keep_rel_below_alt(
    parser: &RomBackend,
    rebuilt: &RomBackend,
    changes: &FieldChanges,
    available: &BTreeMap<String, FieldBinding>,
) -> VbiosResult<()> {
    let before: BTreeMap<String, _> = rel_above_alt(parser)
        .into_iter()
        .map(|item| (item.rail, (item.rel, item.alt)))
        .collect();
    for item in rel_above_alt(rebuilt) {
        let prefix = format!("{}_", item.rail.to_lowercase());
        let rel_prefix = format!("{prefix}rel_");
        let alt_prefix = format!("{prefix}alt_");
        let mut own: Vec<String> = changes
            .keys()
            .filter(|k| k.starts_with(&rel_prefix) || k.starts_with(&alt_prefix))
            .cloned()
            .collect();
        own.sort_by(|a, b| {
            let ka = (
                !a.starts_with(&rel_prefix),
                item.alt_floor != a.ends_with("_min_mv"),
                a.as_str(),
            );
            let kb = (
                !b.starts_with(&rel_prefix),
                item.alt_floor != b.ends_with("_min_mv"),
                b.as_str(),
            );
            ka.cmp(&kb)
        });
        if own.is_empty() && before.get(&item.rail) == Some(&(item.rel, item.alt)) {
            continue;
        }
        let partners: Vec<String> = [format!("{prefix}alt_equation_max_mv"), format!("{prefix}alt_fixed_mv")]
            .into_iter()
            .filter(|k| available.get(k).is_some_and(|b| b.descriptor.editable))
            .collect();
        let key = if let Some(first) = own.first() {
            first.clone()
        } else {
            let mut mv_keys: Vec<String> = changes
                .keys()
                .filter(|k| available.get(*k).is_some_and(|b| b.descriptor.units == "mV"))
                .cloned()
                .collect();
            mv_keys.sort();
            mv_keys[0].clone()
        };
        let where_str = match item.variable {
            None => String::new(),
            Some(var) => format!(" at input {:.1} (VFE variable {var})", item.x),
        };
        let fix = if item.alt_floor {
            let mut s = "ALT is at its clamp minimum there, which no field raises: lower REL (its floor)".to_string();
            if prefix == "nvvdd_" && available.contains_key("nvvdd_rel_alt_follow_ov") {
                s.push_str(" or set REL = ALT = OV with nvvdd_rel_alt_follow_ov");
            }
            s
        } else {
            let target = if partners.is_empty() {
                "ALT".to_string()
            } else {
                partners.join(" or ")
            };
            format!("raise {target} in the same edit, or lower REL")
        };
        let mut joint_set: BTreeSet<String> = own.into_iter().collect();
        joint_set.extend(partners);
        joint_set.insert(key.clone());
        return Err(VbiosError::with_details(
            "OUT_OF_BOUNDS",
            format!(
                "{key} would put {} REL above ALT: {} mV against {} mV{where_str}; REL must stay at or below ALT at every input value: {fix}",
                item.rail,
                format_g(item.rel_uv / 1000.0),
                format_g(item.alt_uv / 1000.0),
            ),
            json!({
                "field": key,
                "bounds": Value::Null,
                "joint_fields": joint_set.into_iter().collect::<Vec<_>>(),
            }),
        ));
    }
    Ok(())
}

fn byte_diff_ranges(before: &[u8], after: &[u8]) -> Vec<Value> {
    const BLOCK: usize = 4096;
    let size = before.len().min(after.len());
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut base = 0usize;
    while base < size {
        let end = (base + BLOCK).min(size);
        if before[base..end] != after[base..end] {
            for at in base..end {
                if before[at] != after[at] {
                    if let Some(last) = ranges.last_mut().filter(|r| r.1 == at) {
                        last.1 += 1;
                    } else {
                        ranges.push((at, at + 1));
                    }
                }
            }
        }
        base = end;
    }
    ranges
        .into_iter()
        .map(|(a, b)| {
            json!({
                "start": a,
                "end_exclusive": b,
                "before": hex_encode(&before[a..b]),
                "after": hex_encode(&after[a..b]),
            })
        })
        .collect()
}

fn table_copies(parser: &TableRom, pointer: usize) -> Vec<(usize, usize)> {
    let Ok(at) = parser.pointer('P', pointer) else {
        return Vec::new();
    };
    let blob = parser.blob();
    if at + 4 > blob.len() {
        return Vec::new();
    }
    let raw_size = blob[at + 1] as usize
        + if pointer == 0x98 {
            20
        } else {
            (blob[at + 2] as usize) * (blob[at + 3] as usize)
        };
    let Ok(owner) = parser.owner(at, 1) else {
        return Vec::new();
    };
    let size = raw_size.min(owner.end.saturating_sub(at));
    let Ok(copies) = parser.copy_offsets(at, size) else {
        return Vec::new();
    };
    copies.into_iter().map(|start| (start, size)).collect()
}

fn profile_pairs_u32(entries: &[(usize, &str, u32)]) -> BTreeMap<usize, (u32, u32)> {
    let mut values: BTreeMap<(usize, &str), u32> = BTreeMap::new();
    for &(policy, field, raw) in entries {
        values.insert((policy, field), raw);
    }
    let mut pairs = BTreeMap::new();
    for (&(policy, name), &default_val) in &values {
        if name == "default" {
            if let Some(&max_val) = values.get(&(policy, "maximum")) {
                pairs.insert(policy, (default_val, max_val));
            }
        }
    }
    pairs
}

fn check_owned(parser: &RomBackend, at: usize, size: usize) -> VbiosResult<()> {
    match parser {
        RomBackend::Blackwell(bw) => {
            bw.write_owner(at, size)?;
            Ok(())
        }
        RomBackend::Table(table) => {
            let end = at
                .checked_add(size)
                .ok_or_else(|| VbiosError::format("table is outside or crosses a primary image boundary"))?;
            let mut primary_at = at;
            for chain in table.chains() {
                let chain_start = chain[0].start;
                let chain_end = chain.last().unwrap().end;
                if chain_start <= at && end <= chain_end {
                    primary_at = table.legacy().start + (at - chain_start);
                    break;
                }
            }
            table.owner(primary_at, size)?;
            Ok(())
        }
    }
}

/// Full edit implementation allowing optional custom `field_registry` and optional `reviewed_override`
/// (intended for synthetic unit tests; production entry points always pass `reviewed_override = None`).
pub fn edit_with_registries(
    image: &BiosImage,
    changes_in: &FieldChanges,
    dry_run: bool,
    field_registry: Option<&FieldRegistry>,
    reviewed_override: Option<&FieldRegistry>,
) -> VbiosResult<EditResult> {
    let parser = backend(image, true)?;
    if parser.integrity().get("valid").and_then(Value::as_bool) != Some(true) {
        return Err(VbiosError::new(
            "INTEGRITY_FAILED",
            "source integrity failed; refusing edits",
        ));
    }

    let default_reg;
    let selected_registry = match field_registry {
        Some(reg) => reg,
        None => {
            default_reg = default_registry();
            &default_reg
        }
    };
    let (bindings, diagnostics) = selected_registry.bindings(image, &parser)?;
    let available: BTreeMap<String, FieldBinding> =
        bindings.iter().map(|b| (b.descriptor.key.clone(), b.clone())).collect();
    let reviewed = collect_reviewed(image, &parser, reviewed_override);

    let mut changes = changes_in.clone();
    let mut canonical: BTreeMap<String, FieldBinding> = BTreeMap::new();
    for key in changes.keys() {
        if let (Some(avail), Some(rev)) = (available.get(key), reviewed.get(key)) {
            if avail.same_mechanics(rev) {
                canonical.insert(key.clone(), rev.clone());
            }
        }
    }

    // 1. Follow-OV switch + voltage fields must be changed in separate edits.
    let voltages: Vec<String> = changes
        .keys()
        .filter(|k| available.get(*k).is_some_and(|b| b.descriptor.units == "mV"))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if changes.contains_key("nvvdd_rel_alt_follow_ov")
        && available.contains_key("nvvdd_rel_alt_follow_ov")
        && !voltages.is_empty()
        && reviewed
            .get("nvvdd_rel_alt_follow_ov")
            .unwrap_or(&available["nvvdd_rel_alt_follow_ov"])
            .descriptor
            .editable
    {
        let mut fields = vec!["nvvdd_rel_alt_follow_ov".to_string()];
        fields.extend(voltages);
        return Err(VbiosError::with_details(
            "SEPARATE_EDIT_REQUIRED",
            "change nvvdd_rel_alt_follow_ov and the voltage fields in separate edits",
            json!({ "fields": fields }),
        ));
    }

    // 2. No extension binding with a reviewed key can unlock a read-only reviewed field.
    for key in changes.keys() {
        if available.contains_key(key) {
            if let Some(rev) = reviewed.get(key) {
                if !rev.descriptor.editable {
                    return Err(VbiosError::with_details(
                        "FIELD_READ_ONLY",
                        format!("{key} is read-only"),
                        json!({ "field": rev.descriptor }),
                    ));
                }
            }
        }
    }

    // 3. Switch dependency (`depends_on`) gate.
    for (key, value) in &changes {
        let Some(dep) = available
            .contains_key(key)
            .then(|| reviewed.get(key))
            .flatten()
            .and_then(|b| b.descriptor.depends_on.as_ref())
        else {
            continue;
        };
        let req_amount = parse_amount(value, key)?;
        if let Some(cur) = reviewed[key].descriptor.current.as_ref().and_then(value_to_decimal) {
            if req_amount == cur {
                continue;
            }
        }
        let switch_key = &dep.field;
        let stored = reviewed.get(switch_key).and_then(|b| b.descriptor.current.as_ref());
        let effective = changes.get(switch_key).or(stored);
        let required = parse_amount(&dep.value, switch_key)?;
        let ok = match effective {
            Some(v) => parse_amount(v, switch_key)? == required,
            None => false,
        };
        if !ok {
            let dep_val = value_as_requested_string(&dep.value);
            return Err(VbiosError::with_details(
                "DEPENDENT_FIELD_DISABLED",
                format!(
                    "{key} changes only while {switch_key} is {dep_val}; set {switch_key} to {dep_val} in the same edit"
                ),
                json!({ "field": key, "bounds": Value::Null, "depends_on": dep }),
            ));
        }
    }

    // 4. `fan_channels` vs per-channel fan fields separate-edit gate.
    let per_channel: Vec<String> = changes
        .keys()
        .filter(|k| {
            reviewed.get(*k).is_some_and(|b| {
                b.descriptor.extra.contains_key("fan_channel")
                    || b.descriptor.extra.contains_key("fan_policy")
                    || b.descriptor.extra.contains_key("fan_entries")
            })
        })
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if changes.contains_key("fan_channels") && !per_channel.is_empty() {
        let mut fields = vec!["fan_channels".to_string()];
        fields.extend(per_channel);
        return Err(VbiosError::with_details(
            "SEPARATE_EDIT_REQUIRED",
            "change fan_channels and the fan limits, curves, zero-RPM flag or control unit in separate edits",
            json!({ "fields": fields }),
        ));
    }

    // 5. `fan_zero_rpm` vs `fan_closed_loop` separate-edit gate.
    if changes.contains_key("fan_zero_rpm")
        && changes.contains_key("fan_closed_loop")
        && reviewed.contains_key("fan_closed_loop")
    {
        return Err(VbiosError::with_details(
            "SEPARATE_EDIT_REQUIRED",
            "change fan_zero_rpm and fan_closed_loop in separate edits: both write the fan policy flag bytes (0x32)",
            json!({ "fields": ["fan_closed_loop", "fan_zero_rpm"] }),
        ));
    }

    // 6. `runtime_voltage_offsets` vs `HOOK_SEPARATE_FIELDS` gate (dropping idle canonical partners).
    let field_moves = |key: &str, ch: &FieldChanges| -> VbiosResult<bool> {
        let current = reviewed
            .get(key)
            .and_then(|b| b.descriptor.current.as_ref())
            .and_then(value_to_decimal);
        match current {
            None => Ok(true),
            Some(cur) => Ok(parse_amount(&ch[key], key)? != cur),
        }
    };
    if changes.contains_key("runtime_voltage_offsets")
        && reviewed
            .get("runtime_voltage_offsets")
            .is_some_and(|h| h.descriptor.editable)
        && field_moves("runtime_voltage_offsets", &changes)?
    {
        let mut idle = Vec::new();
        for &k in &HOOK_SEPARATE_FIELDS {
            if changes.contains_key(k) && canonical.contains_key(k) && !field_moves(k, &changes)? {
                idle.push(k);
            }
        }
        for k in idle {
            changes.shift_remove(k);
            canonical.remove(k);
        }
        let others: Vec<String> = HOOK_SEPARATE_FIELDS
            .iter()
            .filter(|&&k| changes.contains_key(k))
            .map(|&k| k.to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if !others.is_empty() {
            let mut fields = vec!["runtime_voltage_offsets".to_string()];
            fields.extend(others.iter().cloned());
            return Err(VbiosError::with_details(
                "SEPARATE_EDIT_REQUIRED",
                format!(
                    "change runtime_voltage_offsets and {} in separate edits: the hooks take the first unused VFE entries and hold the REL, ALT and OV selectors",
                    others.join(", ")
                ),
                json!({ "fields": fields }),
            ));
        }
    }

    // 7. VMIN fixed switch + VMIN value separate-edit gate.
    let pairs: Vec<String> = changes
        .keys()
        .filter(|k| {
            reviewed
                .get(*k)
                .is_some_and(|b| b.descriptor.value_semantics == VMIN_FIXED_SEMANTICS)
                && k.strip_suffix("fixed")
                    .is_some_and(|base| changes.contains_key(&format!("{base}mv")))
        })
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !pairs.is_empty() {
        let mut fields = Vec::new();
        for key in &pairs {
            let mv_key = format!("{}mv", key.strip_suffix("fixed").unwrap_or(""));
            fields.push(mv_key);
            fields.push(key.clone());
        }
        return Err(VbiosError::with_details(
            "SEPARATE_EDIT_REQUIRED",
            format!(
                "change {} and the VMIN value in separate edits: both write the clamp of the VMIN equation",
                pairs.join(", ")
            ),
            json!({ "fields": fields }),
        ));
    }

    // 8. Cloned VMIN / flat follow-OV copy + `gpc_curve_offset_mhz` separate-edit gate.
    let cloned: Vec<String> = changes
        .keys()
        .filter(|k| {
            reviewed.get(*k).is_some_and(|b| {
                !b.companion.is_empty()
                    && matches!(
                        b.descriptor.value_semantics.as_str(),
                        VMIN_SEMANTICS | FOLLOW_OV_VOLTAGE_SEMANTICS
                    )
            })
        })
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !cloned.is_empty() && changes.contains_key("gpc_curve_offset_mhz") {
        let mut fields = cloned.clone();
        fields.push("gpc_curve_offset_mhz".to_string());
        return Err(VbiosError::with_details(
            "SEPARATE_EDIT_REQUIRED",
            format!(
                "change {} and gpc_curve_offset_mhz in separate edits: on this ROM both use the first unused VFE slot",
                cloned.join(", ")
            ),
            json!({ "fields": fields }),
        ));
    }

    // 9. `fan_zero_rpm` template companion + zero-RPM temperatures separate-edit gate.
    if let (Some(req_val), Some(switch)) = (changes.get("fan_zero_rpm"), reviewed.get("fan_zero_rpm")) {
        if !switch.companion.is_empty() {
            let amt = parse_amount(req_val, "fan_zero_rpm")?;
            let req_i64 = if amt.fract().is_zero() {
                i64::try_from(amt).ok()
            } else {
                None
            };
            let blocks: BTreeSet<usize> = match req_i64 {
                Some(v) => switch
                    .companion
                    .iter()
                    .rev()
                    .find(|(k, _)| *k == Some(v))
                    .map(|(_, writes)| {
                        writes
                            .iter()
                            .flat_map(|(start, data)| *start..*start + data.len())
                            .collect()
                    })
                    .unwrap_or_default(),
                None => BTreeSet::new(),
            };
            let temperatures: Vec<String> = changes
                .keys()
                .filter(|k| {
                    reviewed.get(*k).is_some_and(|b| {
                        ZERO_RPM_PAIR_SEMANTICS.contains(&b.descriptor.value_semantics.as_str())
                            && b.offsets
                                .iter()
                                .any(|&start| (start..start + 2).any(|at| blocks.contains(&at)))
                    })
                })
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            if !temperatures.is_empty() {
                let mut fields = vec!["fan_zero_rpm".to_string()];
                fields.extend(temperatures.iter().cloned());
                return Err(VbiosError::with_details(
                    "SEPARATE_EDIT_REQUIRED",
                    format!(
                        "change fan_zero_rpm and {} in separate edits: on this copy fan_zero_rpm 0 writes the stock zeros and 0xff back over the fan-stop blocks, zero RPM temperatures included",
                        temperatures.join(", ")
                    ),
                    json!({ "fields": fields }),
                ));
            }
        }
    }

    // 10. Complete-binding semantics gate.
    for key in changes.keys() {
        if available.contains_key(key)
            && reviewed
                .get(key)
                .is_some_and(|b| COMPLETE_BINDING_SEMANTICS.contains(&b.descriptor.value_semantics.as_str()))
            && !canonical.contains_key(key)
        {
            return Err(VbiosError::new(
                "INVALID_FIELD_EVIDENCE",
                format!("{key} must use the reviewed complete binding"),
            ));
        }
    }

    // 11. Preservation exceptions + GB20x desktop rated ceiling.
    let mut exceptions: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for &(key, attribute) in PRESERVATION_EXCEPTIONS {
        if changes.contains_key(key) && available.contains_key(key) {
            let Some(canon) = canonical.get(key) else {
                return Err(VbiosError::new(
                    "INVALID_FIELD_EVIDENCE",
                    format!("{key} must use the reviewed complete binding"),
                ));
            };
            exceptions
                .entry(attribute)
                .or_default()
                .extend(canon.descriptor.policy_indices());
        }
    }
    let rated_ceiling = rated_ceiling_offsets(&parser, &canonical);
    if !rated_ceiling.is_empty() {
        if let Some(pm) = canonical.get("power_max_w") {
            exceptions
                .entry("default_raw")
                .or_default()
                .extend(pm.descriptor.rated_policy_indices());
        }
    }

    // 12. Ordering groups -> joint keys set.
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (key, binding) in &canonical {
        if let Some(group) = binding.descriptor.ordering_group.as_ref().filter(|g| !g.is_empty()) {
            groups.entry(group.clone()).or_default().insert(key.clone());
        }
    }
    let joint: BTreeSet<String> = groups
        .values()
        .filter(|keys| keys.len() > 1)
        .flat_map(|keys| keys.iter().cloned())
        .collect();

    // 13. Apply writes to a mutable copy of the ROM bytes.
    let mut target = image.blob().to_vec();
    let mut writes: Vec<(usize, usize)> = Vec::new();
    let mut edits: Vec<Value> = Vec::new();
    let mut allowed: BTreeSet<usize> = BTreeSet::new();

    let claim = |allowed: &mut BTreeSet<usize>, at: usize, size: usize| -> VbiosResult<()> {
        let end = at
            .checked_add(size)
            .ok_or_else(|| VbiosError::format("write offset overflow"))?;
        for pos in at..end {
            if allowed.contains(&pos) {
                return Err(VbiosError::new(
                    "CONFLICTING_FIELDS",
                    "requested fields overlap; choose one unit representation",
                ));
            }
        }
        allowed.extend(at..end);
        Ok(())
    };

    for (key, value) in &changes {
        let Some(binding) = available.get(key) else {
            return Err(VbiosError::with_details(
                "UNKNOWN_FIELD",
                format!("unrecognized or unvalidated field '{key}'"),
                json!({ "diagnostics": diagnostics }),
            ));
        };
        if !binding.descriptor.editable {
            return Err(VbiosError::with_details(
                "FIELD_READ_ONLY",
                format!("{key} is read-only"),
                json!({ "field": binding.descriptor }),
            ));
        }
        if binding.descriptor.evidence.is_empty()
            || binding.offsets.is_empty()
            || binding.encoding.is_empty()
            || binding.scale <= Decimal::ZERO
        {
            return Err(VbiosError::new(
                "INVALID_FIELD_EVIDENCE",
                format!("{key} lacks complete encoding/format evidence"),
            ));
        }
        let enc_binding = canonical.get(key).unwrap_or(binding);
        let (encoded, decoded) = encode_number(value, enc_binding, joint.contains(key))?;
        let chunks: Vec<Vec<u8>> = if !binding.layout.is_empty() {
            let found = decoded.as_exact_i64().and_then(|v| binding.layout_for(v));
            match found {
                Some(c) if c.len() == binding.offsets.len() && c.iter().all(|chunk| chunk.len() == encoded.len()) => {
                    c.to_vec()
                }
                _ => {
                    return Err(VbiosError::with_details(
                        "OUT_OF_BOUNDS",
                        format!("{key} has no stored layout for {decoded}"),
                        json!({ "field": key, "bounds": binding.descriptor.bounds }),
                    ));
                }
            }
        } else {
            vec![encoded; binding.offsets.len()]
        };

        let unit_label = binding
            .descriptor
            .stored_units
            .as_deref()
            .unwrap_or(&binding.descriptor.units);

        for (&at, chunk) in binding.offsets.iter().zip(chunks.iter()) {
            let size = chunk.len();
            check_owned(&parser, at, size)?;
            claim(&mut allowed, at, size)?;
            let old = binding
                .encoding
                .unpack(&image.blob()[at..at + size])
                .ok_or_else(|| VbiosError::format("failed to unpack source field bytes"))?;
            target[at..at + size].copy_from_slice(chunk);
            writes.push((at, at + size));
            if target[at..at + size] != image.blob()[at..at + size] {
                let written = if !binding.layout.is_empty() {
                    binding
                        .encoding
                        .unpack(chunk)
                        .ok_or_else(|| VbiosError::format("failed to unpack layout bytes"))?
                } else {
                    decoded
                };
                edits.push(json!({
                    "field": key,
                    "offset": at,
                    "before": old.to_json_value()?,
                    "after": written.to_json_value()?,
                    "stored_units": if !binding.layout.is_empty() { "layout byte" } else { unit_label },
                }));
            }
        }

        if !binding.companion.is_empty() {
            if !canonical.contains_key(key) {
                return Err(VbiosError::new(
                    "INVALID_FIELD_EVIDENCE",
                    format!("{key} must use the reviewed complete binding"),
                ));
            }
            for (at, data) in binding.companion_for(decoded.as_exact_i64()) {
                let size = data.len();
                check_owned(&parser, *at, size)?;
                claim(&mut allowed, *at, size)?;
                target[*at..*at + size].copy_from_slice(data);
                writes.push((*at, *at + size));
                if data.as_slice() != &image.blob()[*at..*at + size] {
                    edits.push(json!({
                        "field": key,
                        "offset": *at,
                        "before": hex_encode(&image.blob()[*at..*at + size]),
                        "after": hex_encode(data),
                        "stored_units": "raw bytes",
                    }));
                }
            }
        }

        if !binding.followers.is_empty() || !binding.capped.is_empty() {
            if !canonical.contains_key(key) {
                return Err(VbiosError::new(
                    "INVALID_FIELD_EVIDENCE",
                    format!("{key} must use the reviewed complete binding"),
                ));
            }
            let width = binding.encoding.byte_size();
            let stored = binding
                .encoding
                .unpack(&image.blob()[binding.offsets[0]..binding.offsets[0] + width])
                .ok_or_else(|| VbiosError::format("failed to unpack stored primary offset"))?;
            for &at in binding.followers.iter().chain(binding.capped.iter()) {
                let old = binding
                    .encoding
                    .unpack(&image.blob()[at..at + width])
                    .ok_or_else(|| VbiosError::format("failed to unpack follower offset"))?;
                let is_follower = binding.followers.contains(&at);
                let new_val = if decoded.value_gt(stored) && is_follower {
                    decoded
                } else {
                    old.value_min(decoded)
                };
                let data = binding.encoding.pack_stored(new_val).map_err(|_| {
                    VbiosError::new("UNREPRESENTABLE_VALUE", format!("{key} does not fit its encoding"))
                })?;
                check_owned(&parser, at, data.len())?;
                claim(&mut allowed, at, data.len())?;
                target[at..at + data.len()].copy_from_slice(&data);
                writes.push((at, at + data.len()));
                if new_val != old {
                    edits.push(json!({
                        "field": key,
                        "offset": at,
                        "before": old.to_json_value()?,
                        "after": new_val.to_json_value()?,
                        "stored_units": unit_label,
                    }));
                }
            }
        }
    }

    // 14. Integrity repair (SHA-384 + directory + additive checksums on Blackwell; additive checksums + tail check on TableRom).
    let mut touched_objects: Vec<u32> = Vec::new();
    let mut repairs: Vec<Value> = Vec::new();
    if !edits.is_empty() {
        match &parser {
            RomBackend::Blackwell(bw) => {
                let outcome = bw.repair_writes(&mut target, &writes, &mut allowed)?;
                touched_objects = outcome.touched_objects;
                repairs = outcome
                    .repairs
                    .into_iter()
                    .map(|r| serde_json::to_value(r).expect("BlackwellRepair serialization cannot fail"))
                    .collect();
            }
            RomBackend::Table(table) => {
                for &(start, end) in table.image_regions() {
                    let region_written = writes.iter().any(|&(a, b)| a < end && start < b);
                    let region_allowed = allowed.range(start..end).next().is_some();
                    if !region_written && !region_allowed {
                        continue;
                    }
                    let mut tail = checksum_tail(table.blob(), end, table.family());
                    if tail.is_none() && end >= 20 && table.blob()[end - 20..end - 1] == X86_FILLER_TAIL {
                        tail = Some(X86_FILLER_TAIL.len());
                    }
                    let Some(tail) = tail else {
                        return Err(VbiosError::new(
                            "UNSUPPORTED_CHECKSUM_LAYOUT",
                            "data image lacks reviewed checksum padding",
                        ));
                    };
                    if allowed.range((end - 1 - tail)..(end - 1)).next().is_some() {
                        return Err(VbiosError::new(
                            "CONFLICTING_FIELDS",
                            "explicit field overlaps the checksum padding",
                        ));
                    }
                    let csum_at = end - 1;
                    if allowed.contains(&csum_at) {
                        return Err(VbiosError::new(
                            "CONFLICTING_FIELDS",
                            "explicit field overlaps the checksum byte",
                        ));
                    }
                    let sum = target[start..end].iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
                    target[csum_at] = target[csum_at].wrapping_sub(sum);
                    allowed.insert(csum_at);
                    repairs.push(json!({
                        "kind": "additive_checksum",
                        "offset": csum_at,
                    }));
                }
            }
        }
    }

    // 15. Reparse and verify structural identity + byte-diff audit.
    let output = image.with_bytes(target, image.name());
    let rebuilt = backend(&output, true)?;
    if rebuilt.integrity().get("valid").and_then(Value::as_bool) != Some(true) {
        return Err(VbiosError::new(
            "INTEGRITY_FAILED",
            "edited image failed full integrity validation",
        ));
    }
    match (&parser, &rebuilt) {
        (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) => {
            if r.pci_images != p.pci_images
                || r.directory != p.directory
                || r.objects != p.objects
                || r.tokens != p.tokens
            {
                return Err(VbiosError::new("IDENTITY_CHANGED", "edit changed structural identity"));
            }
            if r.legacy_directory != p.legacy_directory || r.legacy_objects != p.legacy_objects {
                return Err(VbiosError::new(
                    "IDENTITY_CHANGED",
                    "edit changed the legacy object directory",
                ));
            }
            if p.legacy_valid() && !r.legacy_valid() {
                return Err(VbiosError::new(
                    "INTEGRITY_FAILED",
                    "edited image failed legacy directory validation",
                ));
            }
        }
        (RomBackend::Table(p), RomBackend::Table(r)) => {
            if r.pci_images() != p.pci_images() || r.tokens() != p.tokens() {
                return Err(VbiosError::new("IDENTITY_CHANGED", "edit changed structural identity"));
            }
        }
        _ => {
            return Err(VbiosError::new("IDENTITY_CHANGED", "edit changed structural identity"));
        }
    }

    let ranges = byte_diff_ranges(image.blob(), output.blob());
    for r in &ranges {
        let a = r["start"].as_u64().unwrap() as usize;
        let b = r["end_exclusive"].as_u64().unwrap() as usize;
        for at in a..b {
            if !allowed.contains(&at) {
                return Err(VbiosError::new(
                    "UNDECLARED_CHANGE",
                    "edit changed bytes outside declared fields/integrity bytes",
                ));
            }
        }
    }

    // 16. Top-level override profile check (GB20x ASUS XOC).
    if let (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) = (&parser, &rebuilt) {
        if let Some(source_top) = p.top_power_profile() {
            if r.matching_power_profiles().is_ok() {
                match r.selected_top_profile() {
                    Err(exc) => {
                        let policy = exc.details.get("policy").and_then(Value::as_u64).map(|v| v as usize);
                        let field_name = exc.details.get("field").and_then(Value::as_str);
                        let mut key = TOP_PROFILE_ENTRIES.iter().find_map(|&(k, entries)| {
                            entries
                                .iter()
                                .any(|&(pol, fname)| Some(pol) == policy && Some(fname) == field_name)
                                .then_some(k.to_string())
                        });
                        if key.as_ref().is_none_or(|k| !changes.contains_key(k)) {
                            let fallback = changes
                                .keys()
                                .filter(|k| TOP_PROFILE_ENTRIES.iter().any(|&(tk, _)| tk == k.as_str()))
                                .cloned()
                                .collect::<BTreeSet<_>>()
                                .into_iter()
                                .next();
                            if fallback.is_some() {
                                key = fallback;
                            }
                        }
                        let joint_fields: Vec<String> = if !joint.is_empty() {
                            joint.iter().cloned().collect()
                        } else {
                            changes.keys().cloned().collect::<BTreeSet<_>>().into_iter().collect()
                        };
                        let details = json!({
                            "field": key,
                            "bounds": Value::Null,
                            "profile": source_top.index,
                            "joint_fields": joint_fields,
                        });
                        if exc.details.get("ordering").and_then(Value::as_bool) == Some(true) {
                            let k_display = key.as_deref().unwrap_or("None");
                            return Err(VbiosError::with_details(
                                "OUT_OF_BOUNDS",
                                format!(
                                    "{k_display} violates the minimum/default/maximum ordering of the joint result"
                                ),
                                details,
                            ));
                        }
                        let in_matching = r
                            .matching_power_profiles()
                            .map(|mp| mp.iter().any(|m| m.index == source_top.index))
                            .unwrap_or(false);
                        let reason = if in_matching {
                            "it would equal the base table and become a matching profile; keep at least one of its values below the base table".to_string()
                        } else {
                            exc.message
                        };
                        return Err(VbiosError::with_details(
                            "OUT_OF_BOUNDS",
                            format!(
                                "override profile {} would no longer be the profile selected at the top level: {reason}",
                                source_top.index
                            ),
                            details,
                        ));
                    }
                    Ok(target_top) => {
                        if target_top.index != source_top.index {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "the top-level override profile must stay the same",
                            ));
                        }
                    }
                }
            }
        }
    }

    // 17. Zero-RPM temperature pair rising check.
    let sorted_change_keys: Vec<String> = changes.keys().cloned().collect::<BTreeSet<_>>().into_iter().collect();
    for key in &sorted_change_keys {
        let Some(binding) = canonical.get(key) else {
            continue;
        };
        if !ZERO_RPM_PAIR_SEMANTICS.contains(&binding.descriptor.value_semantics.as_str()) {
            continue;
        }
        let upper = binding.descriptor.value_semantics == ZERO_RPM_PAIR_SEMANTICS[1];
        let partner = if upper {
            key.replace("_high_", "_low_")
        } else {
            key.replace("_low_", "_high_")
        };
        if !reviewed.contains_key(&partner) {
            continue;
        }
        let base_at = binding.offsets[0] - if upper { 2 } else { 0 };
        let low = u16::from_le_bytes([output.blob()[base_at], output.blob()[base_at + 1]]);
        let high = u16::from_le_bytes([output.blob()[base_at + 2], output.blob()[base_at + 3]]);
        if !(low < high) {
            let (lower, top) = if upper {
                (partner.as_str(), key.as_str())
            } else {
                (key.as_str(), partner.as_str())
            };
            let mut jf = vec![key.clone(), partner.clone()];
            jf.sort();
            let prev_high_c = (Decimal::from(i32::from(high) - 1) / Decimal::from(32))
                .normalize()
                .to_string();
            return Err(VbiosError::with_details(
                "OUT_OF_BOUNDS",
                format!(
                    "{top} ({} C) must stay above {lower} ({} C); set {lower} to {prev_high_c} C or less in the same edit",
                    celsius_text(high),
                    celsius_text(low),
                ),
                json!({
                    "field": lower,
                    "bounds": {
                        "minimum": f64::from(FAN_ZERO_RPM_TEMP_FLOOR) / 32.0,
                        "maximum": (i32::from(high) - 1) as f64 / 32.0,
                    },
                    "joint_fields": jf,
                }),
            ));
        }
    }

    // 18. Zero-RPM power pair rising check.
    for key in &sorted_change_keys {
        let Some(binding) = canonical.get(key) else {
            continue;
        };
        if !FAN_ZERO_RPM_POWER_SEMANTICS.contains(&binding.descriptor.value_semantics.as_str()) {
            continue;
        }
        let upper = binding.descriptor.value_semantics == FAN_ZERO_RPM_POWER_SEMANTICS[1];
        let partner = if upper {
            key.replace("_high_", "_low_")
        } else {
            key.replace("_low_", "_high_")
        };
        let base_at = binding.offsets[0] - if upper { 4 } else { 0 };
        let low = u32::from_le_bytes(output.blob()[base_at..base_at + 4].try_into().unwrap());
        let high = u32::from_le_bytes(output.blob()[base_at + 4..base_at + 8].try_into().unwrap());
        if !(low < high) {
            let (lower, top) = if upper {
                (partner.as_str(), key.as_str())
            } else {
                (key.as_str(), partner.as_str())
            };
            let mut jf = vec![key.clone(), partner.clone()];
            jf.sort();
            return Err(VbiosError::with_details(
                "OUT_OF_BOUNDS",
                format!(
                    "{top} ({} W) must stay above {lower} ({} W); set {lower} below it in the same edit",
                    format_g(f64::from(high) / 1000.0),
                    format_g(f64::from(low) / 1000.0),
                ),
                json!({
                    "field": lower,
                    "bounds": {
                        "minimum": f64::from(FAN_ZERO_RPM_POWER_FLOOR) / 1000.0,
                        "maximum": f64::from(high.saturating_sub(1)) / 1000.0,
                    },
                    "joint_fields": jf,
                }),
            ));
        }
    }

    // 19. Notebook base TGP ordering check.
    keep_notebook_base(&parser, &rebuilt, &output, &changes)?;

    // 20. Joint ordering-group & voltage post-edit bounds check.
    let mut checked: BTreeSet<String> = joint.clone();
    let mut kept: BTreeSet<String> = BTreeSet::new();
    if !voltages.is_empty() {
        for (key, b) in &canonical {
            if b.descriptor.units == "mV" {
                checked.insert(key.clone());
            }
        }
        for (key, b) in &reviewed {
            if !changes.contains_key(key) && b.descriptor.units == "mV" && b.descriptor.editable {
                kept.insert(key.clone());
            }
        }
    }
    if !checked.is_empty() || !kept.is_empty() {
        let after_reviewed = collect_reviewed(&output, &rebuilt, reviewed_override);
        let mut checked_order: Vec<String> = checked.iter().cloned().collect();
        checked_order
            .sort_by(|a, b| (a == "notebook_base_tgp_w", a.as_str()).cmp(&(b == "notebook_base_tgp_w", b.as_str())));
        let joint_fields_vec: Vec<String> = checked.iter().cloned().collect();
        for key in &checked_order {
            let after = after_reviewed.get(key);
            let bounds = after.map(|b| &b.descriptor.bounds);
            let amount = parse_amount(&changes[key], key)?;
            let out = match (after, bounds) {
                (Some(after_b), Some(b)) => {
                    !within(amount, b.minimum.as_ref(), b.maximum.as_ref())
                        || (!joint.contains(key) && !after_b.descriptor.editable)
                }
                _ => true,
            };
            if out {
                let reported_bounds = bounds
                    .filter(|b| b.minimum.as_ref().is_some_and(|v| !v.is_null()))
                    .map(|b| serde_json::to_value(b).unwrap_or(Value::Null))
                    .unwrap_or(Value::Null);
                return Err(VbiosError::with_details(
                    "OUT_OF_BOUNDS",
                    format!("{key} violates the minimum/default/maximum ordering of the joint result"),
                    json!({
                        "field": key,
                        "bounds": reported_bounds,
                        "joint_fields": joint_fields_vec,
                    }),
                ));
            }
        }
        for key in &kept {
            if !after_reviewed.get(key).is_some_and(|b| b.descriptor.editable) {
                let mut jf: BTreeSet<String> = changes.keys().cloned().collect();
                jf.insert(key.clone());
                return Err(VbiosError::with_details(
                    "OUT_OF_BOUNDS",
                    format!("{key} would be outside its range in the result; change it in the same edit"),
                    json!({
                        "field": key,
                        "bounds": Value::Null,
                        "joint_fields": jf.into_iter().collect::<Vec<_>>(),
                    }),
                ));
            }
        }
    }

    // 21. REL <= ALT evaluated voltage curve check.
    if !voltages.is_empty() {
        keep_rel_below_alt(&parser, &rebuilt, &changes, &available)?;
    }

    // 22. Power rows and override profile preservation checks.
    check_power_preservation(
        &parser,
        &rebuilt,
        image,
        &output,
        &canonical,
        &exceptions,
        &rated_ceiling,
    )?;

    // 23. Clock offset range preservation checks.
    check_clock_preservation(&parser, &rebuilt)?;

    // 24. Rail limits, extended equations, Turing boot equations, rail table, runtime hooks, VMIN, and GPC curve checks.
    check_rail_and_vfe_preservation(&parser, &rebuilt, image, &output, &canonical, &changes, &reviewed)?;

    // 25. Fan cooler tables preservation + zero-RPM start temperature rule.
    check_fan_preservation(&parser, &rebuilt, image, &output, &canonical, &reviewed, &changes)?;

    // 26. Thermal policy table and factory clock record preservation.
    check_thermal_and_factory_preservation(&parser, image, &output, &canonical)?;

    // 27. Advanced PERF_CF and LPWR tables preservation + target < jump rule.
    check_advanced_preservation(&parser, &rebuilt, image, &output, &canonical, &changes)?;

    // 28. Post-reparse version identity and value postcondition checks.
    let before_meta = metadata(image);
    let after_meta = metadata(&output);
    if before_meta.versions != after_meta.versions {
        return Err(VbiosError::new(
            "IDENTITY_CHANGED",
            "editing BIOS identity is unsupported",
        ));
    }
    let (after_bindings, _) = selected_registry.bindings(&output, &rebuilt)?;
    let before_fields_vec: Vec<FieldDescriptor> = bindings.iter().map(|b| b.descriptor.clone()).collect();
    let after_fields_vec: Vec<FieldDescriptor> = after_bindings.iter().map(|b| b.descriptor.clone()).collect();
    let before_fields: BTreeMap<String, &FieldDescriptor> =
        before_fields_vec.iter().map(|f| (f.key.clone(), f)).collect();
    let by_after: BTreeMap<String, &FieldDescriptor> = after_fields_vec.iter().map(|f| (f.key.clone(), f)).collect();

    let mut switched_off: BTreeSet<String> = BTreeSet::new();
    for (key, value) in &changes {
        if !by_after.contains_key(key) && lpwr_off_without_switch(canonical.get(key), value, key, &rebuilt)? {
            switched_off.insert(key.clone());
        }
    }
    let mut unchanged: BTreeSet<String> = BTreeSet::new();
    for (key, value) in &changes {
        if by_after.contains_key(key) {
            continue;
        }
        let Some(canon) = canonical.get(key) else {
            continue;
        };
        let dep_switched = canon
            .descriptor
            .depends_on
            .as_ref()
            .is_some_and(|d| switched_off.contains(&d.field));
        if !dep_switched {
            continue;
        }
        let cur_same = canon
            .descriptor
            .current
            .as_ref()
            .and_then(value_to_decimal)
            .is_some_and(|cur| parse_amount(value, key).ok() == Some(cur));
        let width = canon.encoding.byte_size();
        let bytes_same = canon
            .offsets
            .iter()
            .all(|&at| image.blob()[at..at + width] == output.blob()[at..at + width]);
        if cur_same && bytes_same {
            unchanged.insert(key.clone());
        }
    }

    for (key, value) in &changes {
        if switched_off.contains(key) || unchanged.contains(key) {
            continue;
        }
        let survived = by_after
            .get(key)
            .and_then(|f| f.current.as_ref())
            .and_then(value_to_decimal)
            .is_some_and(|cur| parse_amount(value, key).ok() == Some(cur));
        if !survived {
            return Err(VbiosError::new(
                "POSTCONDITION_FAILED",
                format!("{key} did not survive format reparse"),
            ));
        }
    }

    // 29. Build manifest.
    let mut affected_fields: Vec<Value> = Vec::new();
    for f in &after_fields_vec {
        if let Some(prev) = before_fields.get(&f.key) {
            if !json_opt_numerically_equal(prev.current.as_ref(), f.current.as_ref()) {
                affected_fields.push(json!({
                    "field": f.key,
                    "before": prev.current,
                    "after": f.current,
                    "units": f.units,
                    "requested": changes.contains_key(&f.key),
                }));
            }
        }
    }
    for key in &switched_off {
        if let Some(prev) = before_fields.get(key) {
            if !json_opt_numerically_equal(prev.current.as_ref(), Some(&json!(0))) {
                affected_fields.push(json!({
                    "field": key,
                    "before": prev.current,
                    "after": 0,
                    "units": prev.units,
                    "requested": true,
                }));
            }
        }
    }

    let mut rated_changes: BTreeSet<String> = BTreeSet::new();
    for e in &edits {
        let field = e["field"].as_str().unwrap_or("");
        let offset = e["offset"].as_u64().unwrap_or(0) as usize;
        let is_default_exc = PRESERVATION_EXCEPTIONS
            .iter()
            .any(|&(k, attr)| k == field && attr == "default_raw");
        if is_default_exc || (field == "power_max_w" && rated_ceiling.contains(&offset)) {
            rated_changes.insert(field.to_string());
        }
    }
    let rated_changes_vec: Vec<String> = rated_changes.into_iter().collect();

    let mut requested = Map::new();
    for (k, v) in &changes {
        requested.insert(k.clone(), json!(value_as_requested_string(v)));
    }
    let mut sorted_objects = touched_objects;
    sorted_objects.sort_unstable();
    let changed_bytes: u64 = ranges
        .iter()
        .map(|r| r["end_exclusive"].as_u64().unwrap() - r["start"].as_u64().unwrap())
        .sum();
    let mut after_integrity = rebuilt.integrity();
    if let Some(iobj) = after_integrity.as_object_mut() {
        iobj.insert(
            "scope".to_string(),
            json!("recognized format integrity; cryptographic signatures unverified"),
        );
    }

    let manifest = json!({
        "schema_version": 1,
        "operation": if dry_run { "plan" } else { "edit" },
        "source": image.name(),
        "source_sha256": image.sha256(),
        "original_source_sha256": image.source_sha256(),
        "output_sha256": output.sha256(),
        "size": output.len(),
        "pci_device": after_meta.pci_device,
        "format": rebuilt.format_name(),
        "requested": Value::Object(requested),
        "edits": edits,
        "affected_fields": affected_fields,
        "integrity_repairs": repairs,
        "changed_object_ids": sorted_objects,
        "changed_bytes": changed_bytes,
        "byte_ranges": ranges,
        "before": {
            "fields": before_fields_vec,
            "sha256": image.sha256(),
        },
        "after": {
            "fields": after_fields_vec,
            "sha256": output.sha256(),
        },
        "integrity": after_integrity,
        "preservation": {
            "factory_defaults": rated_changes_vec.is_empty(),
            "changed_rated_defaults": rated_changes_vec,
            "identity_and_unknown_bytes": true,
            "temperature_coefficients": true,
            "archive_tail": true,
        },
        "runtime_validation": {
            "new_edit_hardware_tested": false,
            "source_hardware_tested": Value::Null,
        },
        "cryptographic_signatures": "not verified or regenerated",
    });

    Ok(EditResult {
        image: output,
        manifest,
    })
}

// ---------------------------------------------------------------------------
// Post-edit preservation helpers (split cleanly for readability)
// ---------------------------------------------------------------------------

fn check_power_preservation(
    parser: &RomBackend,
    rebuilt: &RomBackend,
    image: &BiosImage,
    output: &BiosImage,
    canonical: &BTreeMap<String, FieldBinding>,
    exceptions: &BTreeMap<&str, BTreeSet<usize>>,
    rated_ceiling: &BTreeSet<usize>,
) -> VbiosResult<()> {
    let minimum_indices = exceptions.get("minimum_raw").cloned().unwrap_or_default();
    let default_indices = exceptions.get("default_raw").cloned().unwrap_or_default();
    let mut linked_bytes: BTreeSet<usize> = BTreeSet::new();
    for (key, binding) in canonical {
        if PRESERVATION_EXCEPTIONS
            .iter()
            .any(|&(k, attr)| k == key && matches!(attr, "linked_limit" | "base_tgp" | "battery_limit"))
        {
            for &start in &binding.offsets {
                linked_bytes.extend(start..start + 4);
            }
        }
    }

    let check_header = |table: usize, header_size: usize| -> VbiosResult<()> {
        let mut slot: BTreeSet<usize> = BTreeSet::new();
        for binding in canonical.values() {
            if binding.descriptor.value_semantics == RUNTIME_LIMIT_SEMANTICS {
                slot.extend(binding.offsets.iter().copied());
            } else if binding.descriptor.value_semantics == DNOTIFIER_SEMANTICS {
                for &start in &binding.offsets {
                    slot.extend(start..start + 4);
                }
            }
        }
        for at in table..table + header_size {
            if image.blob()[at] != output.blob()[at] && !slot.contains(&at) {
                return Err(VbiosError::new(
                    "PRESERVED_FIELD_CHANGED",
                    "power table header identity must be preserved",
                ));
            }
        }
        Ok(())
    };

    let mut default_offsets: BTreeSet<usize> = rated_ceiling.clone();
    for binding in canonical.values() {
        default_offsets.extend(binding.followers.iter().copied());
        default_offsets.extend(binding.capped.iter().copied());
    }
    for (key, binding) in canonical {
        if PRESERVATION_EXCEPTIONS
            .iter()
            .any(|&(k, attr)| k == key && attr == "default_raw")
        {
            default_offsets.extend(binding.offsets.iter().copied());
        }
    }

    match (parser, rebuilt) {
        (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) => {
            let Ok(source_rows) = p.power_rows() else {
                return Ok(());
            };
            let target_rows = r
                .power_rows()
                .map_err(|_| VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated a recognized power table"))?;
            if source_rows.len() != target_rows.len() {
                return Err(VbiosError::new(
                    "PRESERVED_FIELD_CHANGED",
                    "power policy count must be preserved",
                ));
            }
            for (i, (left, right)) in source_rows.iter().zip(target_rows.iter()).enumerate() {
                if !default_indices.contains(&i) && left.default_raw != right.default_raw {
                    return Err(VbiosError::new(
                        "FACTORY_DEFAULT_CHANGED",
                        "power factory/rated defaults must be preserved",
                    ));
                }
            }
            let table = p.pointer('P', 0x2C)?;
            let header_size = image.blob()[table + 1] as usize;
            let stride = image.blob()[table + 2] as usize;
            check_header(table, header_size)?;

            for (index, (left, right)) in source_rows.iter().zip(target_rows.iter()).enumerate() {
                if !minimum_indices.contains(&index) && left.minimum_raw != right.minimum_raw {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "unrequested power minima must be preserved",
                    ));
                }
                let id_same = left.row == right.row
                    && left.row_type == right.row_type
                    && left.offset == right.offset
                    && (minimum_indices.contains(&index) || left.minimum_raw == right.minimum_raw)
                    && (default_indices.contains(&index) || left.default_raw == right.default_raw);
                if !id_same {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "power row identity must be preserved",
                    ));
                }
                let row = left.offset;
                let mut row_allowed: BTreeSet<usize> = (row + 21..row + 25).collect();
                if minimum_indices.contains(&index) {
                    row_allowed.extend(row + 13..row + 17);
                }
                if default_indices.contains(&index) {
                    row_allowed.extend(row + 17..row + 21);
                }
                row_allowed.extend(linked_bytes.range(row..row + stride).copied());
                for at in row..row + stride {
                    if image.blob()[at] != output.blob()[at] && !row_allowed.contains(&at) {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "unrequested power row bytes must be preserved",
                        ));
                    }
                }
                if left.minimum_raw <= left.default_raw
                    && left.default_raw <= left.maximum_raw
                    && !(right.minimum_raw <= right.default_raw && right.default_raw <= right.maximum_raw)
                {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "power minimum/default/maximum ordering must be preserved",
                    ));
                }
            }

            if let Ok(source_profiles) = p.power_profiles() {
                let target_profiles = r.power_profiles().map_err(|_| {
                    VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated recognized power profiles")
                })?;
                let changeable = |field: PowerProfileField, off: usize| {
                    field == PowerProfileField::Maximum || default_offsets.contains(&off)
                };
                if source_profiles.len() != target_profiles.len() {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "power profile defaults and selectors must be preserved",
                    ));
                }
                for (sp, tp) in source_profiles.iter().zip(target_profiles.iter()) {
                    if sp.index != tp.index || sp.offset != tp.offset || sp.entries.len() != tp.entries.len() {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "power profile defaults and selectors must be preserved",
                        ));
                    }
                    for (se, te) in sp.entries.iter().zip(tp.entries.iter()) {
                        let value_ok = changeable(se.field, se.value_offset) || se.value_raw == te.value_raw;
                        if se.policy != te.policy
                            || se.field != te.field
                            || se.value_offset != te.value_offset
                            || !value_ok
                        {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "power profile defaults and selectors must be preserved",
                            ));
                        }
                    }
                }
                let src_matching: BTreeSet<usize> = p.matching_power_profiles()?.into_iter().map(|m| m.index).collect();
                let dst_matching: BTreeSet<usize> = r.matching_power_profiles()?.into_iter().map(|m| m.index).collect();
                if !src_matching.is_subset(&dst_matching) {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "matching override profiles must stay matching",
                    ));
                }
                for (before_p, after_p) in source_profiles.iter().zip(target_profiles.iter()) {
                    let before_entries: Vec<(usize, &str, u32)> = before_p
                        .entries
                        .iter()
                        .map(|e| (e.policy, e.field.as_str(), e.value_raw))
                        .collect();
                    let after_entries: Vec<(usize, &str, u32)> = after_p
                        .entries
                        .iter()
                        .map(|e| (e.policy, e.field.as_str(), e.value_raw))
                        .collect();
                    let bpairs = profile_pairs_u32(&before_entries);
                    let apairs = profile_pairs_u32(&after_entries);
                    for (policy, (b_def, b_max)) in bpairs {
                        if b_def <= b_max {
                            let (a_def, a_max) = apairs[&policy];
                            if a_def > a_max {
                                return Err(VbiosError::with_details(
                                    "OUT_OF_BOUNDS",
                                    "override profile default must not exceed its maximum",
                                    json!({ "profile": after_p.index, "policy": policy }),
                                ));
                            }
                        }
                    }
                }
                if p.tokens.get(&'P').is_some_and(|t| t.size >= 0xF8) {
                    if let Ok(profile_table) = p.pointer('P', 0xF4) {
                        let mut profile_allowed: BTreeSet<usize> = BTreeSet::new();
                        for sp in &source_profiles {
                            for se in &sp.entries {
                                if changeable(se.field, se.value_offset) {
                                    profile_allowed.extend(se.value_offset..se.value_offset + 4);
                                }
                            }
                        }
                        for at in profile_table..profile_table + PROFILE_BYTES {
                            if image.blob()[at] != output.blob()[at] && !profile_allowed.contains(&at) {
                                return Err(VbiosError::new(
                                    "PRESERVED_FIELD_CHANGED",
                                    "power profile metadata and opaque bytes must be preserved",
                                ));
                            }
                        }
                    }
                }
            }
        }
        (RomBackend::Table(p), RomBackend::Table(r)) => {
            let Ok(source_rows) = p.power_rows() else {
                return Ok(());
            };
            let target_rows = r
                .power_rows()
                .map_err(|_| VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated a recognized power table"))?;
            if source_rows.len() != target_rows.len() {
                return Err(VbiosError::new(
                    "PRESERVED_FIELD_CHANGED",
                    "power policy count must be preserved",
                ));
            }
            for (i, (left, right)) in source_rows.iter().zip(target_rows.iter()).enumerate() {
                if !default_indices.contains(&i) && left.default_raw != right.default_raw {
                    return Err(VbiosError::new(
                        "FACTORY_DEFAULT_CHANGED",
                        "power factory/rated defaults must be preserved",
                    ));
                }
            }
            let table = p.pointer('P', 0x2C)?;
            let header_size = image.blob()[table + 1] as usize;
            let stride = image.blob()[table + 2] as usize;
            check_header(table, header_size)?;

            for (index, (left, right)) in source_rows.iter().zip(target_rows.iter()).enumerate() {
                if !minimum_indices.contains(&index) && left.minimum_raw != right.minimum_raw {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "unrequested power minima must be preserved",
                    ));
                }
                let id_same = left.row == right.row
                    && left.policy_type == right.policy_type
                    && left.flags == right.flags
                    && left.offset == right.offset
                    && left.maximum_offset == right.maximum_offset
                    && left.limit_unit == right.limit_unit
                    && (minimum_indices.contains(&index) || left.minimum_raw == right.minimum_raw)
                    && (default_indices.contains(&index) || left.default_raw == right.default_raw);
                if !id_same {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "power row identity must be preserved",
                    ));
                }
                let row = left.offset;
                let max_at = left.maximum_offset;
                let mut row_allowed: BTreeSet<usize> = (max_at..max_at + 4).collect();
                if minimum_indices.contains(&index) {
                    row_allowed.extend(max_at - 8..max_at - 4);
                }
                if default_indices.contains(&index) {
                    row_allowed.extend(max_at - 4..max_at);
                }
                row_allowed.extend(linked_bytes.range(row..row + stride).copied());
                for at in row..row + stride {
                    if image.blob()[at] != output.blob()[at] && !row_allowed.contains(&at) {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "unrequested power row bytes must be preserved",
                        ));
                    }
                }
                if left.minimum_raw <= left.default_raw
                    && left.default_raw <= left.maximum_raw
                    && !(right.minimum_raw <= right.default_raw && right.default_raw <= right.maximum_raw)
                {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "power minimum/default/maximum ordering must be preserved",
                    ));
                }
            }

            if let Ok(source_profiles) = p.power_profiles() {
                let target_profiles = r.power_profiles().map_err(|_| {
                    VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated recognized power profiles")
                })?;
                let canonical_offsets: BTreeSet<usize> =
                    canonical.values().flat_map(|b| b.offsets.iter().copied()).collect();
                if source_profiles.len() != target_profiles.len() {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "power profile defaults and selectors must be preserved",
                    ));
                }
                for (sp, tp) in source_profiles.iter().zip(target_profiles.iter()) {
                    if sp.index != tp.index || sp.offset != tp.offset || sp.entries.len() != tp.entries.len() {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "power profile defaults and selectors must be preserved",
                        ));
                    }
                    for (se, te) in sp.entries.iter().zip(tp.entries.iter()) {
                        let value_ok = canonical_offsets.contains(&se.value_offset) || se.value_raw == te.value_raw;
                        if se.policy != te.policy
                            || se.field != te.field
                            || se.value_offset != te.value_offset
                            || !value_ok
                        {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "power profile defaults and selectors must be preserved",
                            ));
                        }
                    }
                }
                let src_matching: BTreeSet<usize> = p.matching_power_profiles()?.into_iter().map(|m| m.index).collect();
                let dst_matching: BTreeSet<usize> = r.matching_power_profiles()?.into_iter().map(|m| m.index).collect();
                if !src_matching.is_subset(&dst_matching) {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "matching override profiles must stay matching",
                    ));
                }
                for (before_p, after_p) in source_profiles.iter().zip(target_profiles.iter()) {
                    let before_entries: Vec<(usize, &str, u32)> = before_p
                        .entries
                        .iter()
                        .map(|e| (e.policy, e.field.as_str(), e.value_raw))
                        .collect();
                    let after_entries: Vec<(usize, &str, u32)> = after_p
                        .entries
                        .iter()
                        .map(|e| (e.policy, e.field.as_str(), e.value_raw))
                        .collect();
                    let bpairs = profile_pairs_u32(&before_entries);
                    let apairs = profile_pairs_u32(&after_entries);
                    for (policy, (b_def, b_max)) in bpairs {
                        if b_def <= b_max {
                            let (a_def, a_max) = apairs[&policy];
                            if a_def > a_max {
                                return Err(VbiosError::with_details(
                                    "OUT_OF_BOUNDS",
                                    "override profile default must not exceed its maximum",
                                    json!({ "profile": after_p.index, "policy": policy }),
                                ));
                            }
                        }
                    }
                }
                if let Ok(Some(profile_table)) = p.profile_table() {
                    let mut base_allowed: BTreeSet<usize> = BTreeSet::new();
                    for sp in &source_profiles {
                        for se in &sp.entries {
                            if canonical_offsets.contains(&se.value_offset) {
                                base_allowed.extend(se.value_offset..se.value_offset + 4);
                            }
                        }
                    }
                    let tables = p.copy_offsets(profile_table, PROFILE_BYTES)?;
                    let mut profile_allowed: BTreeSet<usize> = BTreeSet::new();
                    for &copy in &tables {
                        for &at in &base_allowed {
                            profile_allowed.insert(copy + at - profile_table);
                        }
                    }
                    for &start in &tables {
                        for at in start..start + PROFILE_BYTES {
                            if image.blob()[at] != output.blob()[at] && !profile_allowed.contains(&at) {
                                return Err(VbiosError::new(
                                    "PRESERVED_FIELD_CHANGED",
                                    "power profile metadata and opaque bytes must be preserved",
                                ));
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }

    Ok(())
}

fn check_clock_preservation(parser: &RomBackend, rebuilt: &RomBackend) -> VbiosResult<()> {
    match (parser, rebuilt) {
        (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) => {
            let Ok(src) = p.clock_ranges() else {
                return Ok(());
            };
            let dst = r
                .clock_ranges()
                .map_err(|_| VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated a recognized clock table"))?;
            if src.len() != dst.len() {
                return Err(VbiosError::new(
                    "PRESERVED_FIELD_CHANGED",
                    "clock row identity must be preserved",
                ));
            }
            for (l, right) in src.iter().zip(dst.iter()) {
                if l.row != right.row
                    || l.domain != right.domain
                    || l.minimum_offset != right.minimum_offset
                    || l.maximum_offset != right.maximum_offset
                {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "clock row identity must be preserved",
                    ));
                }
                if l.minimum_mhz <= 0 && 0 <= l.maximum_mhz && !(right.minimum_mhz <= 0 && 0 <= right.maximum_mhz) {
                    return Err(VbiosError::with_details(
                        "OUT_OF_BOUNDS",
                        "clock offset ranges must keep minimum <= 0 <= maximum",
                        json!({ "clock_row": right.row, "domain": right.domain }),
                    ));
                }
            }
        }
        (RomBackend::Table(p), RomBackend::Table(r)) => {
            let Ok(src) = p.clock_ranges() else {
                return Ok(());
            };
            let dst = r
                .clock_ranges()
                .map_err(|_| VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated a recognized clock table"))?;
            if src.len() != dst.len() {
                return Err(VbiosError::new(
                    "PRESERVED_FIELD_CHANGED",
                    "clock row identity must be preserved",
                ));
            }
            for (l, right) in src.iter().zip(dst.iter()) {
                if l.row != right.row
                    || l.domain != right.domain
                    || l.minimum_offset != right.minimum_offset
                    || l.maximum_offset != right.maximum_offset
                    || l.range_stored != right.range_stored
                {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "clock row identity must be preserved",
                    ));
                }
                if l.minimum_mhz <= 0 && 0 <= l.maximum_mhz && !(right.minimum_mhz <= 0 && 0 <= right.maximum_mhz) {
                    return Err(VbiosError::with_details(
                        "OUT_OF_BOUNDS",
                        "clock offset ranges must keep minimum <= 0 <= maximum",
                        json!({ "clock_row": right.row, "domain": right.domain }),
                    ));
                }
                if matches!(p.family(), Family::Ampere | Family::Turing)
                    && (l.minimum_mhz, l.maximum_mhz) != (0, 0)
                    && (right.minimum_mhz, right.maximum_mhz) == (0, 0)
                {
                    let article = if p.family() == Family::Ampere {
                        "an Ampere"
                    } else {
                        "a Turing"
                    };
                    return Err(VbiosError::with_details(
                        "OUT_OF_BOUNDS",
                        format!(
                            "{article} clock offset range must not collapse to 0..0 (it would read as disabled and become read-only)"
                        ),
                        json!({ "clock_row": right.row, "domain": right.domain }),
                    ));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn check_rail_and_vfe_preservation(
    parser: &RomBackend,
    rebuilt: &RomBackend,
    image: &BiosImage,
    output: &BiosImage,
    canonical: &BTreeMap<String, FieldBinding>,
    changes: &FieldChanges,
    reviewed: &BTreeMap<String, FieldBinding>,
) -> VbiosResult<()> {
    let mut moved: BTreeSet<(&str, &str)> = BTreeSet::new();
    if canonical
        .values()
        .any(|b| b.descriptor.value_semantics == FOLLOW_OV_SEMANTICS)
    {
        moved.insert(("NVVDD", "REL"));
        moved.insert(("NVVDD", "ALT"));
    }
    let mut flat_copy: BTreeSet<usize> = BTreeSet::new();
    for b in canonical.values() {
        if b.descriptor.value_semantics == FOLLOW_OV_VOLTAGE_SEMANTICS && !b.companion.is_empty() {
            for &start in &b.offsets {
                flat_copy.extend(start..start + 4);
            }
        }
    }
    flat_copy.extend(companion_bytes(canonical, FOLLOW_OV_VOLTAGE_SEMANTICS));
    if !flat_copy.is_empty() {
        moved.insert(("NVVDD", "REL"));
        moved.insert(("NVVDD", "ALT"));
        moved.insert(("NVVDD", "OV"));
    }

    let hook_binding = canonical
        .values()
        .find(|b| b.descriptor.value_semantics == RUNTIME_OFFSETS_SEMANTICS);
    let mut hook_words: BTreeSet<usize> = BTreeSet::new();
    if let Some(hb) = hook_binding {
        for &start in &hb.offsets {
            hook_words.insert(start);
            hook_words.insert(start + 1);
        }
    }
    let hook_entries = companion_bytes(canonical, RUNTIME_OFFSETS_SEMANTICS);

    let mut fixed_bytes: BTreeSet<usize> = BTreeSet::new();
    for b in canonical.values() {
        if matches!(
            b.descriptor.value_semantics.as_str(),
            FIXED_SEMANTICS | REL_FLOOR_SEMANTICS | FOLLOW_OV_VOLTAGE_SEMANTICS
        ) {
            for &start in &b.offsets {
                fixed_bytes.extend(start..start + 4);
            }
        }
    }

    let field_moves = |key: &str| -> bool {
        let current = reviewed
            .get(key)
            .and_then(|b| b.descriptor.current.as_ref())
            .and_then(value_to_decimal);
        match (current, changes.get(key).and_then(value_to_decimal)) {
            (Some(cur), Some(req)) => req != cur,
            _ => true,
        }
    };

    // Rail limits + extended rail equations + Turing boot equations + rail table + runtime hooks + VMIN + GPC curve.
    match (parser, rebuilt) {
        (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) => {
            if let Ok(source_rails) = p.rail_limits() {
                let target_rails = r.rail_limits().map_err(|_| {
                    VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated a recognized rail table")
                })?;
                if source_rails.len() != target_rails.len() {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "editing rail identity is unsupported",
                    ));
                }
                for (sr, tr) in source_rails.iter().zip(target_rails.iter()) {
                    if moved.contains(&(sr.rail_name_inferred.as_str(), "REL")) {
                        continue;
                    }
                    let min_allowed = fixed_bytes.contains(&(sr.equation_offset + 3));
                    let fixed_same = sr.rail_index == tr.rail_index
                        && sr.rail_name_inferred == tr.rail_name_inferred
                        && sr.rail_entry == tr.rail_entry
                        && sr.rel_index_offset == tr.rel_index_offset
                        && sr.rel_equation_index_inferred == tr.rel_equation_index_inferred
                        && sr.equation_offset == tr.equation_offset
                        && sr.equation_type == tr.equation_type
                        && sr.maximum_offset == tr.maximum_offset
                        && (min_allowed || sr.output_minimum_uv == tr.output_minimum_uv);
                    let at = sr.maximum_offset + 4;
                    let coeff_changed =
                        (at..at + 12).any(|i| image.blob()[i] != output.blob()[i] && !fixed_bytes.contains(&i));
                    if !fixed_same || coeff_changed {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "rail minima, identity and equation coefficients must be preserved",
                        ));
                    }
                }
            }

            if let Ok(source_roles) = p.rail_equations() {
                let target_roles = r.rail_equations().map_err(|_| {
                    VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated extended rail selectors")
                })?;
                if source_roles.len() != target_roles.len() {
                    return Err(VbiosError::new("PRESERVED_FIELD_CHANGED", "rail role identity changed"));
                }
                for (left, right) in source_roles.iter().zip(target_roles.iter()) {
                    let min_allowed = left.equation_offset.is_some_and(|at| fixed_bytes.contains(&(at + 3)));
                    let hook_allowed = hook_binding.is_some();
                    let fixed_same = left.logical_rail_id == right.logical_rail_id
                        && left.rail_index == right.rail_index
                        && left.rail_entry == right.rail_entry
                        && left.role == right.role
                        && left.selector_offset == right.selector_offset
                        && left.selector_width_bits == right.selector_width_bits
                        && left.selector_raw == right.selector_raw
                        && left.absent == right.absent
                        && left.boot_voltage_uv == right.boot_voltage_uv
                        && left.equation_offset == right.equation_offset
                        && left.maximum_offset == right.maximum_offset
                        && left.equation_size == right.equation_size
                        && (min_allowed || left.output_minimum_uv == right.output_minimum_uv)
                        && left.layout_recognized == right.layout_recognized
                        && (hook_allowed || left.runtime_hook == right.runtime_hook)
                        && left.equation_type == right.equation_type
                        && left.output_unit_code == right.output_unit_code
                        && left.output_flags == right.output_flags
                        && left.editable_ceiling == right.editable_ceiling
                        && left.diagnostic == right.diagnostic;
                    if !moved.contains(&(left.logical_rail_id.as_str(), left.role.as_str())) && !fixed_same {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "role selectors, boot and equation minima must be preserved",
                        ));
                    }
                    if let Some(at) = left.equation_offset {
                        let width = left.equation_size;
                        let expr_changed = (at..at + 7)
                            .chain(at + 11..at + width)
                            .any(|i| image.blob()[i] != output.blob()[i] && !fixed_bytes.contains(&i));
                        if expr_changed {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "equation expression bytes must be preserved",
                            ));
                        }
                    }
                }
            }

            if let Ok((rail, length)) = p.rail_table() {
                let mut follow = BTreeSet::new();
                for b in canonical.values() {
                    if b.descriptor.value_semantics == FOLLOW_OV_SEMANTICS {
                        let width = b.encoding.byte_size();
                        for &start in &b.offsets {
                            follow.extend(start..start + width);
                        }
                    }
                }
                follow.extend(flat_copy.iter().copied());
                follow.extend(hook_words.iter().copied());
                for i in rail..rail + length {
                    if image.blob()[i] != output.blob()[i] && !follow.contains(&i) {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "rail table bytes must be preserved",
                        ));
                    }
                }
            }

            if let Ok(source_hooks) = p.runtime_hooks() {
                let target_hooks = r.runtime_hooks().map_err(|_| {
                    VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "edit invalidated the runtime voltage-offset hooks",
                    )
                })?;
                type HookSlotKey<'a> = (&'a str, &'a str, usize, Option<usize>, Option<u8>, usize);
                type HookShape<'a> = (crate::rom::blackwell::RuntimeHooksState, Vec<HookSlotKey<'a>>);
                fn hook_shape(h: &crate::rom::blackwell::RuntimeHooksReport) -> HookShape<'_> {
                    let slots = if h.state != crate::rom::blackwell::RuntimeHooksState::Off {
                        h.slots
                            .iter()
                            .map(|s| (s.rail.as_str(), s.role.as_str(), s.word, s.hook, s.variable, s.target))
                            .collect::<Vec<_>>()
                    } else {
                        Vec::new()
                    };
                    (h.state, slots)
                }
                let mut entry_changed = false;
                for slot in &source_hooks.slots {
                    if slot.hook.is_some() {
                        if let Some(ho) = slot.hook_offset {
                            if image.blob()[ho..ho + 25] != output.blob()[ho..ho + 25] {
                                entry_changed = true;
                            }
                        }
                        if let Some(vo) = slot.variable_offset {
                            if image.blob()[vo..vo + 29] != output.blob()[vo..vo + 29] {
                                entry_changed = true;
                            }
                        }
                    }
                }
                let hook_changing = hook_binding.is_some() && field_moves("runtime_voltage_offsets");
                if !hook_changing && (hook_shape(&source_hooks) != hook_shape(&target_hooks) || entry_changed) {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "the runtime voltage-offset hooks change only through runtime_voltage_offsets",
                    ));
                }
                if target_hooks.state == crate::rom::blackwell::RuntimeHooksState::On
                    && source_hooks.unused_tail
                    && !target_hooks.unused_tail
                {
                    let moved_fields: Vec<String> = changes
                        .keys()
                        .filter(|k| field_moves(k))
                        .cloned()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    let mut fields = vec!["runtime_voltage_offsets".to_string()];
                    fields.extend(moved_fields.iter().cloned());
                    return Err(VbiosError::with_details(
                        "SEPARATE_EDIT_REQUIRED",
                        format!(
                            "change {} and runtime_voltage_offsets in separate edits: this edit frees an unused VFE entry before the runtime voltage-offset hooks, which need the unused entries as one block at the end of each table; set runtime_voltage_offsets to 0, make this edit, then set it to 1 again",
                            moved_fields.join(", ")
                        ),
                        json!({ "fields": fields }),
                    ));
                }
            }

            if let Ok(source_vmin) = p.rail_vmin() {
                let target_vmin = r.rail_vmin().map_err(|_| {
                    VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "edit invalidated the evaluated VMIN selectors",
                    )
                })?;
                let mut vmin_bytes: BTreeSet<usize> = BTreeSet::new();
                for b in canonical.values() {
                    if matches!(
                        b.descriptor.value_semantics.as_str(),
                        VMIN_SEMANTICS | VMIN_FIXED_SEMANTICS
                    ) {
                        for &start in &b.offsets {
                            vmin_bytes.extend(start..start + 4);
                        }
                    }
                }
                for (left, right) in source_vmin.iter().zip(target_vmin.iter()) {
                    let bad_bytes = if left.pinned || left.tree.is_some() {
                        left.equation_offset.is_some_and(|at| {
                            (at..at + left.equation_size)
                                .any(|i| image.blob()[i] != output.blob()[i] && !vmin_bytes.contains(&i))
                        })
                    } else {
                        false
                    };
                    if (left.selector_raw, left.equation_offset) != (right.selector_raw, right.equation_offset)
                        || bad_bytes
                    {
                        return Err(VbiosError::with_details(
                            "PRESERVED_FIELD_CHANGED",
                            "the evaluated VMIN selector and equation bytes must be preserved",
                            json!({ "rail": left.logical_rail_id }),
                        ));
                    }
                    if let Some(tree) = &left.tree {
                        if right.tree.as_ref().map(|t| t.kind) != Some(tree.kind) {
                            return Err(VbiosError::with_details(
                                "PRESERVED_FIELD_CHANGED",
                                "the evaluated VMIN tree root must keep a reviewed clamp",
                                json!({ "rail": left.logical_rail_id }),
                            ));
                        }
                    }
                }
            }

            if let Ok(source_curve) = p.gpc_curve() {
                let clone_bytes = companion_bytes(canonical, VMIN_SEMANTICS);
                let mut curve_bytes: BTreeSet<usize> = BTreeSet::new();
                for b in canonical.values() {
                    if b.descriptor.value_semantics == GPC_CURVE_SEMANTICS {
                        let width = b.encoding.byte_size();
                        for &start in &b.offsets {
                            curve_bytes.extend(start..start + width);
                        }
                    }
                }
                curve_bytes.extend(clone_bytes);
                curve_bytes.extend(flat_copy);
                curve_bytes.extend(hook_entries);
                let size = source_curve.size;
                for start in [source_curve.root_offset, source_curve.slot_offset] {
                    for i in start..start + size {
                        if image.blob()[i] != output.blob()[i] && !curve_bytes.contains(&i) {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "the GPC curve root and offset slot bytes must be preserved",
                            ));
                        }
                    }
                }
            }
        }
        (RomBackend::Table(p), RomBackend::Table(r)) => {
            if let Ok(source_rails) = p.rail_limits() {
                let target_rails = r.rail_limits().map_err(|_| {
                    VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated a recognized rail table")
                })?;
                if source_rails.len() != target_rails.len() {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "editing rail identity is unsupported",
                    ));
                }
                for (sr, tr) in source_rails.iter().zip(target_rails.iter()) {
                    if moved.contains(&(sr.rail_name_inferred.as_str(), "REL")) {
                        continue;
                    }
                    let min_allowed = fixed_bytes.contains(&(sr.equation_offset + 3));
                    let fixed_same = sr.rail_index == tr.rail_index
                        && sr.rail_name_inferred == tr.rail_name_inferred
                        && sr.rail_entry == tr.rail_entry
                        && sr.rel_equation_index_inferred == tr.rel_equation_index_inferred
                        && sr.equation_offset == tr.equation_offset
                        && sr.equation_type == tr.equation_type
                        && sr.maximum_offset == tr.maximum_offset
                        && sr.equation_kind == tr.equation_kind
                        && sr.editable_ceiling == tr.editable_ceiling
                        && sr.thermal_derating_preserved == tr.thermal_derating_preserved
                        && sr.input_variable == tr.input_variable
                        && (min_allowed || sr.output_minimum_uv == tr.output_minimum_uv);
                    let at = sr.maximum_offset + 4;
                    let coeff_changed =
                        (at..at + 12).any(|i| image.blob()[i] != output.blob()[i] && !fixed_bytes.contains(&i));
                    if !fixed_same || coeff_changed {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "rail minima, identity and equation coefficients must be preserved",
                        ));
                    }
                }
            }

            if let Ok(source_roles) = p.rail_equations() {
                let target_roles = r.rail_equations().map_err(|_| {
                    VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated extended rail selectors")
                })?;
                if source_roles.len() != target_roles.len() {
                    return Err(VbiosError::new("PRESERVED_FIELD_CHANGED", "rail role identity changed"));
                }
                for (left, right) in source_roles.iter().zip(target_roles.iter()) {
                    let min_allowed = left.equation_offset.is_some_and(|at| fixed_bytes.contains(&(at + 3)));
                    let fixed_same = left.logical_rail_id == right.logical_rail_id
                        && left.rail_index == right.rail_index
                        && left.rail_entry == right.rail_entry
                        && left.role == right.role
                        && left.selector_offset == right.selector_offset
                        && left.selector_width_bits == right.selector_width_bits
                        && left.selector_raw == right.selector_raw
                        && left.absent == right.absent
                        && left.boot_voltage_uv == right.boot_voltage_uv
                        && left.equation_offset == right.equation_offset
                        && left.maximum_offset == right.maximum_offset
                        && left.equation_size == right.equation_size
                        && (min_allowed || left.output_minimum_uv == right.output_minimum_uv)
                        && left.layout_recognized == right.layout_recognized
                        && left.equation_type == right.equation_type
                        && left.output_unit_code == right.output_unit_code
                        && left.output_flags == right.output_flags
                        && left.equation_kind == right.equation_kind
                        && left.editable_ceiling == right.editable_ceiling;
                    if !moved.contains(&(left.logical_rail_id.as_str(), left.role.as_str())) && !fixed_same {
                        return Err(VbiosError::new(
                            "PRESERVED_FIELD_CHANGED",
                            "role selectors, boot and equation minima must be preserved",
                        ));
                    }
                    if let Some(at) = left.equation_offset {
                        let width = left.equation_size;
                        let expr_changed = (at..at + 7)
                            .chain(at + 11..at + width)
                            .any(|i| image.blob()[i] != output.blob()[i] && !fixed_bytes.contains(&i));
                        if expr_changed {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "equation expression bytes must be preserved",
                            ));
                        }
                    }
                }
                if let Ok(boot_eqs) = p.rail_boot_equations() {
                    for item in boot_eqs {
                        let at = item.equation_offset;
                        let width = item.equation_size;
                        if image.blob()[at..at + width] != output.blob()[at..at + width] {
                            return Err(VbiosError::with_details(
                                "PRESERVED_FIELD_CHANGED",
                                "the boot voltage equation bytes must be preserved",
                                json!({ "rail": item.logical_rail_id }),
                            ));
                        }
                    }
                }
            }

            if let Ok((rail, length)) = p.rail_table() {
                if let Ok(tables) = p.copy_offsets(rail, length) {
                    let mut follow = BTreeSet::new();
                    for b in canonical.values() {
                        if b.descriptor.value_semantics == FOLLOW_OV_SEMANTICS {
                            let width = b.encoding.byte_size();
                            for &start in &b.offsets {
                                follow.extend(start..start + width);
                            }
                        }
                    }
                    follow.extend(flat_copy.iter().copied());
                    follow.extend(hook_words.iter().copied());
                    for start in tables {
                        for i in start..start + length {
                            if image.blob()[i] != output.blob()[i] && !follow.contains(&i) {
                                return Err(VbiosError::new(
                                    "PRESERVED_FIELD_CHANGED",
                                    "rail table bytes must be preserved",
                                ));
                            }
                        }
                    }
                }
            }

            let clone_bytes = companion_bytes(canonical, VMIN_SEMANTICS);
            if let Ok(source_vmin) = p.rail_vmin() {
                let target_vmin = r.rail_vmin().map_err(|_| {
                    VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "edit invalidated the evaluated VMIN selectors",
                    )
                })?;
                let mut vmin_bytes: BTreeSet<usize> = BTreeSet::new();
                for b in canonical.values() {
                    if matches!(
                        b.descriptor.value_semantics.as_str(),
                        VMIN_SEMANTICS | VMIN_FIXED_SEMANTICS
                    ) {
                        for &start in &b.offsets {
                            vmin_bytes.extend(start..start + 4);
                        }
                    }
                }
                for (left, right) in source_vmin.iter().zip(target_vmin.iter()) {
                    let bad_bytes = if left.pinned || left.tree.is_some() {
                        left.equation_offset.is_some_and(|at| {
                            (at..at + left.equation_size)
                                .any(|i| image.blob()[i] != output.blob()[i] && !vmin_bytes.contains(&i))
                        })
                    } else {
                        false
                    };
                    if (left.selector_raw, left.equation_offset) != (right.selector_raw, right.equation_offset)
                        || bad_bytes
                    {
                        return Err(VbiosError::with_details(
                            "PRESERVED_FIELD_CHANGED",
                            "the evaluated VMIN selector and equation bytes must be preserved",
                            json!({ "rail": left.logical_rail_id }),
                        ));
                    }
                    if let Some(tree) = &left.tree {
                        if right.tree.as_ref().map(|t| t.kind.as_str()) != Some(tree.kind.as_str()) {
                            return Err(VbiosError::with_details(
                                "PRESERVED_FIELD_CHANGED",
                                "the evaluated VMIN tree root must keep a reviewed clamp",
                                json!({ "rail": left.logical_rail_id }),
                            ));
                        }
                    }
                    if left.clone.is_none() && right.clone.is_none() {
                        continue;
                    }
                    let (Some(clone), Some(after)) = (&left.clone, &right.clone) else {
                        return Err(VbiosError::with_details(
                            "PRESERVED_FIELD_CHANGED",
                            "the constant linked to the evaluated VMIN equation and its copy must be preserved",
                            json!({ "rail": left.logical_rail_id }),
                        ));
                    };
                    let mut starts = vec![clone.referrer_offset];
                    if clone.state == "decoupled" {
                        starts.push(clone.slot_offset);
                    }
                    let mut clone_bad =
                        after.referrer != clone.referrer || (after.state == "decoupled" && after.slot != clone.slot);
                    if !clone_bad {
                        for start in starts {
                            for copy in p.copy_offsets(start, 25)? {
                                if (copy..copy + 25)
                                    .any(|i| image.blob()[i] != output.blob()[i] && !clone_bytes.contains(&i))
                                {
                                    clone_bad = true;
                                    break;
                                }
                            }
                        }
                    }
                    if clone_bad {
                        return Err(VbiosError::with_details(
                            "PRESERVED_FIELD_CHANGED",
                            "the constant linked to the evaluated VMIN equation and its copy must be preserved",
                            json!({ "rail": left.logical_rail_id }),
                        ));
                    }
                }
            }

            if let Ok(source_curve) = p.gpc_curve() {
                let mut curve_bytes: BTreeSet<usize> = BTreeSet::new();
                for b in canonical.values() {
                    if b.descriptor.value_semantics == GPC_CURVE_SEMANTICS {
                        let width = b.encoding.byte_size();
                        for &start in &b.offsets {
                            curve_bytes.extend(start..start + width);
                        }
                    }
                }
                curve_bytes.extend(clone_bytes);
                curve_bytes.extend(flat_copy);
                curve_bytes.extend(hook_entries);
                let size = source_curve.size;
                let mut starts = Vec::new();
                for at in [source_curve.root_offset, source_curve.slot_offset] {
                    starts.extend(p.copy_offsets(at, size)?);
                }
                for start in starts {
                    for i in start..start + size {
                        if image.blob()[i] != output.blob()[i] && !curve_bytes.contains(&i) {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "the GPC curve root and offset slot bytes must be preserved",
                            ));
                        }
                    }
                }
            }
        }
        _ => {}
    }

    Ok(())
}

fn check_fan_preservation(
    parser: &RomBackend,
    rebuilt: &RomBackend,
    image: &BiosImage,
    output: &BiosImage,
    canonical: &BTreeMap<String, FieldBinding>,
    reviewed: &BTreeMap<String, FieldBinding>,
    changes: &FieldChanges,
) -> VbiosResult<()> {
    let regions = match parser {
        RomBackend::Blackwell(bw) => bw.fan_regions(),
        RomBackend::Table(t) => t.fan_regions(),
    };
    if regions.is_empty() {
        return Ok(());
    }

    let collect_fan_allowed = || -> VbiosResult<BTreeSet<usize>> {
        let mut fan_allowed = BTreeSet::new();
        for key in changes.keys() {
            let Some(binding) = canonical.get(key) else {
                continue;
            };
            if !binding.descriptor.value_semantics.starts_with("stored-fan-") {
                continue;
            }
            let size = binding.encoding.byte_size();
            for &start in &binding.offsets {
                fan_allowed.extend(start..start + size);
            }
            if !binding.companion.is_empty() {
                let (_, decoded) = encode_number(&changes[key], binding, false)?;
                let same_as_current = binding
                    .descriptor
                    .current
                    .as_ref()
                    .and_then(value_to_decimal)
                    .is_some_and(|cur| decoded.as_exact_i64().map(Decimal::from).is_some_and(|d| d == cur));
                if !same_as_current {
                    for (start, data) in binding.companion_for(decoded.as_exact_i64()) {
                        if &output.blob()[*start..*start + data.len()] != data.as_slice() {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                format!("fan-stop block bytes must be the ones {key} writes"),
                            ));
                        }
                        fan_allowed.extend(*start..*start + data.len());
                    }
                }
            }
        }
        Ok(fan_allowed)
    };

    type ZeroRpmCheck = (Vec<ZeroRpmEntryRef>, BTreeSet<usize>);
    let (fan_allowed, zero_rpm_check): (BTreeSet<usize>, Option<ZeroRpmCheck>) = match (parser, rebuilt) {
        (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) => match p.fan_coolers() {
            Ok(Some(source_fans)) => {
                let target_fans = r
                    .fan_coolers()
                    .map_err(|_| VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated recognized fan tables"))?
                    .ok_or_else(|| {
                        VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated recognized fan tables")
                    })?;
                if target_fans.offset != source_fans.offset
                    || target_fans.policy_offset != source_fans.policy_offset
                    || target_fans.mapping_offset != source_fans.mapping_offset
                    || target_fans.control_offset != source_fans.control_offset
                    || target_fans.speed_offset != source_fans.speed_offset
                {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "edit invalidated recognized fan tables",
                    ));
                }
                let ran: BTreeSet<usize> = source_fans
                    .rows
                    .iter()
                    .filter(|row| row.active)
                    .map(|row| row.index)
                    .chain(source_fans.extra_curves.iter().map(|c| c.index))
                    .collect();
                let entries: Vec<ZeroRpmEntryRef> = target_fans
                    .rows
                    .iter()
                    .filter(|row| row.active)
                    .map(|row| ZeroRpmEntryRef {
                        index: row.index,
                        policy_offset: row.policy_offset,
                    })
                    .chain(target_fans.extra_curves.iter().map(|c| ZeroRpmEntryRef {
                        index: c.index,
                        policy_offset: c.policy_offset,
                    }))
                    .collect();
                (collect_fan_allowed()?, Some((entries, ran)))
            }
            _ => (BTreeSet::new(), None),
        },
        (RomBackend::Table(p), RomBackend::Table(r)) => match p.fan_coolers() {
            Ok(Some(source_fans)) => {
                let target_fans = r
                    .fan_coolers()
                    .map_err(|_| VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated recognized fan tables"))?
                    .ok_or_else(|| {
                        VbiosError::new("PRESERVED_FIELD_CHANGED", "edit invalidated recognized fan tables")
                    })?;
                if target_fans.offset != source_fans.offset
                    || target_fans.policy_offset != source_fans.policy_offset
                    || target_fans.mapping_offset != source_fans.mapping_offset
                    || target_fans.control_offset != source_fans.control_offset
                    || target_fans.speed_offset != source_fans.speed_offset
                {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        "edit invalidated recognized fan tables",
                    ));
                }
                let check = if matches!(p.family(), Family::Ada | Family::Ampere) {
                    let ran: BTreeSet<usize> = source_fans
                        .rows
                        .iter()
                        .filter(|row| row.active)
                        .map(|row| row.index)
                        .chain(source_fans.extra_curves.iter().map(|c| c.index))
                        .collect();
                    let entries: Vec<ZeroRpmEntryRef> = target_fans
                        .rows
                        .iter()
                        .filter(|row| row.active)
                        .map(|row| ZeroRpmEntryRef {
                            index: row.index,
                            policy_offset: row.policy_offset,
                        })
                        .chain(target_fans.extra_curves.iter().map(|c| ZeroRpmEntryRef {
                            index: c.index,
                            policy_offset: c.policy_offset,
                        }))
                        .collect();
                    Some((entries, ran))
                } else {
                    None
                };
                (collect_fan_allowed()?, check)
            }
            _ => (BTreeSet::new(), None),
        },
        _ => (BTreeSet::new(), None),
    };

    for (start, size) in regions {
        for at in start..start + size {
            if image.blob()[at] != output.blob()[at] && !fan_allowed.contains(&at) {
                return Err(VbiosError::new(
                    "PRESERVED_FIELD_CHANGED",
                    "fan table bytes must be preserved",
                ));
            }
        }
    }

    if let Some((entries, ran)) = zero_rpm_check {
        zero_rpm_start(image, output, &entries, reviewed, changes, &ran)?;
    }

    Ok(())
}

fn check_thermal_and_factory_preservation(
    parser: &RomBackend,
    image: &BiosImage,
    output: &BiosImage,
    canonical: &BTreeMap<String, FieldBinding>,
) -> VbiosResult<()> {
    let specs: [(&[&str], usize, u32, &str); 2] = [
        (&[MAX_TEMP_SEMANTICS], 0x50, 0x1B, "thermal policy table"),
        (&FACTORY_SEMANTICS, 0x98, 0x26, "factory clock record"),
    ];
    for (semantics, pointer, owner, noun) in specs {
        let mut declared: BTreeSet<usize> = BTreeSet::new();
        for b in canonical.values() {
            if semantics.contains(&b.descriptor.value_semantics.as_str()) {
                let width = b.encoding.byte_size();
                for &start in &b.offsets {
                    declared.extend(start..start + width);
                }
            }
        }
        let regions = match parser {
            RomBackend::Blackwell(bw) => {
                let Ok(at) = bw.pointer('P', pointer) else {
                    continue;
                };
                let Ok(obj) = bw.object_for(at, 1) else {
                    continue;
                };
                if obj.id != owner {
                    continue;
                }
                vec![(obj.data, obj.size)]
            }
            RomBackend::Table(table) => table_copies(table, pointer),
        };
        for (start, size) in regions {
            for at in start..start + size {
                if image.blob()[at] != output.blob()[at] && !declared.contains(&at) {
                    return Err(VbiosError::new(
                        "PRESERVED_FIELD_CHANGED",
                        format!("{noun} bytes must be preserved"),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn check_advanced_preservation(
    parser: &RomBackend,
    rebuilt: &RomBackend,
    image: &BiosImage,
    output: &BiosImage,
    canonical: &BTreeMap<String, FieldBinding>,
    changes: &FieldChanges,
) -> VbiosResult<()> {
    let mut declared: BTreeSet<usize> = BTreeSet::new();
    for b in canonical.values() {
        if ADVANCED_SEMANTICS.contains(&b.descriptor.value_semantics.as_str()) {
            let width = b.encoding.byte_size();
            for &start in &b.offsets {
                declared.extend(start..start + width);
            }
        }
    }

    match (parser, rebuilt) {
        (RomBackend::Blackwell(p), RomBackend::Blackwell(r)) => {
            let mut adv_objects: Vec<(usize, u32)> =
                vec![(0xA8, PERF_CF_TABLE_SPEC.owner), (0xAC, PERF_CF_POLICIES_SPEC.owner)];
            for spec in &LPWR_TABLES {
                adv_objects.push((spec.pointer, spec.owner));
            }
            for (pointer, owner) in adv_objects {
                let Ok(at) = p.pointer('P', pointer) else {
                    continue;
                };
                for obj in &p.objects {
                    if obj.id == owner && obj.data <= at && at < obj.data + obj.size {
                        for i in obj.data..obj.data + obj.size {
                            if image.blob()[i] != output.blob()[i] && !declared.contains(&i) {
                                return Err(VbiosError::new(
                                    "PRESERVED_FIELD_CHANGED",
                                    format!("object {owner:#x} bytes (PERF_CF or LPWR table) must be preserved"),
                                ));
                            }
                        }
                    }
                }
            }
            if let (Ok(Some(src_cf)), Ok(Some(dst_cf))) = (p.perf_cf(), r.perf_cf()) {
                for &(index, part, _, _, _, _, _) in PERF_CF_CONTROLLERS {
                    let left = src_cf.controllers.entries[index];
                    let right = dst_cf.controllers.entries[index];
                    if fxp_percent(left.target_raw) < fxp_percent(left.jump_raw)
                        && !(fxp_percent(right.target_raw) < fxp_percent(right.jump_raw))
                    {
                        let keys: Vec<String> =
                            [format!("perf_cf_{part}_target_pct"), format!("perf_cf_{part}_jump_pct")]
                                .into_iter()
                                .filter(|k| changes.contains_key(k))
                                .collect();
                        let first = keys.first().cloned();
                        let mut sorted_keys = keys;
                        sorted_keys.sort();
                        return Err(VbiosError::with_details(
                            "OUT_OF_BOUNDS",
                            format!("the {part} utilization target must stay below its jump threshold"),
                            json!({
                                "field": first,
                                "bounds": Value::Null,
                                "joint_fields": sorted_keys,
                            }),
                        ));
                    }
                }
            }
        }
        (RomBackend::Table(p), RomBackend::Table(r)) => {
            for &(_, pointer) in &ADVANCED_TABLES {
                for (start, size) in table_copies(p, pointer) {
                    for i in start..start + size {
                        if image.blob()[i] != output.blob()[i] && !declared.contains(&i) {
                            return Err(VbiosError::new(
                                "PRESERVED_FIELD_CHANGED",
                                "PERF_CF or LPWR table bytes must be preserved",
                            ));
                        }
                    }
                }
            }
            if let (Ok(Some(src_cf)), Ok(Some(dst_cf))) = (p.perf_cf(), r.perf_cf()) {
                for &(index, part, _, _, _, _, _) in PERF_CF_CONTROLLERS {
                    let left = &src_cf.controllers.entries[index];
                    let right = &dst_cf.controllers.entries[index];
                    if fxp_percent(left.target_raw) < fxp_percent(left.jump_raw)
                        && !(fxp_percent(right.target_raw) < fxp_percent(right.jump_raw))
                    {
                        let keys: Vec<String> =
                            [format!("perf_cf_{part}_target_pct"), format!("perf_cf_{part}_jump_pct")]
                                .into_iter()
                                .filter(|k| changes.contains_key(k))
                                .collect();
                        let first = keys.first().cloned();
                        let mut sorted_keys = keys;
                        sorted_keys.sort();
                        return Err(VbiosError::with_details(
                            "OUT_OF_BOUNDS",
                            format!("the {part} utilization target must stay below its jump threshold"),
                            json!({
                                "field": first,
                                "bounds": Value::Null,
                                "joint_fields": sorted_keys,
                            }),
                        ));
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Atomic no-overwrite save() + rollback + optional loader sidecars
// ---------------------------------------------------------------------------

fn append_json_suffix(path: &Path) -> PathBuf {
    let mut os: OsString = path.as_os_str().to_os_string();
    os.push(".json");
    PathBuf::from(os)
}

/// Resolves a path like Python's `Path.resolve()`, canonicalizing the deepest existing ancestor
/// and joining non-existent trailing components cleanly.
fn resolve_path_like_python(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut normalized = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    let mut cursor = normalized.as_path();
    let mut tail: Vec<OsString> = Vec::new();
    while !cursor.exists() {
        let Some(name) = cursor.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        match cursor.parent() {
            Some(p) if p != cursor => cursor = p,
            _ => break,
        }
    }
    let mut resolved = fs::canonicalize(cursor).unwrap_or_else(|_| cursor.to_path_buf());
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn create_in(parent: &Path) -> std::io::Result<Self> {
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for attempt in 0..1024u64 {
            let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let name = format!(".vbios-save-{pid}-{nanos}-{seq}-{attempt}");
            let candidate = parent.join(name);
            match fs::create_dir(&candidate) {
                Ok(()) => return Ok(Self { path: candidate }),
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(std::io::Error::new(
            ErrorKind::AlreadyExists,
            "could not allocate temporary save directory",
        ))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId {
    dev: u64,
    ino: u64,
}

#[cfg(unix)]
fn file_id(meta: &fs::Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    FileId {
        dev: meta.dev(),
        ino: meta.ino(),
    }
}

struct CreatedFile {
    path: PathBuf,
    data: Vec<u8>,
    #[cfg(unix)]
    source: PathBuf,
    handle: Option<File>,
    #[cfg(unix)]
    closed_id: Option<FileId>,
}

impl CreatedFile {
    fn new(path: PathBuf, data: Vec<u8>, #[cfg(unix)] source: PathBuf) -> Self {
        Self {
            path,
            data,
            #[cfg(unix)]
            source,
            handle: None,
            #[cfg(unix)]
            closed_id: None,
        }
    }

    fn ours(&self, check_content: bool) -> std::io::Result<bool> {
        #[cfg(unix)]
        let same = {
            let target_id = file_id(&fs::symlink_metadata(&self.path)?);
            let expected_id = if let Some(ref handle) = self.handle {
                file_id(&handle.metadata()?)
            } else if let Some(id) = self.closed_id {
                id
            } else {
                file_id(&fs::metadata(&self.source)?)
            };
            target_id == expected_id
        };
        #[cfg(not(unix))]
        let same = {
            if self.handle.is_some() {
                true
            } else {
                // Verify target exists and is not a symlink; content equality below confirms bytes.
                fs::symlink_metadata(&self.path).map(|m| !m.file_type().is_symlink())?
            }
        };
        if !same {
            return Ok(false);
        }
        if !check_content {
            return Ok(true);
        }
        Ok(fs::read(&self.path)? == self.data)
    }

    fn close(&mut self) -> std::io::Result<()> {
        if let Some(handle) = self.handle.take() {
            #[cfg(unix)]
            {
                self.closed_id = Some(file_id(&handle.metadata()?));
            }
            drop(handle);
        }
        Ok(())
    }

    fn close_quietly(&mut self) {
        let _ = self.close();
    }

    /// Removes the file if and only if it is still ours. Returns `false` only when ours (or unknown) and removal failed.
    fn remove(&mut self, check_content: bool) -> bool {
        let ours = match self.ours(check_content) {
            Ok(val) => Some(val),
            Err(err) if err.kind() == ErrorKind::NotFound => Some(false),
            Err(_) => None,
        };
        #[cfg(unix)]
        if ours == Some(true) && self.handle.is_some() {
            let removed = unlink_with_retry(&self.path);
            self.close_quietly();
            return removed;
        }
        self.close_quietly();
        match ours {
            None => false,
            Some(true) => unlink_with_retry(&self.path),
            Some(false) => true,
        }
    }
}

fn unlink_with_retry(path: &Path) -> bool {
    let attempts = if cfg!(windows) { 5 } else { 1 };
    for attempt in 0..attempts {
        match fs::remove_file(path) {
            Ok(()) => return true,
            Err(err) if err.kind() == ErrorKind::NotFound => return true,
            Err(err) if err.kind() == ErrorKind::PermissionDenied && cfg!(windows) && attempt + 1 < attempts => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => break,
        }
    }
    false
}

enum PublishError {
    Exists { path: PathBuf, incomplete: Option<String> },
    Io { message: String },
}

fn publish_file(source: &Path, target: &Path, data: &[u8]) -> Result<CreatedFile, PublishError> {
    let mut created = CreatedFile::new(
        target.to_path_buf(),
        data.to_vec(),
        #[cfg(unix)]
        source.to_path_buf(),
    );
    match fs::hard_link(source, target) {
        Ok(()) => return Ok(created),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            return Err(PublishError::Exists {
                path: target.to_path_buf(),
                incomplete: None,
            });
        }
        Err(_) => {}
    }

    let mut file = match OpenOptions::new().write(true).create_new(true).open(target) {
        Ok(f) => f,
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            return Err(PublishError::Exists {
                path: target.to_path_buf(),
                incomplete: None,
            });
        }
        Err(err) => {
            return Err(PublishError::Io {
                message: err.to_string(),
            });
        }
    };

    let write_res = (|| -> std::io::Result<()> {
        file.write_all(data)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    created.handle = Some(file);

    if let Err(err) = write_res {
        let removed = created.remove(false);
        let msg = if removed {
            err.to_string()
        } else {
            format!("{err}; could not remove the incomplete {}", target.display())
        };
        return Err(PublishError::Io { message: msg });
    }
    Ok(created)
}

/// Publishes complete ROM bytes and an optional `.json` manifest without overwriting anything.
///
/// Refuses existing destinations, symlinks, and source-file paths; re-verifies original source
/// SHA-256 before writing; uses exclusive hard links with exclusive-copy fallback and strict
/// ownership-checked rollback.
pub fn save<'a>(
    target: impl Into<SaveTarget<'a>>,
    path: impl AsRef<Path>,
    manifest_override: Option<&Value>,
) -> VbiosResult<SavePublication> {
    let (image, manifest) = match target.into() {
        SaveTarget::Edit(res) => (&res.image, manifest_override.or(Some(&res.manifest))),
        SaveTarget::Image(img) => (img, manifest_override),
    };
    let output = path.as_ref();
    if output.as_os_str().is_empty() {
        return Err(VbiosError::new("INVALID_PATH", "output must be a filesystem path"));
    }
    let report = manifest.map(|_| append_json_suffix(output));
    let mut paths: Vec<&Path> = vec![output];
    if let Some(ref rep) = report {
        paths.push(rep.as_path());
    }

    if let Some(src_path) = image.source_path() {
        let src_resolved = resolve_path_like_python(Path::new(src_path));
        for p in &paths {
            if resolve_path_like_python(p) == src_resolved {
                return Err(VbiosError::new(
                    "SOURCE_OVERWRITE",
                    "output must not overwrite the source ROM",
                ));
            }
        }
    }

    for p in &paths {
        if fs::symlink_metadata(p).is_ok() {
            return Err(VbiosError::new(
                "OUTPUT_EXISTS",
                format!("refusing to overwrite {}", p.display()),
            ));
        }
    }

    if let Some(src_path) = image.source_path() {
        let bytes =
            fs::read(src_path).map_err(|err| VbiosError::io(format!("cannot verify original source: {err}")))?;
        if sha256_hex(&bytes) != image.source_sha256() {
            return Err(VbiosError::new("SOURCE_CHANGED", "original source changed since load"));
        }
    }

    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| VbiosError::io(format!("cannot save ROM: {err}")))?;
    let tmp = TempDirGuard::create_in(parent).map_err(|err| VbiosError::io(format!("cannot save ROM: {err}")))?;

    let rom_tmp = tmp.path().join("image");
    {
        let mut stream = File::create(&rom_tmp).map_err(|err| VbiosError::io(format!("cannot save ROM: {err}")))?;
        stream
            .write_all(image.blob())
            .and_then(|()| stream.flush())
            .and_then(|()| stream.sync_all())
            .map_err(|err| VbiosError::io(format!("cannot save ROM: {err}")))?;
    }

    let manifest_tmp_and_bytes: Option<(PathBuf, Vec<u8>)> = match (report.as_ref(), manifest) {
        (Some(_), Some(m)) => {
            let mut enriched = match m.clone() {
                Value::Object(map) => map,
                _ => {
                    return Err(VbiosError::io("cannot save ROM: manifest must be a JSON object"));
                }
            };
            enriched.insert("output".to_string(), json!(output.to_string_lossy()));
            let mut text = serde_json::to_string_pretty(&Value::Object(enriched))
                .map_err(|err| VbiosError::io(format!("cannot save ROM: {err}")))?;
            text.push('\n');
            let bytes = text.into_bytes();
            let text_tmp = tmp.path().join("manifest");
            {
                let mut stream =
                    File::create(&text_tmp).map_err(|err| VbiosError::io(format!("cannot save ROM: {err}")))?;
                stream
                    .write_all(&bytes)
                    .and_then(|()| stream.flush())
                    .and_then(|()| stream.sync_all())
                    .map_err(|err| VbiosError::io(format!("cannot save ROM: {err}")))?;
            }
            Some((text_tmp, bytes))
        }
        _ => None,
    };

    let mut created: Vec<CreatedFile> = Vec::new();
    let publish_outcome: Result<(), PublishError> = (|| {
        created.push(publish_file(&rom_tmp, output, image.blob())?);
        if let (Some(rep_path), Some((text_tmp, bytes))) = (report.as_ref(), manifest_tmp_and_bytes.as_ref()) {
            created.push(publish_file(text_tmp, rep_path, bytes)?);
        }
        for item in &mut created {
            item.close().map_err(|err| PublishError::Io {
                message: err.to_string(),
            })?;
        }
        Ok(())
    })();

    if let Err(err) = publish_outcome {
        let mut left: Vec<String> = Vec::new();
        for item in created.iter_mut().rev() {
            if !item.remove(true) {
                left.push(item.path.to_string_lossy().into_owned());
            }
        }
        let left_str = if left.is_empty() { None } else { Some(left.join(", ")) };
        return match err {
            PublishError::Exists { path, incomplete } => {
                let kept = incomplete.or(left_str);
                let extra = kept
                    .map(|k| format!("; could not remove the incomplete {k}"))
                    .unwrap_or_default();
                Err(VbiosError::new(
                    "OUTPUT_EXISTS",
                    format!("refusing to overwrite {}{extra}", path.display()),
                ))
            }
            PublishError::Io { message } => {
                let extra = left_str
                    .map(|k| format!("; could not remove the incomplete {k}"))
                    .unwrap_or_default();
                Err(VbiosError::io(format!("cannot save ROM: {message}{extra}")))
            }
        };
    }

    Ok(SavePublication {
        schema_version: 1,
        output: output.to_string_lossy().into_owned(),
        sha256: image.sha256().to_string(),
        manifest: report.map(|p| p.to_string_lossy().into_owned()),
    })
}

/// Returns `(file_suffix, representation)` pairs for optional loader sidecar payloads
/// (`-loader.bin`, `-loader-e0end.bin`) based on the ROM's PCI device ID.
pub fn loader_outputs(report: &Value) -> Vec<(&'static str, Option<&'static str>)> {
    let Some(pci_str) = report.get("pci_device").and_then(Value::as_str) else {
        return Vec::new();
    };
    let Some((_, dev_hex)) = pci_str.split_once(':') else {
        return Vec::new();
    };
    let Ok(device) = u16::from_str_radix(dev_hex, 16) else {
        return Vec::new();
    };
    if GA100_DEVICE_IDS.binary_search(&device).is_ok() {
        return Vec::new();
    }
    let arch = architecture(device, &[] as &[&str], false);
    match arch.family {
        Family::Turing => vec![
            ("-loader.bin", None),
            ("-loader-e0end.bin", Some(REPRESENTATION_TURING_E0_END_V1)),
        ],
        Family::Ampere => vec![("-loader.bin", Some(REPRESENTATION_AMPERE_RELOCATED_V1))],
        Family::Ada => vec![("-loader.bin", Some(REPRESENTATION_ADA_RELOCATED_V2))],
        _ => Vec::new(),
    }
}

/// Computes the sidecar loader path (`<stem><suffix>`) next to `path`.
pub fn loader_path(path: &Path, suffix: &str) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_os_string()).unwrap_or_default();
    let mut name = stem;
    name.push(suffix);
    path.with_file_name(name)
}

/// Exports and saves one optional loader sidecar next to an already-saved copy.
pub fn save_loader_payload(
    image: &BiosImage,
    saved_path: &Path,
    suffix: &str,
    representation: Option<&str>,
) -> LoaderSidecarResult {
    let attempt = (|| -> VbiosResult<LoaderSidecarResult> {
        let payload = normalize(image, representation)?;
        let scanned = scan_images(payload.blob());
        let legacy_start = scanned
            .pci
            .iter()
            .filter(|p| p.vendor == 0x10DE && p.image_type == 0)
            .map(|p| p.start)
            .min()
            .unwrap_or(0);
        let sent = payload.len().saturating_sub(legacy_start);
        if sent > LOADER_GSP_LIMIT {
            return Err(VbiosError::new(
                "RELOCATION_DOES_NOT_FIT",
                format!(
                    "this payload sends {sent} bytes from its legacy image; the GSP firmware accepts at most {LOADER_GSP_LIMIT} and the loaders refuse it"
                ),
            ));
        }
        let manifest = normalize_manifest(image, &payload, representation, &saved_path.to_string_lossy());
        let pub_info = save(&payload, loader_path(saved_path, suffix), Some(&manifest))?;
        Ok(LoaderSidecarResult::Saved {
            schema_version: pub_info.schema_version,
            output: pub_info.output,
            sha256: pub_info.sha256,
            manifest: pub_info.manifest,
            representation: representation.map(ToString::to_string),
        })
    })();
    match attempt {
        Ok(saved) => saved,
        Err(exc) => LoaderSidecarResult::Failed { error: exc.message },
    }
}

/// Saves an [`EditResult`] together with any applicable `-loader.bin` / `-loader-e0end.bin` sidecars
/// (matching `gui/controller.py::save_document`).
pub fn save_with_loaders(
    result: &EditResult,
    report: &Value,
    path: impl AsRef<Path>,
) -> VbiosResult<SaveWithLoadersPublication> {
    let path = path.as_ref();
    let outputs = loader_outputs(report);
    for &(suffix, _) in &outputs {
        let target = loader_path(path, suffix);
        let json_target = append_json_suffix(&target);
        for existing in [&target, &json_target] {
            if fs::symlink_metadata(existing).is_ok() {
                return Err(VbiosError::new(
                    "LOADER_OUTPUT_EXISTS",
                    format!("refusing to overwrite {}", existing.display()),
                ));
            }
        }
    }
    let saved = save(result, path, None)?;
    let loaders: Vec<LoaderSidecarResult> = outputs
        .into_iter()
        .map(|(suffix, rep)| save_loader_payload(&result.image, path, suffix, rep))
        .collect();
    let loader = loaders.first().cloned();
    Ok(SaveWithLoadersPublication {
        schema_version: saved.schema_version,
        output: saved.output,
        sha256: saved.sha256,
        manifest: saved.manifest,
        loader,
        loaders,
    })
}
