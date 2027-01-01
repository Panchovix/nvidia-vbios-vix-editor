//! Runtime VFE layout document (`nvidia-runtime-vfe-layout/v1`) for GB20x images with
//! runtime voltage-offset hooks.

use crate::errors::{VbiosError, VbiosResult};
use crate::families::Family;
use crate::rom::blackwell::{BlackwellRom, RuntimeHooksReport, RuntimeHooksState};
use crate::rom::image::{backend, from_bytes, hex_encode, metadata, sha256_hex, BiosImage, RomBackend};
use crate::rom::structure::{vfe_hook_equation, VFE_HOOK_LIMIT_UV, VFE_HOOK_VARIABLE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Layout schema version identifier.
pub const SCHEMA: &str = "nvidia-runtime-vfe-layout/v1";
/// Allowed logical rail identifiers.
pub const RAILS: [&str; 2] = ["NVVDD", "MSVDD"];
/// Allowed selector role names.
pub const FIELDS: [&str; 4] = ["REL", "ALT", "OV", "VMIN"];
/// Number of entries in the GB20x VFE variable table (bit 255 of the bitmap stays clear).
pub const VARIABLES: usize = 255;
/// Byte sizes of the `(variable, equation)` bitmaps.
pub const MASK_BYTES: (usize, usize) = (32, 1024);
/// Maximum equation index permitted in a v1 layout document.
pub const MAX_EQUATION: usize = 0x1FFF;

/// One installed hook slot recorded in a v1 layout document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfeLayoutSlot {
    pub rail: String,
    pub field: String,
    pub wrapper: usize,
    pub next: usize,
    pub variable: u8,
    pub min_uv: i32,
    pub max_uv: i32,
}

/// Complete `nvidia-runtime-vfe-layout/v1` document (struct fields preserve exact schema key order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfeLayoutDocument {
    pub schema_version: String,
    pub image_sha256: String,
    pub reference_variable: usize,
    pub variable_bitmap_hex: String,
    pub equation_bitmap_hex: String,
    pub slots: Vec<VfeLayoutSlot>,
}

impl VfeLayoutDocument {
    /// Converts this document to a [`serde_json::Value`] preserving schema key order.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("VfeLayoutDocument serialization cannot fail")
    }
}

fn refuse(message: impl Into<String>) -> VbiosError {
    VbiosError::new("VFE_LAYOUT_REFUSED", message)
}

fn used_count(blob: &[u8], base: usize, stride: usize, count: usize, what: &str) -> VbiosResult<usize> {
    let end = base
        .checked_add(
            stride
                .checked_mul(count)
                .ok_or_else(|| refuse(format!("the VFE {what} table exceeds the image")))?,
        )
        .ok_or_else(|| refuse(format!("the VFE {what} table exceeds the image")))?;
    if end > blob.len() {
        return Err(refuse(format!("the VFE {what} table exceeds the image")));
    }
    let used: Vec<bool> = (0..count).map(|i| blob[base + stride * i] != 0).collect();
    let n = used.iter().position(|&u| !u).unwrap_or(count);
    if used[n..].iter().any(|&u| u) {
        return Err(refuse(format!(
            "the unused VFE {what} do not form one block at the end of their table"
        )));
    }
    Ok(n)
}

fn bitmap_hex(count: usize, size: usize) -> String {
    let mut mask = vec![0u8; size];
    for i in 0..count {
        mask[i >> 3] |= 1u8 << (i & 7);
    }
    hex_encode(&mask)
}

