//! Read-only memory view: memory configurations, clock bands, timing entries, and the GB20x board profile.
//!
//! Turing, Ampere, Ada, and GB20x share the memory table layout (nouveau M0203, rammap, and timing tables):
//! - BIT `M+0x03` (`u16`, legacy-relative) is the memory configuration table, version `0x10`.
//! - BIT `P+0x04` is the memory clock table, version `0x11`.
//! - BIT `P+0x08` is the timing table, version `0x20`.
//! - GB20x object `0x89` holds undecoded per-board boot data anchored by two signatures `0x8B0` apart.

use crate::errors::{FormatError, FormatResult};
use crate::rom::image::{backend, hex_encode, sha256_hex, BiosImage, RomBackend};
use crate::rom::structure::read_u16;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Known NVIDIA `MEMORYINFO_VENDOR_ID` nibble codes.
pub const VENDORS: &[(u8, &str)] = &[(1, "Samsung"), (6, "SK hynix"), (0x0F, "Micron")];

/// Confirmed memory type nibble codes (`9` is GDDR6 in nouveau).
pub const TYPES: &[(u8, &str)] = &[(9, "GDDR6")];

/// Tentative memory type guesses inferred from board usage (`0xA` on GDDR6X, `0xD` on GB20x GDDR7).
pub const TYPE_GUESSES: &[(u8, &str)] = &[(0x0A, "GDDR6X"), (0x0D, "GDDR7")];

/// Decoded timing fields: `(name, word_index, first_bit, bit_width, confidence)`.
pub const TIMING_FIELDS: [(&str, usize, u32, u32, &str); 6] = [
    ("tRC", 0, 0, 8, "inferred"),
    ("tRAS", 0, 17, 7, "inferred"),
    ("tRP", 0, 24, 8, "inferred"),
    ("tRFC", 0, 8, 9, "probable"),
    ("CL", 1, 0, 6, "tentative"),
    ("tWR", 2, 16, 7, "tentative"),
];

/// Unit reported for decoded timing fields.
pub const UNIT: &str = "controller cycles";

/// Note explaining that strap selection belongs to board hardware rather than the ROM.
pub const STRAP_NOTE: &str = "the board sets the strap; the ROM cannot tell which configuration a card uses";

/// GB20x memory objects reached from BIT `M` (`u32` pointers), hashed whole for comparisons.
pub const MEMORY_OBJECTS: [(usize, &str); 6] = [
    (0x05, "training"),
    (0x09, "training patterns"),
    (0x19, "memory data"),
    (0x1D, "memory data"),
    (0x21, "memory data"),
    (0x25, "memory data"),
];

/// GB20x object ID holding the undecoded per-board profile.
pub const PROFILE_OBJECT: u32 = 0x89;

/// Group A and Group B header signatures inside GB20x object `0x89`.
pub const PROFILE_SIGNATURES: [[u8; 4]; 2] = [[0x12, 0x12, 0x98, 0x98], [0x95, 0x28, 0x94, 0x28]];

/// Distance from Group A signature to Group B header signature (`0x8B0`).
pub const PROFILE_DISTANCE: usize = 0x8B0;

/// Base offset of Group A inside object `0x89` (`0x6E0`).
pub const PROFILE_GROUP: usize = 0x6E0;

/// Reviewed Group A layout shifts relative to [`PROFILE_GROUP`].
pub const PROFILE_SHIFTS: [usize; 3] = [0, 0x408, 0x578];

/// Byte length of the Group B header before record B1 (`0x3A`).
pub const PROFILE_HEADER: usize = 0x3A;

/// Byte length of each profile record B1 / B2 (`0x716`).
pub const PROFILE_RECORD: usize = 0x716;

/// Column labels across records B1 and B2.
pub const PROFILE_COLUMNS: [&str; 4] = ["B1/0", "B1/1", "B2/0", "B2/1"];

const PROFILE_FIELDS_SPEC: &[u8] = concat!(
    "11222242421222122224222222242222222222222222222212222222212211244222222242222222222222222444222222222222",
    "22424444112242224212221222242222222422222222222222222122222222122242222224222222222222222222222222222222",
    "22222222222222222222222222222224444444424444444422442222124",
)
.as_bytes();

/// Byte sizes of the 267 paired fields opening each profile record (`2 * sum == 0x4AE`).
pub const PROFILE_FIELDS: [usize; 267] = {
    assert!(PROFILE_FIELDS_SPEC.len() == 267);
    let mut out = [0usize; 267];
    let mut i = 0;
    while i < 267 {
        out[i] = (PROFILE_FIELDS_SPEC[i] - b'0') as usize;
        i += 1;
    }
    out
};