/// Validates `hooks` independently against the raw VFE tables of `blob` and constructs the v1 document.
pub fn document_from_hooks(
    blob: &[u8],
    parser: &BlackwellRom,
    hooks: &RuntimeHooksReport,
) -> VbiosResult<VfeLayoutDocument> {
    if hooks.state != RuntimeHooksState::On {
        let detail = hooks
            .diagnostic
            .as_deref()
            .map(|d| format!(": {d}"))
            .unwrap_or_default();
        return Err(VbiosError::with_details(
            "NO_RUNTIME_HOOKS",
            format!(
                "the image has no complete set of runtime voltage-offset hooks (runtime_voltage_offsets is {}{})",
                hooks.state.as_str(),
                detail
            ),
            json!({ "state": hooks.state.as_str() }),
        ));
    }

    let vfe = parser.pointer('P', 0x20)?;
    let variables = vfe + blob[vfe + 1] as usize;
    let equations = variables + 29 * VARIABLES;
    let count = (blob[vfe + 5] as usize) | ((blob[vfe + 10] as usize) << 8);
    if count > 8 * MASK_BYTES.1 {
        return Err(refuse(format!(
            "the VFE table has {count} equations, more than the equation bitmap holds"
        )));
    }

    let used_v = used_count(blob, variables, 29, VARIABLES, "variables")?;
    let used_e = used_count(blob, equations, 25, count, "equations")?;

    let mut slots = Vec::with_capacity(hooks.slots.len());
    for s in &hooks.slots {
        let where_label = format!("the {} {} hook", s.rail, s.role);
        let (Some(wrapper), Some(var), Some(hook_offset), Some(variable_offset)) =
            (s.hook, s.variable, s.hook_offset, s.variable_offset)
        else {
            return Err(refuse(format!("{where_label} is not in the VFE tables")));
        };
        let target = s.target;
        let expected_hook_offset = 25usize.checked_mul(wrapper).and_then(|d| equations.checked_add(d));
        let expected_var_offset = variables.checked_add(29 * (var as usize));
        if expected_hook_offset != Some(hook_offset) || expected_var_offset != Some(variable_offset) {
            return Err(refuse(format!("{where_label} is not in the VFE tables")));
        }
        if !(wrapper.max(target) <= MAX_EQUATION && wrapper < used_e && target < used_e) {
            return Err(refuse(format!(
                "{where_label} or the equation it links is not an equation in use"
            )));
        }
        if (var as usize) >= used_v.min(0xFF) {
            return Err(refuse(format!(
                "the variable of {where_label} is not a variable in use"
            )));
        }
        let entry = &blob[equations + 25 * wrapper..equations + 25 * wrapper + 25];
        let var_bytes = &blob[variable_offset..variable_offset + 29];
        if entry != vfe_hook_equation(var, target as u16) || var_bytes != VFE_HOOK_VARIABLE {
            return Err(refuse(format!("{where_label} does not hold the exact hook bytes")));
        }
        let low = f32::from_le_bytes(entry[3..7].try_into().unwrap());
        let high = f32::from_le_bytes(entry[7..11].try_into().unwrap());
        slots.push(VfeLayoutSlot {
            rail: s.rail.clone(),
            field: s.role.clone(),
            wrapper,
            next: target,
            variable: var,
            min_uv: low as i32,
            max_uv: high as i32,
        });
    }

    let wrappers: Vec<usize> = slots.iter().map(|s| s.wrapper).collect();
    let nexts: Vec<usize> = slots.iter().map(|s| s.next).collect();
    let used: Vec<usize> = slots.iter().map(|s| s.variable as usize).collect();
    let roles: Vec<(&str, &str)> = slots.iter().map(|s| (s.rail.as_str(), s.field.as_str())).collect();
    let unique_roles: BTreeSet<(&str, &str)> = roles.iter().copied().collect();
    if !(1..=8).contains(&slots.len())
        || roles.iter().any(|&(r, f)| !RAILS.contains(&r) || !FIELDS.contains(&f))
        || unique_roles.len() != roles.len()
    {
        return Err(refuse(
            "the hooks are not one slot per present REL, ALT, OV and VMIN selector of NVVDD and MSVDD",
        ));
    }

    let unique_wrappers: BTreeSet<usize> = wrappers.iter().copied().collect();
    let unique_used: BTreeSet<usize> = used.iter().copied().collect();
    if unique_wrappers.len() != wrappers.len() || unique_used.len() != used.len() {
        return Err(refuse("two slots share a hook equation or a hook variable"));
    }
    let unique_nexts: BTreeSet<usize> = nexts.iter().copied().collect();
    if !unique_wrappers.is_disjoint(&unique_nexts) {
        return Err(refuse("a hook equation is a slot's linked equation"));
    }
    if slots
        .iter()
        .any(|s| (s.min_uv, s.max_uv) != (-VFE_HOOK_LIMIT_UV, VFE_HOOK_LIMIT_UV))
    {
        return Err(refuse("a hook clamp is not -1250000..1250000 uV"));
    }

    let Some(reference) = hooks.reference else {
        return Err(refuse("no untouched stock template variable is left as the reference"));
    };
    if unique_used.contains(&reference)
        || reference >= used_v.min(0xFF)
        || blob[variables + 29 * reference..variables + 29 * reference + 29] != VFE_HOOK_VARIABLE
    {
        return Err(refuse("no untouched stock template variable is left as the reference"));
    }

    Ok(VfeLayoutDocument {
        schema_version: SCHEMA.to_string(),
        image_sha256: sha256_hex(blob),
        reference_variable: reference,
        variable_bitmap_hex: bitmap_hex(used_v, MASK_BYTES.0),
        equation_bitmap_hex: bitmap_hex(used_e, MASK_BYTES.1),
        slots,
    })
}

/// Builds the v1 layout document from an already-parsed [`RomBackend`].
pub fn layout_document_from_parser(image: &BiosImage, parser: &RomBackend) -> VbiosResult<VfeLayoutDocument> {
    let RomBackend::Blackwell(blackwell) = parser else {
        return Err(VbiosError::new(
            "UNSUPPORTED_ARCHITECTURE",
            "a VFE layout exists only for GB20x (RTX 50) images",
        ));
    };
    let hooks = blackwell.runtime_hooks()?;
    document_from_hooks(image.blob(), blackwell, &hooks)
}

/// Builds the v1 layout document of `image`.
///
/// Refuses non-GB20x images (`UNSUPPORTED_ARCHITECTURE`), images without a complete hook set
/// (`NO_RUNTIME_HOOKS`), or images violating any document rule (`VFE_LAYOUT_REFUSED`).
pub fn layout_document(image: &BiosImage) -> VbiosResult<VfeLayoutDocument> {
    let parser = backend(image, true)?;
    layout_document_from_parser(image, &parser)
}

/// Convenience variant of [`layout_document`] returning a [`serde_json::Value`].
pub fn layout_document_value(image: &BiosImage) -> VbiosResult<Value> {
    Ok(layout_document(image)?.to_value())
}

/// Formats any serializable layout document (e.g. `&VfeLayoutDocument` or `&serde_json::Value`)
/// as 2-space indented ASCII JSON terminated by a single LF byte, matching Python
/// `(json.dumps(document, indent=2, allow_nan=False) + '\n').encode('ascii')` byte-for-byte.
pub fn layout_bytes<T: Serialize + ?Sized>(document: &T) -> Vec<u8> {
    let text = serde_json::to_string_pretty(document).expect("layout document serialization cannot fail");
    let mut out = String::with_capacity(text.len() + 1);
    for ch in text.chars() {
        if ch.is_ascii() {
            out.push(ch);
        } else {
            let mut buf = [0u16; 2];
            for unit in ch.encode_utf16(&mut buf) {
                use std::fmt::Write;
                let _ = write!(&mut out, "\\u{unit:04x}");
            }
        }
    }
    out.push('\n');
    out.into_bytes()
}

/// Returns [`layout_bytes`] for a stored override payload, or `Ok(None)` when it is not a GB20x
/// image or has `runtime_voltage_offsets` state `"off"`.
///
/// Returns `Err(VbiosError)` for a GB20x payload that fails to parse, holds a partial hook set
/// (`NO_RUNTIME_HOOKS`), or breaks a layout document rule (`VFE_LAYOUT_REFUSED`).
pub fn payload_layout(data: &[u8], name: &str) -> VbiosResult<Option<Vec<u8>>> {
    let image = from_bytes(data, name);
    if metadata(&image).architecture.family != Family::BlackwellGb20x {
        return Ok(None);
    }
    let parser = backend(&image, true)?;
    let RomBackend::Blackwell(ref blackwell) = parser else {
        return Ok(None);
    };
    let hooks = blackwell.runtime_hooks()?;
    if hooks.state == RuntimeHooksState::Off {
        return Ok(None);
    }
    let doc = document_from_hooks(image.blob(), blackwell, &hooks)?;
    Ok(Some(layout_bytes(&doc)))
}