/// Offset inside a profile record where the trailing `0x268`-byte index lists start.
pub const PROFILE_LISTS: usize = 0x4AE;

/// Marker immediately following the two `u16[4]` arrays `0x100` bytes before Group A.
pub const ARRAYS_MARKER: [u8; 4] = [0x21, 0x43, 0x34, 0x12];

/// Distance before Group A where the two `u16[4]` arrays start (`0x110`).
pub const ARRAYS_AT: usize = 0x110;

/// Guard bytes preceding the `u8[2]` flags after record B2.
pub const FLAGS_BEFORE: [u8; 4] = [0x23, 0x61, 0x81, 0x29];

/// Guard bytes following the `u8[2]` flags after record B2.
pub const FLAGS_AFTER: [u8; 3] = [0x28, 0x22, 0x29];

/// Looks up a vendor name by nibble code in [`VENDORS`].
pub fn vendor_name(code: u8) -> Option<&'static str> {
    VENDORS.iter().find_map(|&(k, v)| (k == code).then_some(v))
}

/// Looks up a confirmed memory type name by nibble code in [`TYPES`].
pub fn type_name(code: u8) -> Option<&'static str> {
    TYPES.iter().find_map(|&(k, v)| (k == code).then_some(v))
}

/// Looks up a tentative memory type guess by nibble code in [`TYPE_GUESSES`].
pub fn type_guess(code: u8) -> Option<&'static str> {
    TYPE_GUESSES.iter().find_map(|&(k, v)| (k == code).then_some(v))
}

/// Returns a schema-v1 `{"status": "unrecognized", "reason": ...}` JSON object.
pub fn unrecognized(reason: impl fmt::Display) -> Value {
    json!({
        "status": "unrecognized",
        "reason": reason.to_string(),
    })
}

/// Returns `false` for a `0-0 MHz` placeholder band (`max_mhz <= 0`).
pub fn in_use(band: &Value) -> bool {
    band.get("max_mhz")
        .is_some_and(|v| v.as_u64().is_some_and(|n| n > 0) || v.as_i64().is_some_and(|n| n > 0))
}

fn header(blob: &[u8], at: usize, size: usize) -> FormatResult<&[u8]> {
    let end = at
        .checked_add(size)
        .ok_or_else(|| FormatError::new(format!("table header outside the image at {at:#x}")))?;
    if end > blob.len() {
        return Err(FormatError::new(format!("table header outside the image at {at:#x}")));
    }
    Ok(&blob[at..end])
}

/// Returns the GB20x object ID string (`"0x10"`) owning `at..at+size`, or `None` in a legacy image
/// or table-layout ROM.
fn owner(parser: &RomBackend, at: usize, size: usize) -> FormatResult<Option<String>> {
    match parser {
        RomBackend::Blackwell(rom) => {
            if rom.legacy.start <= at && at.checked_add(size).is_some_and(|end| end <= rom.legacy.end) {
                return Ok(None);
            }
            let obj = rom.object_for(at, size)?;
            Ok(Some(format!("{:#04x}", obj.id)))
        }
        RomBackend::Table(rom) => {
            rom.owner(at, size)?;
            Ok(None)
        }
    }
}

fn make_table(parser: &RomBackend, name: &str, at: usize, size: usize) -> FormatResult<Value> {
    let obj = owner(parser, at, size)?;
    let blob = parser.blob();
    Ok(json!({
        "table": name,
        "object": obj,
        "offset": format!("{at:#x}"),
        "size": size,
        "sha256": sha256_hex(&blob[at..at + size]),
    }))
}

fn decode_configurations(parser: &RomBackend) -> FormatResult<(Value, Value)> {
    let (blob, legacy_start, tokens) = match parser {
        RomBackend::Blackwell(rom) => (rom.blob(), rom.legacy.start, &rom.tokens),
        RomBackend::Table(rom) => (rom.blob(), rom.legacy().start, rom.tokens()),
    };
    let Some(token) = tokens.get(&'M') else {
        return Err(FormatError::new("no version-2 BIT memory token"));
    };
    if token.version != 2 || token.size < 5 {
        return Err(FormatError::new("no version-2 BIT memory token"));
    }
    let rel = read_u16(blob, token.data + 3)? as usize;
    let at = legacy_start
        .checked_add(rel)
        .ok_or_else(|| FormatError::new("unrecognized memory configuration table"))?;
    let hdr = header(blob, at, 5)?;
    let version = hdr[0];
    let hs = hdr[1] as usize;
    let size = hdr[2] as usize;
    let count = hdr[3] as usize;
    let lookup = hdr[4];
    if version != 0x10 || hs < 7 || size < 2 || count == 0 || lookup != 0 {
        return Err(FormatError::new("unrecognized memory configuration table"));
    }
    let table = make_table(parser, "memory configurations", at, hs + size * count)?;
    let mut items = Vec::new();
    for i in 0..count {
        let e = at + hs + size * i;
        let kind = blob[e] & 0x0F;
        if kind == 0x0F {
            continue;
        }
        let strap = blob[e] >> 4;
        let column = blob[e + 1] & 0x0F;
        let vendor = blob[e + 1] >> 4;
        items.push(json!({
            "entry": i,
            "strap": strap,
            "column": column,
            "vendor": vendor_name(vendor),
            "vendor_code": format!("{vendor:#x}"),
            "type_code": format!("{kind:#x}"),
            "type": type_name(kind),
            "type_guess": type_guess(kind),
            "raw": hex_encode(&blob[e..e + size]),
        }));
    }
    let offset = table
        .get("offset")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Ok((
        json!({
            "status": "recognized",
            "offset": offset,
            "items": items,
        }),
        table,
    ))
}

fn decode_bands(parser: &RomBackend, columns: Option<&[usize]>) -> FormatResult<(Value, Value)> {
    let blob = parser.blob();
    let at = match parser {
        RomBackend::Blackwell(rom) => rom.pointer('P', 4)?,
        RomBackend::Table(rom) => rom.pointer('P', 4)?,
    };
    let hdr = header(blob, at, 6)?;
    let version = hdr[0];
    let hs = hdr[1] as usize;
    let size = hdr[2] as usize;
    let subsize = hdr[3] as usize;
    let subcount = hdr[4] as usize;
    let count = hdr[5] as usize;
    if version != 0x11 || hs < 6 || size < 4 || subsize == 0 || subcount == 0 || count == 0 {
        return Err(FormatError::new("unrecognized memory clock table"));
    }
    let stride = size + subsize * subcount;
    let table = make_table(parser, "memory clock bands", at, hs + stride * count)?;
    let dram_res = match parser {
        RomBackend::Blackwell(rom) => rom.dram_points(),
        RomBackend::Table(rom) => rom.dram_points(),
    };
    let (points, reason): (Option<Vec<u16>>, Option<String>) = match dram_res {
        Ok(dp) => (Some(dp.points.into_iter().map(|p| p.mhz).collect()), None),
        Err(exc) => (None, Some(exc.to_string())),
    };
    let outside: Vec<usize> = match columns {
        Some(cols) => cols.iter().copied().filter(|&c| c >= subcount).collect(),
        None => Vec::new(),
    };
    let active_cols: Vec<usize> = match columns {
        Some(cols) => cols.iter().copied().filter(|&c| c < subcount).collect(),
        None => (0..subcount).collect(),
    };
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let e = at + hs + stride * i;
        let low = u16::from_le_bytes([blob[e], blob[e + 1]]);
        let high = u16::from_le_bytes([blob[e + 2], blob[e + 3]]);
        let mut timing_index = Map::new();
        let mut sub_entries = Map::new();
        for &c in &active_cols {
            let s = e + size + subsize * c;
            let key = c.to_string();
            let tval = if blob[s] == 0xFF { Value::Null } else { json!(blob[s]) };
            timing_index.insert(key.clone(), tval);
            sub_entries.insert(key, json!(hex_encode(&blob[s..s + subsize])));
        }
        let stock_points: Vec<u16> = match &points {
            Some(pts) => pts.iter().copied().filter(|&p| low <= p && p <= high).collect(),
            None => Vec::new(),
        };
        items.push(json!({
            "entry": i,
            "min_mhz": low,
            "max_mhz": high,
            "timing_index": Value::Object(timing_index),
            "stock_points": stock_points,
            "raw": hex_encode(&blob[e..e + size]),
            "sub_entries": Value::Object(sub_entries),
        }));
    }
    let offset = table
        .get("offset")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut section = Map::new();
    section.insert("status".to_string(), json!("recognized"));
    section.insert("offset".to_string(), json!(offset));
    section.insert("column_count".to_string(), json!(subcount));
    section.insert("columns".to_string(), json!(active_cols));
    section.insert("stock_points".to_string(), json!(points));
    section.insert("items".to_string(), Value::Array(items));
    if !outside.is_empty() {
        section.insert("outside_table".to_string(), json!(outside));
    }
    if let Some(reason_text) = reason.filter(|r| !r.is_empty()) {
        section.insert("stock_points_reason".to_string(), json!(reason_text));
    }
    Ok((Value::Object(section), table))
}

fn decode_timings(parser: &RomBackend, indices: &BTreeSet<usize>) -> FormatResult<(Value, Value)> {
    let blob = parser.blob();
    let at = match parser {
        RomBackend::Blackwell(rom) => rom.pointer('P', 8)?,
        RomBackend::Table(rom) => rom.pointer('P', 8)?,
    };
    let hdr = header(blob, at, 6)?;
    let version = hdr[0];
    let hs = hdr[1] as usize;
    let size = hdr[2] as usize;
    let subcount = hdr[4] as usize;
    let count = hdr[5] as usize;
    if version != 0x20 || hs < 6 || size < 12 || subcount != 0 || count == 0 {
        return Err(FormatError::new("unrecognized timing table"));
    }
    let table = make_table(parser, "timings", at, hs + size * count)?;
    let mut items = Vec::new();
    for &i in indices.iter().filter(|&&i| i < count) {
        let e = at + hs + size * i;
        let words = [
            u32::from_le_bytes([blob[e], blob[e + 1], blob[e + 2], blob[e + 3]]),
            u32::from_le_bytes([blob[e + 4], blob[e + 5], blob[e + 6], blob[e + 7]]),
            u32::from_le_bytes([blob[e + 8], blob[e + 9], blob[e + 10], blob[e + 11]]),
        ];
        let mut decoded = Map::new();
        for &(name, word, shift, width, _) in &TIMING_FIELDS {
            let val = (words[word] >> shift) & ((1u32 << width) - 1);
            decoded.insert(name.to_string(), json!(val));
        }
        items.push(json!({
            "index": i,
            "offset": format!("{e:#x}"),
            "raw": hex_encode(&blob[e..e + size]),
            "decoded": Value::Object(decoded),
        }));
    }
    let mut confidence = Map::new();
    for &(name, _, _, _, level) in &TIMING_FIELDS {
        confidence.insert(name.to_string(), json!(level));
    }
    let offset = table
        .get("offset")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut section = Map::new();
    section.insert("status".to_string(), json!("recognized"));
    section.insert("offset".to_string(), json!(offset));
    section.insert("entry_size".to_string(), json!(size));
    section.insert("count".to_string(), json!(count));
    section.insert("unit".to_string(), json!(UNIT));
    section.insert("confidence".to_string(), Value::Object(confidence));
    section.insert("items".to_string(), Value::Array(items));
    let missing: Vec<usize> = indices.iter().copied().filter(|&i| i >= count).collect();
    if !missing.is_empty() {
        section.insert("outside_table".to_string(), json!(missing));
    }
    Ok((Value::Object(section), table))
}

fn count_non_overlapping(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || needle.len() > haystack.len() {
        return 0;
    }
    let mut count = 0;
    let mut i = 0;
    while i + needle.len() <= haystack.len() {
        if &haystack[i..i + needle.len()] == needle {
            count += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    count
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_column(record: &[u8], column: usize) -> Vec<&[u8]> {
    let mut fields = Vec::with_capacity(PROFILE_FIELDS.len());
    let mut at = 0usize;
    for &size in &PROFILE_FIELDS {
        let start = at + size * column;
        fields.push(&record[start..start + size]);
        at += 2 * size;
    }
    fields
}

/// Decodes the undecoded board profile of a GB20x object `0x89` (`data` at ROM offset `base`),
/// or returns an unrecognized status JSON object.
pub fn board_profile(data: &[u8], base: usize, raw: bool) -> Value {
    if PROFILE_SIGNATURES
        .iter()
        .any(|sig| count_non_overlapping(data, sig) != 1)
    {
        return unrecognized("the board profile signatures are absent or repeated");
    }
    let group = find_subslice(data, &PROFILE_SIGNATURES[0]).unwrap();
    let header_at = find_subslice(data, &PROFILE_SIGNATURES[1]).unwrap();
    let shift = match (header_at.checked_sub(group), group.checked_sub(PROFILE_GROUP)) {
        (Some(dist), Some(shift)) if dist == PROFILE_DISTANCE && PROFILE_SHIFTS.contains(&shift) => shift,
        _ => return unrecognized("the board profile signatures are at an unreviewed position"),
    };
    let b1 = header_at + PROFILE_HEADER;
    let end = b1 + 2 * PROFILE_RECORD;
    if end > data.len() {
        return unrecognized("the board profile records exceed the object");
    }
    let head = &data[header_at..b1];
    let records = [&data[b1..b1 + PROFILE_RECORD], &data[b1 + PROFILE_RECORD..end]];
    let columns: [Vec<&[u8]>; 4] = [
        extract_column(records[0], 0),
        extract_column(records[0], 1),
        extract_column(records[1], 0),
        extract_column(records[1], 1),
    ];

    let mut covered = Vec::with_capacity(head.len() + 2 * PROFILE_RECORD + 18);
    covered.extend_from_slice(head);
    covered.extend_from_slice(records[0]);
    covered.extend_from_slice(records[1]);

    let arrays = if data.get(group - 0x100..group - 0xFC) == Some(&ARRAYS_MARKER[..]) {
        let arr_off = group - ARRAYS_AT;
        let row0 = [
            u16::from_le_bytes([data[arr_off], data[arr_off + 1]]),
            u16::from_le_bytes([data[arr_off + 2], data[arr_off + 3]]),
            u16::from_le_bytes([data[arr_off + 4], data[arr_off + 5]]),
            u16::from_le_bytes([data[arr_off + 6], data[arr_off + 7]]),
        ];
        let row1 = [
            u16::from_le_bytes([data[arr_off + 8], data[arr_off + 9]]),
            u16::from_le_bytes([data[arr_off + 10], data[arr_off + 11]]),
            u16::from_le_bytes([data[arr_off + 12], data[arr_off + 13]]),
            u16::from_le_bytes([data[arr_off + 14], data[arr_off + 15]]),
        ];
        covered.extend_from_slice(&data[arr_off..arr_off + 16]);
        json!({
            "status": "recognized",
            "offset": format!("{:#x}", base + arr_off),
            "values": [row0, row1],
        })
    } else {
        unrecognized("the array marker is absent")
    };

    let flags = if data.get(end + 2..end + 6) == Some(&FLAGS_BEFORE[..])
        && data.get(end + 0x0D..end + 0x10) == Some(&FLAGS_AFTER[..])
    {
        let flag_slice = &data[end + 0x0A..end + 0x0C];
        covered.extend_from_slice(flag_slice);
        json!({
            "status": "recognized",
            "offset": format!("{:#x}", base + end + 0x0A),
            "values": [flag_slice[0], flag_slice[1]],
        })
    } else {
        unrecognized("the flag bytes are not in the reviewed layout")
    };

    let tag0 = u16::from_be_bytes([head[0x2E], head[0x2F]]);
    let tag1 = u16::from_be_bytes([head[0x32], head[0x33]]);
    let mut fp_input = Vec::with_capacity(head.len() + PROFILE_LISTS / 2);
    fp_input.extend_from_slice(head);
    for field in &columns[0] {
        fp_input.extend_from_slice(field);
    }
    let fingerprint = sha256_hex(&fp_input)[..16].to_string();
    let digest = sha256_hex(&covered);

    let mut result = Map::new();
    result.insert("status".to_string(), json!("recognized"));
    result.insert("object".to_string(), json!(format!("{PROFILE_OBJECT:#04x}")));
    result.insert("offset".to_string(), json!(format!("{:#x}", base + header_at)));
    result.insert("layout_shift".to_string(), json!(format!("{shift:#x}")));
    result.insert(
        "tag".to_string(),
        json!([format!("{tag0:#06x}"), format!("{tag1:#06x}")]),
    );
    result.insert("fingerprint".to_string(), json!(fingerprint));
    result.insert("sha256".to_string(), json!(digest));

    if !raw {
        return Value::Object(result);
    }

    let mut at = 0usize;
    let mut fields = Vec::with_capacity(PROFILE_FIELDS.len());
    for (i, &size) in PROFILE_FIELDS.iter().enumerate() {
        let mut entry = Map::new();
        entry.insert("offset".to_string(), json!(format!("{at:#05x}")));
        entry.insert("size".to_string(), json!(size));
        for (col_idx, &col_name) in PROFILE_COLUMNS.iter().enumerate() {
            entry.insert(col_name.to_string(), json!(hex_encode(columns[col_idx][i])));
        }
        fields.push(Value::Object(entry));
        at += 2 * size;
    }

    result.insert("header".to_string(), json!(hex_encode(head)));
    result.insert(
        "records".to_string(),
        json!({
            "B1": format!("{:#x}", base + b1),
            "B2": format!("{:#x}", base + b1 + PROFILE_RECORD),
        }),
    );
    result.insert("record_size".to_string(), json!(PROFILE_RECORD));
    result.insert("fields".to_string(), Value::Array(fields));
    result.insert(
        "index_lists".to_string(),
        json!({
            "B1": hex_encode(&records[0][PROFILE_LISTS..]),
            "B2": hex_encode(&records[1][PROFILE_LISTS..]),
        }),
    );
    result.insert("arrays".to_string(), arrays);
    result.insert("flags".to_string(), flags);
    Value::Object(result)
}

fn profile(parser: &RomBackend, raw: bool) -> Value {
    let RomBackend::Blackwell(rom) = parser else {
        return json!({
            "status": "not-applicable",
            "reason": "object 0x89 belongs to the GB20x object directory",
        });
    };
    let found: Vec<_> = rom.objects.iter().filter(|o| o.id == PROFILE_OBJECT).collect();
    if found.len() != 1 {
        return unrecognized("no object 0x89");
    }
    let obj = found[0];
    board_profile(&rom.blob()[obj.data..obj.data + obj.size], obj.data, raw)
}

fn memory_objects(parser: &RomBackend) -> Vec<Value> {
    let RomBackend::Blackwell(rom) = parser else {
        return Vec::new();
    };
    let blob = rom.blob();
    let mut found = Vec::new();
    for &(offset, name) in &MEMORY_OBJECTS {
        let Ok(ptr) = rom.pointer('M', offset) else {
            continue;
        };
        let Ok(obj) = rom.object_for(ptr, 1) else {
            continue;
        };
        found.push(json!({
            "table": name,
            "object": format!("{:#04x}", obj.id),
            "offset": format!("{:#x}", obj.data),
            "size": obj.size,
            "sha256": sha256_hex(&blob[obj.data..obj.data + obj.size]),
        }));
    }
    found
}

/// Builds a read-only memory report from a [`BiosImage`].
///
/// Any section that cannot be verified reports `"status": "unrecognized"` with a reason.
/// Setting `raw` includes the GB20x board profile's field bytes, index lists, arrays, and flags.
pub fn memory_report(image: &BiosImage, raw: bool) -> Value {
    match backend(image, true) {
        Ok(parser) => memory_report_from_backend(&parser, raw),
        Err(exc) => json!({
            "schema_version": 1,
            "file": image.name(),
            "sha256": image.sha256(),
            "status": "unrecognized",
            "reason": exc.to_string(),
        }),
    }
}

/// Builds a read-only memory report from an already-parsed [`RomBackend`].
pub fn memory_report_from_backend(parser: &RomBackend, raw: bool) -> Value {
    let family = match parser {
        RomBackend::Blackwell(_) => "blackwell-gb20x",
        RomBackend::Table(rom) => rom.family().as_str(),
    };
    let mut tables = Vec::new();

    let configurations = match decode_configurations(parser) {
        Ok((section, table)) => {
            tables.push(table);
            section
        }
        Err(err) => unrecognized(err),
    };

    let columns: Option<Vec<usize>> = if configurations.get("status").and_then(Value::as_str) == Some("recognized") {
        let cols: BTreeSet<usize> = configurations
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| item.get("column").and_then(Value::as_u64).map(|v| v as usize))
            .collect();
        Some(cols.into_iter().collect())
    } else {
        None
    };

    let bands = match decode_bands(parser, columns.as_deref()) {
        Ok((section, table)) => {
            tables.push(table);
            section
        }
        Err(err) => unrecognized(err),
    };

    let timings = if bands.get("status").and_then(Value::as_str) == Some("recognized") {
        let mut indices = BTreeSet::new();
        if let Some(items) = bands.get("items").and_then(Value::as_array) {
            for band in items {
                if !in_use(band) {
                    continue;
                }
                if let Some(tmap) = band.get("timing_index").and_then(Value::as_object) {
                    for val in tmap.values() {
                        if let Some(idx) = val.as_u64() {
                            indices.insert(idx as usize);
                        }
                    }
                }
            }
        }
        match decode_timings(parser, &indices) {
            Ok((section, table)) => {
                tables.push(table);
                section
            }
            Err(err) => unrecognized(err),
        }
    } else {
        unrecognized("no memory clock bands select the timing entries")
    };

    tables.extend(memory_objects(parser));
    let board_profile_val = profile(parser, raw);

    json!({
        "schema_version": 1,
        "file": parser.name(),
        "sha256": sha256_hex(parser.blob()),
        "status": "recognized",
        "family": family,
        "strap_note": STRAP_NOTE,
        "tables": tables,
        "configurations": configurations,
        "bands": bands,
        "timings": timings,
        "board_profile": board_profile_val,
    })
}

/// Formats a table comparison key: `"memory clock bands (0x0f)"` on GB20x, `"memory clock bands"` elsewhere.
pub fn table_key(table: &Value) -> String {
    let name = table.get("table").and_then(Value::as_str).unwrap_or("");
    match table.get("object").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(obj) => format!("{name} ({obj})"),
        None => name.to_string(),
    }
}

fn differing<K, FKey, FVal>(a: &[&Value], b: &[&Value], key: FKey, value: FVal) -> Vec<K>
where
    K: Ord + Clone,
    FKey: Fn(&Value) -> K,
    FVal: Fn(&Value) -> Value,
{
    let mut left: BTreeMap<K, Value> = BTreeMap::new();
    for item in a {
        left.insert(key(item), value(item));
    }
    let mut right: BTreeMap<K, Value> = BTreeMap::new();
    for item in b {
        right.insert(key(item), value(item));
    }
    let keys: BTreeSet<K> = left.keys().chain(right.keys()).cloned().collect();
    keys.into_iter().filter(|k| left.get(k) != right.get(k)).collect()
}

fn compare_items<FKey, FVal, FUsed>(a: &Value, b: &Value, section: &str, key: FKey, value: FVal, used: FUsed) -> Value
where
    FKey: Fn(&Value) -> i64,
    FVal: Fn(&Value) -> Value,
    FUsed: Fn(&Value) -> bool,
{
    let sa = a.get(section);
    let sb = b.get(section);
    let a_ok = sa.and_then(|s| s.get("status")).and_then(Value::as_str) == Some("recognized");
    let b_ok = sb.and_then(|s| s.get("status")).and_then(Value::as_str) == Some("recognized");
    if !a_ok || !b_ok {
        return json!({
            "status": "unavailable",
            "reason": format!("{section} not recognized in one or both images"),
        });
    }
    let empty = Vec::new();
    let items_a: Vec<&Value> = sa
        .and_then(|s| s.get("items"))
        .and_then(Value::as_array)
        .unwrap_or(&empty)
        .iter()
        .filter(|item| used(item))
        .collect();
    let items_b: Vec<&Value> = sb
        .and_then(|s| s.get("items"))
        .and_then(Value::as_array)
        .unwrap_or(&empty)
        .iter()
        .filter(|item| used(item))
        .collect();
    let keys = differing(&items_a, &items_b, key, value);
    json!({
        "status": if keys.is_empty() { "identical" } else { "differs" },
        "count": keys.len(),
        "keys": keys,
    })
}

fn compare_profiles(a: Option<&Value>, b: Option<&Value>) -> Value {
    let sa = a.and_then(|v| v.get("status")).and_then(Value::as_str);
    let sb = b.and_then(|v| v.get("status")).and_then(Value::as_str);
    if sa == Some("not-applicable") || sb == Some("not-applicable") {
        return json!({ "status": "not-applicable" });
    }
    if sa != Some("recognized") || sb != Some("recognized") {
        return json!({
            "status": "unavailable",
            "reason": "board profile not recognized in one or both images",
        });
    }
    let a = a.unwrap();
    let b = b.unwrap();
    let status = if a.get("sha256") == b.get("sha256") {
        "identical"
    } else {
        "differs"
    };
    let tag = if a.get("tag") == b.get("tag") {
        "identical"
    } else {
        "differs"
    };
    let fingerprint = if a.get("fingerprint") == b.get("fingerprint") {
        "identical"
    } else {
        "differs"
    };

    let mut result = Map::new();
    result.insert("status".to_string(), json!(status));
    result.insert("meaning".to_string(), json!("unknown"));
    result.insert("tag".to_string(), json!(tag));
    result.insert("fingerprint".to_string(), json!(fingerprint));
    result.insert("fields".to_string(), Value::Null);

    if let (Some(af), Some(bf)) = (
        a.get("fields").and_then(Value::as_array),
        b.get("fields").and_then(Value::as_array),
    ) {
        let mut configs = Map::new();
        let mut total = 0usize;
        for &name in &PROFILE_COLUMNS {
            let diffs = af
                .iter()
                .zip(bf.iter())
                .filter(|(x, y)| x.get(name) != y.get(name))
                .count();
            total += diffs;
            configs.insert(name.to_string(), json!(diffs));
        }
        result.insert("configurations".to_string(), Value::Object(configs));
        result.insert("fields".to_string(), json!(total));
        for part in ["header", "index_lists"] {
            let part_status = if a.get(part) == b.get(part) {
                "identical"
            } else {
                "differs"
            };
            result.insert(part.to_string(), json!(part_status));
        }
        for part in ["arrays", "flags"] {
            let va = a.get(part).and_then(|v| v.get("values")).filter(|v| !v.is_null());
            let vb = b.get(part).and_then(|v| v.get("values")).filter(|v| !v.is_null());
            let part_status = match (va, vb) {
                (Some(x), Some(y)) if x == y => "identical",
                (Some(_), Some(_)) => "differs",
                _ => "unavailable",
            };
            result.insert(part.to_string(), json!(part_status));
        }
    }
    Value::Object(result)
}

/// Compares two memory reports per section, reporting whether each section is `"identical"`,
/// `"differs"`, `"unavailable"`, or `"not-applicable"`.
pub fn compare(a: &Value, b: &Value) -> Value {
    let configurations = compare_items(
        a,
        b,
        "configurations",
        |i| i.get("strap").and_then(Value::as_i64).unwrap_or_default(),
        |i| {
            json!([
                i.get("column").cloned().unwrap_or(Value::Null),
                i.get("vendor_code").cloned().unwrap_or(Value::Null),
                i.get("type_code").cloned().unwrap_or(Value::Null),
                i.get("raw").cloned().unwrap_or(Value::Null),
            ])
        },
        |_| true,
    );
    let bands = compare_items(
        a,
        b,
        "bands",
        |i| i.get("entry").and_then(Value::as_i64).unwrap_or_default(),
        |i| {
            json!([
                i.get("raw").cloned().unwrap_or(Value::Null),
                i.get("sub_entries").cloned().unwrap_or(Value::Null),
            ])
        },
        in_use,
    );
    let mut timings = compare_items(
        a,
        b,
        "timings",
        |i| i.get("index").and_then(Value::as_i64).unwrap_or_default(),
        |i| i.get("raw").cloned().unwrap_or(Value::Null),
        |_| true,
    );
    if timings.get("status").and_then(Value::as_str) == Some("differs") {
        let mut left: BTreeMap<i64, &Map<String, Value>> = BTreeMap::new();
        if let Some(items) = a.get("timings").and_then(|t| t.get("items")).and_then(Value::as_array) {
            for item in items {
                if let (Some(idx), Some(decoded)) = (
                    item.get("index").and_then(Value::as_i64),
                    item.get("decoded").and_then(Value::as_object),
                ) {
                    left.insert(idx, decoded);
                }
            }
        }
        let mut right: BTreeMap<i64, &Map<String, Value>> = BTreeMap::new();
        if let Some(items) = b.get("timings").and_then(|t| t.get("items")).and_then(Value::as_array) {
            for item in items {
                if let (Some(idx), Some(decoded)) = (
                    item.get("index").and_then(Value::as_i64),
                    item.get("decoded").and_then(Value::as_object),
                ) {
                    right.insert(idx, decoded);
                }
            }
        }
        let mut fields: BTreeSet<String> = BTreeSet::new();
        if let Some(diff_keys) = timings.get("keys").and_then(Value::as_array) {
            for k in diff_keys {
                if let Some(idx) = k.as_i64() {
                    if let (Some(ld), Some(rd)) = (left.get(&idx), right.get(&idx)) {
                        for (name, lv) in *ld {
                            if rd.get(name) != Some(lv) {
                                fields.insert(name.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Some(obj) = timings.as_object_mut() {
            obj.insert(
                "fields".to_string(),
                Value::Array(fields.into_iter().map(Value::String).collect()),
            );
        }
    }

    let tables = if a.get("status").and_then(Value::as_str) == Some("recognized")
        && b.get("status").and_then(Value::as_str) == Some("recognized")
    {
        let empty = Vec::new();
        let ta: Vec<&Value> = a
            .get("tables")
            .and_then(Value::as_array)
            .unwrap_or(&empty)
            .iter()
            .collect();
        let tb: Vec<&Value> = b
            .get("tables")
            .and_then(Value::as_array)
            .unwrap_or(&empty)
            .iter()
            .collect();
        let diff = differing(&ta, &tb, table_key, |t| t.get("sha256").cloned().unwrap_or(Value::Null));
        json!({
            "status": if diff.is_empty() { "identical" } else { "differs" },
            "count": diff.len(),
            "keys": diff,
        })
    } else {
        json!({
            "status": "unavailable",
            "reason": "image not recognized",
        })
    };

    let board_profile_cmp = compare_profiles(a.get("board_profile"), b.get("board_profile"));

    json!({
        "schema_version": 1,
        "a": {
            "file": a.get("file").cloned().unwrap_or(Value::Null),
            "sha256": a.get("sha256").cloned().unwrap_or(Value::Null),
        },
        "b": {
            "file": b.get("file").cloned().unwrap_or(Value::Null),
            "sha256": b.get("sha256").cloned().unwrap_or(Value::Null),
        },
        "sections": {
            "configurations": configurations,
            "bands": bands,
            "timings": timings,
            "tables": tables,
            "board_profile": board_profile_cmp,
        },
    })
}
