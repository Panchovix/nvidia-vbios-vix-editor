//! Synthetic unit tests for `vbios_core::rom::memory` covering `MemoryTableTests` and `BoardProfileTests`.

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use vbios_core::rom::image::{backend, from_bytes, metadata, sha256_hex, sha384_bytes};
use vbios_core::rom::memory::{
    board_profile, compare, in_use, memory_report, memory_report_from_backend, table_key, unrecognized, ARRAYS_AT,
    ARRAYS_MARKER, FLAGS_AFTER, FLAGS_BEFORE, MEMORY_OBJECTS, PROFILE_COLUMNS, PROFILE_DISTANCE, PROFILE_FIELDS,
    PROFILE_GROUP, PROFILE_HEADER, PROFILE_LISTS, PROFILE_OBJECT, PROFILE_RECORD, PROFILE_SHIFTS, PROFILE_SIGNATURES,
    STRAP_NOTE, TIMING_FIELDS, TYPES, TYPE_GUESSES, UNIT, VENDORS,
};

const MEMORY_TIMING: [u8; 12] = [0x4F, 0xFD, 0x6A, 0x1A, 0xA3, 0x05, 0x68, 0x79, 0x00, 0x0F, 0x2A, 0xCC];

fn put_u16(buf: &mut [u8], at: usize, val: u16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_i16(buf: &mut [u8], at: usize, val: i16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, val: u32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

fn put_f32(buf: &mut [u8], at: usize, val: f32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

fn parse_hex_offset(s: &str) -> usize {
    let trimmed = s.strip_prefix("0x").expect("expected 0x-prefixed hex offset");
    usize::from_str_radix(trimmed, 16).expect("valid hex offset")
}

fn hex_decode(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0);
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// Synthetic object `0x89` bytes: both signatures, records B1/B2 counting up mod 251, arrays, and flags.
fn profile_object(shift: usize, arrays: bool, flags: bool) -> (Vec<u8>, usize, usize) {
    let mut data = vec![0u8; 0x3000];
    let group = 0x6E0 + shift;
    let header = group + 0x8B0;
    data[group..group + 4].copy_from_slice(&[0x12, 0x12, 0x98, 0x98]);
    data[header..header + 4].copy_from_slice(&[0x95, 0x28, 0x94, 0x28]);
    data[header + 0x2E..header + 0x34].copy_from_slice(&[0x00, 0x29, 0x01, 0x00, 0x00, 0x03]);
    let b1 = header + 0x3A;
    for i in 0..(2 * PROFILE_RECORD) {
        data[b1 + i] = (i % 251) as u8;
    }
    if arrays {
        let vals: [u16; 8] = [1000, 1000, 1000, 216, 300, 300, 300, 0];
        for (i, &v) in vals.iter().enumerate() {
            put_u16(&mut data, group - 0x110 + 2 * i, v);
        }
        data[group - 0x100..group - 0xFC].copy_from_slice(&[0x21, 0x43, 0x34, 0x12]);
    }
    let end = b1 + 2 * PROFILE_RECORD;
    if flags {
        data[end + 2..end + 6].copy_from_slice(&[0x23, 0x61, 0x81, 0x29]);
        data[end + 0x0A..end + 0x10].copy_from_slice(&[0x01, 0x00, 0x48, 0x28, 0x22, 0x29]);
    }
    (data, header, b1)
}

fn install_memory_tables(b: &mut [u8], bit: usize, pointer: impl Fn(usize) -> u32) {
    // BIT token 'M' version 2, size 5, at legacy + 1200
    b[bit + 24] = b'M';
    b[bit + 25] = 2;
    put_u16(b, bit + 26, 5);
    put_u16(b, bit + 28, 1200);
    b[1200] = 4;
    put_u16(b, 1203, 1300);

    // Memory configuration table at +1300
    b[1300..1307].copy_from_slice(&[0x10, 0x07, 0x06, 0x10, 0x00, 0x00, 0x00]);
    for i in 0..16 {
        b[1307 + 6 * i] = 0x0F;
    }
    for (i, &(strap_type, vendor_column)) in [(0x09u8, 0x10u8), (0x1A, 0x61), (0x2D, 0xF1), (0x53, 0x23)]
        .iter()
        .enumerate()
    {
        b[1307 + 6 * i] = strap_type;
        b[1308 + 6 * i] = vendor_column;
    }

    // Memory clock bands (P+0x04 -> +8600)
    put_u32(b, 256 + 0x04, pointer(8600));
    b[8600..8606].copy_from_slice(&[0x11, 0x06, 0x08, 0x02, 0x04, 0x03]);
    let bands_spec: [(u16, u16, [u8; 4]); 3] = [
        (0, 540, [0, 2, 3, 0xFF]),
        (541, 5000, [2, 3, 3, 0xFF]),
        (5001, 16383, [1, 4, 4, 0xFF]),
    ];
    for (i, &(low, high, cols)) in bands_spec.iter().enumerate() {
        let e = 8606 + 16 * i;
        put_u16(b, e, low);
        put_u16(b, e + 2, high);
        for (c, &index) in cols.iter().enumerate() {
            b[e + 8 + 2 * c] = index;
        }
    }

    // Timing table (P+0x08 -> +8700)
    put_u32(b, 256 + 0x08, pointer(8700));
    b[8700..8706].copy_from_slice(&[0x20, 0x06, 0x10, 0x0C, 0x00, 0x05]);
    for i in 0u32..5 {
        let e = 8706 + 16 * (i as usize);
        let w0 = (6 + 10 * i) | ((20 + i) << 8) | ((4 + 5 * i) << 17) | ((2 + 5 * i) << 24);
        let w1 = 9 + i;
        let w2 = (4 + i) << 16;
        put_u32(b, e, w0);
        put_u32(b, e + 4, w1);
        put_u32(b, e + 8, w2);
    }
    b[8706 + 16..8706 + 28].copy_from_slice(&MEMORY_TIMING);
}

/// Synthetic Ada ROM matching Python `synthetic_rom(memory=...)`.
fn synthetic_ada_rom(memory: bool) -> Vec<u8> {
    let device = 0x28B0u16;
    let version = b"95.07.47.00.19";
    let prefix = 512usize;
    let chain_size = 11264usize;
    let bank_size = 12288usize;
    let tail = b"ARCHIVE-IDENTITY";
    let mut output = vec![0xFFu8; bank_size + tail.len()];
    output[bank_size..].copy_from_slice(tail);

    let mut b = vec![0u8; chain_size];
    let images: [(usize, usize, [u8; 2], u8, u16, u8); 4] = [
        (0, 2048, [0x55, 0xAA], 0, device, 0),
        (2048, 512, [0x55, 0xAA], 3, device, 0x80),
        (2560, 512, *b"VN", 0xE0, device & 0xFF80, 0),
        (3072, 8192, *b"VN", 0xE0, device & 0xFF80, 0x80),
    ];
    for &(start, size, sig, code, dev, last) in &images {
        b[start..start + 2].copy_from_slice(&sig);
        put_u16(&mut b, start + 24, 32);
        let h = start + 32;
        b[h..h + 4].copy_from_slice(if code == 0 || code == 3 { b"PCIR" } else { b"NPDS" });
        put_u16(&mut b, h + 4, 0x10DE);
        put_u16(&mut b, h + 6, dev);
        put_u16(&mut b, h + 8, 0);
        put_u16(&mut b, h + 10, 24);
        put_u16(&mut b, h + 16, (size / 512) as u16);
        b[h + 20] = code;
        b[h + 21] = last;
        b[start + size - 16..start + size].fill(0xFF);
    }

    let bit = 128usize;
    b[bit..bit + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
    b[bit + 8] = 12;
    b[bit + 9] = 6;
    b[bit + 10] = if memory { 3 } else { 2 };
    let bsum = b[bit..bit + 11].iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
    b[bit + 11] = 0u8.wrapping_sub(bsum);
    b[bit + 12] = b'P';
    b[bit + 13] = 2;
    put_u16(&mut b, bit + 14, 252);
    put_u16(&mut b, bit + 16, 256);
    b[bit + 18] = b'C';
    b[bit + 19] = 2;
    put_u16(&mut b, bit + 20, 12);
    put_u16(&mut b, bit + 22, 600);
    b[700..700 + version.len()].copy_from_slice(version);

    let pointer = |at: usize| -> u32 { (if at < 2048 { at } else { at - 512 }) as u32 };
    let (power, vfe, profiles, clocks, rail, channels) =
        (5200usize, 3136usize, 6000usize, 7600usize, 1000usize, 8000usize);
    put_u32(&mut b, 256 + 0x2C, pointer(power));
    put_u32(&mut b, 256 + 0x68, pointer(rail));
    put_u32(&mut b, 256 + 0x20, pointer(vfe));
    put_u32(&mut b, 256 + 0xF4, pointer(profiles));
    put_u32(&mut b, 256 + 0x3C, pointer(channels));
    put_u32(&mut b, 608, pointer(clocks));

    if memory {
        install_memory_tables(&mut b, bit, pointer);
    }

    b[channels..channels + 6].copy_from_slice(&[0x20, 0x06, 0x1A, 0x20, 0x2E, 0x20]);
    b[channels + 6..channels + 14].copy_from_slice(&[0x02, 0xF5, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10]);

    b[power..power + 4].copy_from_slice(&[0x30, 0x34, 0x5B, 3]);
    b[power + 10] = 2;
    for i in 0..3 {
        let row = power + 0x34 + 0x5B * i;
        b[row] = 1;
        put_u32(&mut b, row + 2, 30000);
        put_u32(&mut b, row + 6, 70000);
        put_u32(&mut b, row + 10, 70000);
    }
    b[profiles..profiles + 10].copy_from_slice(&[0x10, 0x0A, 0x05, 0x04, 0x07, 0x08, 0x01, 0x10, 0x09, 0x08]);
    b[clocks..clocks + 9].copy_from_slice(&[0x40, 0x0D, 0x0F, 0x0A, 0x03, 0x01, 0x03, 0xE8, 0x03]);
    let usage = [1u8, 1, 1, 1, 1, 1, 0, 1, 1, 1];
    let ordering = [0x13u8, 0x24, 0x62, 0x35, 0x71, 0x46, 0xFF, 0x80, 0x08, 0x57];
    let types = [1u8, 1, 1, 2, 2, 1, 0, 1, 2, 2];
    for i in 0..10 {
        let row = clocks + 13 + 18 * i;
        let (first, last) = if i == 2 { (7u8, 11u8) } else { (i as u8, i as u8) };
        b[row] = usage[i];
        b[row + 1] = first;
        b[row + 2] = last;
        put_i16(&mut b, row + 3, -1000);
        put_i16(&mut b, row + 5, 3000);
        b[row + 7] = ordering[i];
        b[row + 8] = 0;
        b[row + 9] = 0xFF;
        b[row + 10] = 0xFF;
        b[row + 15] = types[i];
        b[row + 16] = first;
        b[row + 17] = last;
    }

    b[rail..rail + 5].copy_from_slice(&[0x20, 0x05, 0x1F, 0x01, 0x00]);
    b[rail + 9..rail + 12].copy_from_slice(&[2, 0xFF, 4]);
    b[rail + 16] = 3;
    b[vfe..vfe + 5].copy_from_slice(&[0x30, 0x0B, 0x19, 0x32, 0x19]);
    b[vfe + 5] = 8;
    b[vfe + 11] = 3;
    b[vfe + 20] = 1;
    let base = vfe + 11 + 25 * 50;
    for &(index, lo, hi, c0, c1, c2) in &[
        (2usize, 915000.0f32, 955000.0f32, 1440000.0f32, -5000.0f32, 0.0f32),
        (4usize, 1200000.0f32, 1200000.0f32, 1200000.0f32, 0.0f32, 0.0f32),
    ] {
        let eq = base + index * 25;
        b[eq..eq + 3].copy_from_slice(&[1, 0, 0xFF]);
        put_f32(&mut b, eq + 3, lo);
        put_f32(&mut b, eq + 7, hi);
        put_f32(&mut b, eq + 11, c0);
        put_f32(&mut b, eq + 15, c1);
        put_f32(&mut b, eq + 19, c2);
        b[eq + 23] = 2;
        b[eq + 24] = 0xFF;
    }
    let vmin = base + 3 * 25;
    b[vmin..vmin + 3].copy_from_slice(&[4, 0, 0xFF]);
    b[vmin + 23] = 2;
    b[vmin + 24] = 0xFF;

    for &(start, size, _, _, _, _) in &images {
        let sum = b[start..start + size - 1]
            .iter()
            .fold(0u8, |acc, &x| acc.wrapping_add(x));
        b[start + size - 1] = 0u8.wrapping_sub(sum);
    }

    output[prefix..prefix + chain_size].copy_from_slice(&b);
    output
}

/// Synthetic minimal GB20x ROM with optional object `0x89` and memory tables.
fn synthetic_blackwell_rom(with_profile_and_memory: bool) -> Vec<u8> {
    let legacy = 512usize;
    let efi = legacy + 2048;
    let meta = efi + 512;
    let extended = meta + 8192;
    let extended_size = 32768usize;
    let mut b = vec![0u8; extended + extended_size];

    let specs: [(usize, usize, [u8; 2], u8, u16, u8); 4] = [
        (legacy, 2048, [0x55, 0xAA], 0, 0x2B85, 0),
        (efi, 512, [0x55, 0xAA], 3, 0, 0x80),
        (meta, 8192, [0x55, 0xAA], 0xE0, 0x2B80, 0x80),
        (extended, extended_size, *b"VN", 0xE0, 0x2B80, 0x80),
    ];
    for &(start, size, sig, code, dev, last) in &specs {
        b[start..start + 2].copy_from_slice(&sig);
        let pcir_rel: u16 = if start == meta { 0x1800 } else { 32 };
        put_u16(&mut b, start + 24, pcir_rel);
        let h = start + pcir_rel as usize;
        b[h..h + 4].copy_from_slice(if start == extended { b"NPDS" } else { b"PCIR" });
        put_u16(&mut b, h + 4, if start == efi { 0 } else { 0x10DE });
        put_u16(&mut b, h + 6, dev);
        put_u16(&mut b, h + 8, 0);
        put_u16(&mut b, h + 10, 24);
        put_u16(&mut b, h + 16, (size / 512) as u16);
        b[h + 20] = code;
        b[h + 21] = last;
    }

    let bit = legacy + 128;
    b[bit..bit + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
    b[bit + 8] = 12;
    b[bit + 9] = 6;
    b[bit + 10] = if with_profile_and_memory { 3 } else { 2 };
    let bsum = b[bit..bit + 11].iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
    b[bit + 11] = 0u8.wrapping_sub(bsum);
    b[bit + 12] = b'P';
    b[bit + 13] = 2;
    put_u16(&mut b, bit + 14, 252);
    put_u16(&mut b, bit + 16, 256);
    b[bit + 18] = b'C';
    b[bit + 19] = 2;
    put_u16(&mut b, bit + 20, 16);
    put_u16(&mut b, bit + 22, 600);
    b[legacy + 700..legacy + 714].copy_from_slice(b"98.02.18.00.01");

    let pointer = |at: usize| -> u32 { (if at < efi { at - legacy } else { at - legacy - 512 }) as u32 };
    let (clocks, power, vfe, rail, profiles) = (11776usize, 12288usize, 16384usize, legacy + 1000, 14592usize);
    put_u32(&mut b, legacy + 256 + 0x2C, pointer(power));
    put_u32(&mut b, legacy + 256 + 0x68, pointer(rail));
    put_u32(&mut b, legacy + 256 + 0x20, pointer(vfe));
    put_u32(&mut b, legacy + 256 + 0xF4, pointer(profiles));
    put_u32(&mut b, legacy + 608, pointer(clocks));

    b[clocks..clocks + 6].copy_from_slice(&[0x50, 13, 15, 9, 3, 2]);
    let ranges: [(u8, u8, u16); 9] = [
        (13, 13, 0x43),
        (17, 17, 0x84),
        (8, 12, 0x182),
        (15, 15, 0xC5),
        (14, 14, 0x106),
        (16, 16, 0x147),
        (22, 26, 8),
        (0, 7, 0x200),
        (18, 21, 0x1C1),
    ];
    for (i, &(first, last, desc)) in ranges.iter().enumerate() {
        let row = clocks + 13 + 21 * i;
        b[row] = 2;
        b[row + 1] = first;
        b[row + 2] = last;
        put_i16(&mut b, row + 3, -1000);
        put_i16(&mut b, row + 5, 3000);
        put_u16(&mut b, row + 9, desc);
    }

    let directory = meta + 0x500;
    let mut objects: Vec<(u32, usize, usize)> = vec![
        (0xFB, 0, 32),
        (0xBE, meta + 0x1800, 24),
        (3, clocks, 512),
        (0x13, power, 4096),
        (0x14, vfe, 8192),
    ];

    if with_profile_and_memory {
        // BIT M token at legacy + 1200, size 0x29 (holds u16 config ptr at +3 and u32 memory object ptrs up to +0x25)
        b[bit + 24] = b'M';
        b[bit + 25] = 2;
        put_u16(&mut b, bit + 26, 0x29);
        put_u16(&mut b, bit + 28, 1200);
        put_u16(&mut b, legacy + 1203, 1300);

        // Config table in legacy (+1300)
        b[legacy + 1300..legacy + 1307].copy_from_slice(&[0x10, 0x07, 0x06, 0x02, 0x00, 0x00, 0x00]);
        b[legacy + 1307..legacy + 1309].copy_from_slice(&[0x0D, 0x10]); // strap 0, GDDR7 guess, Samsung, col 0
        b[legacy + 1313..legacy + 1315].copy_from_slice(&[0x1F, 0x00]); // unused

        // Bands (obj 0x0f) at 25000, timings (obj 0x10) at 25200, training obj (0x22) at 25400, profile obj (0x89) at 26000
        let bands_at = 25000usize;
        let timings_at = 25200usize;
        let training_at = 25400usize;
        let profile_at = 26000usize;

        put_u32(&mut b, legacy + 256 + 0x04, pointer(bands_at));
        b[bands_at..bands_at + 6].copy_from_slice(&[0x11, 0x06, 0x08, 0x02, 0x02, 0x01]);
        put_u16(&mut b, bands_at + 6, 5000);
        put_u16(&mut b, bands_at + 8, 15000);
        b[bands_at + 14] = 0; // col 0 -> timing 0
        b[bands_at + 16] = 0xFF;

        put_u32(&mut b, legacy + 256 + 0x08, pointer(timings_at));
        b[timings_at..timings_at + 6].copy_from_slice(&[0x20, 0x06, 0x10, 0x0C, 0x00, 0x01]);
        b[timings_at + 6..timings_at + 18].copy_from_slice(&MEMORY_TIMING);

        // BIT M+0x05 points to training object
        put_u32(&mut b, legacy + 1200 + 0x05, pointer(training_at));
        b[training_at..training_at + 32].copy_from_slice(&[0xAA; 32]);

        let (prof_bytes, _, _) = profile_object(0, true, true);
        b[profile_at..profile_at + prof_bytes.len()].copy_from_slice(&prof_bytes);

        objects.push((0x0F, bands_at, 6 + 12));
        objects.push((0x10, timings_at, 6 + 16));
        objects.push((0x22, training_at, 32));
        objects.push((0x89, profile_at, prof_bytes.len()));
    }

    let count = objects.len();
    let base = directory + 16 + count * 60;
    objects[0] = (0xFB, base, 32);
    put_u32(&mut b, directory, 3);
    put_u32(&mut b, directory + 4, 16);
    put_u32(&mut b, directory + 8, count as u32);
    put_u32(&mut b, directory + 12, 0x2B85);
    for (i, &(oid, at, size)) in objects.iter().enumerate() {
        let h = directory + 16 + 60 * i;
        put_u32(&mut b, h, oid);
        put_u32(&mut b, h + 4, (at - base) as u32);
        put_u32(&mut b, h + 8, size as u32);
        let digest = sha384_bytes(&b[at..at + size]);
        b[h + 12..h + 60].copy_from_slice(&digest);
    }
    let dir_digest = sha384_bytes(&b[directory..base]);
    b[meta + 0x209..meta + 0x239].copy_from_slice(&dir_digest);

    for &(start, end) in &[
        (legacy, efi),
        (efi, meta),
        (meta, extended),
        (extended, extended + extended_size),
    ] {
        let sum = b[start..end - 1].iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
        b[end - 1] = 0u8.wrapping_sub(sum);
    }
    b
}

// ============================================================================
// MemoryTableTests (ported from tests/test_memory.py)
// ============================================================================

#[test]
fn test_configurations_name_the_column_vendor_and_only_type_9() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let items = report["configurations"]["items"].as_array().unwrap();
    let summary: Vec<_> = items
        .iter()
        .map(|i| {
            (
                i["strap"].as_u64().unwrap(),
                i["column"].as_u64().unwrap(),
                i["vendor"].as_str(),
                i["vendor_code"].as_str().unwrap(),
                i["type_code"].as_str().unwrap(),
                i["type"].as_str(),
                i["type_guess"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (0, 0, Some("Samsung"), "0x1", "0x9", Some("GDDR6"), None),
            (1, 1, Some("SK hynix"), "0x6", "0xa", None, Some("GDDR6X")),
            (2, 1, Some("Micron"), "0xf", "0xd", None, Some("GDDR7")),
            (5, 3, None, "0x2", "0x3", None, None),
        ]
    );
    assert!(report["strap_note"].as_str().unwrap().contains("board"));
}

#[test]
fn test_bands_index_timings_by_column_not_strap() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let bands = &report["bands"];
    assert_eq!(bands["columns"], json!([0, 1, 3]));
    let band_items = bands["items"].as_array().unwrap();
    let summary: Vec<_> = band_items
        .iter()
        .map(|b| {
            (
                b["min_mhz"].as_u64().unwrap(),
                b["max_mhz"].as_u64().unwrap(),
                b["timing_index"].clone(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (0, 540, json!({"0": 0, "1": 2, "3": null})),
            (541, 5000, json!({"0": 2, "1": 3, "3": null})),
            (5001, 16383, json!({"0": 1, "1": 4, "3": null})),
        ]
    );
    assert!(bands["stock_points"].is_null());
    assert!(bands.get("stock_points_reason").is_some());
    let first = &band_items[0];
    assert_eq!(bands["column_count"], json!(4));
    assert_eq!(first["raw"], json!("00001c0200000000"));
    assert_eq!(first["sub_entries"], json!({"0": "0000", "1": "0200", "3": "ff00"}));
    assert!(bands.get("outside_table").is_none());
}

#[test]
fn test_placeholder_bands_and_columns_outside_the_table() {
    let blob = synthetic_ada_rom(true);
    let base_report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let mut changed = blob.clone();
    let bands_off = parse_hex_offset(base_report["bands"]["offset"].as_str().unwrap()) + 6;
    changed[bands_off + 32..bands_off + 36].fill(0); // band 2 -> 0-0 MHz
    let cfg_off = parse_hex_offset(base_report["configurations"]["offset"].as_str().unwrap());
    changed[cfg_off + 7 + 6 * 3 + 1] = 0x25; // strap 5 -> column 5

    let report = memory_report(&from_bytes(&changed, "changed.rom"), false);
    assert_eq!(report["bands"]["columns"], json!([0, 1]));
    assert_eq!(report["bands"]["outside_table"], json!([5]));
    assert_eq!(report["bands"]["items"][2]["timing_index"], json!({"0": 1, "1": 4}));
    let timing_indices: Vec<u64> = report["timings"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["index"].as_u64().unwrap())
        .collect();
    assert_eq!(timing_indices, vec![0, 2, 3]);

    changed[bands_off + 32] = 1; // band 2 -> 1-0 MHz, still unused
    let result = compare(&report, &memory_report(&from_bytes(&changed, "other.rom"), false));
    assert_eq!(result["sections"]["bands"]["status"], json!("identical"));
}

#[test]
fn test_timing_entries_decode_controller_cycles_with_raw_bytes() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let timings = &report["timings"];
    assert_eq!(timings["unit"], json!("controller cycles"));
    assert_eq!(timings["entry_size"], json!(16));
    assert_eq!(timings["count"], json!(5));
    assert_eq!(
        timings["confidence"],
        json!({
            "tRC": "inferred",
            "tRAS": "inferred",
            "tRP": "inferred",
            "tRFC": "probable",
            "CL": "tentative",
            "tWR": "tentative",
        })
    );
    let entries: BTreeMap<u64, &Value> = timings["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["index"].as_u64().unwrap(), t))
        .collect();
    let keys: Vec<u64> = entries.keys().copied().collect();
    assert_eq!(keys, vec![0, 1, 2, 3, 4]);
    assert_eq!(
        entries[&1]["decoded"],
        json!({"tRC": 79, "tRAS": 53, "tRP": 26, "tRFC": 253, "CL": 35, "tWR": 42})
    );
    let raw_hex = entries[&1]["raw"].as_str().unwrap();
    assert_eq!(hex_decode(raw_hex).len(), 16);
    assert!(raw_hex.starts_with("4ffd6a1aa3056879000f2acc"));
    assert!(entries[&1]["decoded"].get("WL").is_none());
    for entry in entries.values() {
        assert!(!serde_json::to_string(entry).unwrap().contains("ns"));
    }
}

#[test]
fn test_tables_are_hashed_and_the_profile_belongs_to_gb20x() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let tables = report["tables"].as_array().unwrap();
    let names: Vec<&str> = tables.iter().map(|t| t["table"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["memory configurations", "memory clock bands", "timings"]);
    for table in tables {
        let at = parse_hex_offset(table["offset"].as_str().unwrap());
        let size = table["size"].as_u64().unwrap() as usize;
        assert_eq!(table["sha256"].as_str().unwrap(), sha256_hex(&blob[at..at + size]));
    }
    assert_eq!(report["board_profile"]["status"], json!("not-applicable"));
}

#[test]
fn test_report_is_read_only_and_matches_backend_entrypoint() {
    let blob = synthetic_ada_rom(true);
    let image = from_bytes(&blob, "memory.rom");
    let before_meta = metadata(&image);
    let report_image = memory_report(&image, true);
    assert_eq!(image.blob(), blob.as_slice());
    assert_eq!(metadata(&image), before_meta);

    let parsed = backend(&image, true).unwrap();
    let report_backend = memory_report_from_backend(&parsed, true);
    assert_eq!(report_image, report_backend);
}

#[test]
fn test_missing_or_damaged_tables_report_a_status_never_an_exception() {
    let plain = memory_report(&from_bytes(synthetic_ada_rom(false), "plain.rom"), false);
    assert_eq!(plain["status"], json!("recognized"));
    for section in ["configurations", "bands", "timings"] {
        assert_eq!(plain[section]["status"], json!("unrecognized"));
        assert!(!plain[section]["reason"].as_str().unwrap().is_empty());
    }

    let blackwell = memory_report(&from_bytes(synthetic_blackwell_rom(false), "gb.rom"), true);
    assert_eq!(
        blackwell["board_profile"],
        json!({"status": "unrecognized", "reason": "no object 0x89"})
    );

    let non_rom = memory_report(&from_bytes(b"not a rom", "x.rom"), false);
    assert_eq!(non_rom["status"], json!("unrecognized"));

    let blob = synthetic_ada_rom(true);
    let base_report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let cfg_at = parse_hex_offset(base_report["configurations"]["offset"].as_str().unwrap());
    let tim_at = parse_hex_offset(base_report["timings"]["offset"].as_str().unwrap());
    for (offset, value) in [(cfg_at, 0x11u8), (tim_at, 0x21), (tim_at + 2, 4)] {
        let mut damaged = blob.clone();
        damaged[offset] = value;
        let report = memory_report(&from_bytes(&damaged, "damaged.rom"), false);
        let statuses: BTreeSet<&str> = ["configurations", "timings"]
            .into_iter()
            .map(|s| report[s]["status"].as_str().unwrap())
            .collect();
        assert!(statuses.contains("unrecognized"));
    }
}

#[test]
fn test_compare_reports_identical_or_differs_per_section() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let same = compare(&report, &memory_report(&from_bytes(&blob, "copy.rom"), true));
    let same_statuses: BTreeMap<&str, &str> = same["sections"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.as_str(), v["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        same_statuses,
        BTreeMap::from([
            ("bands", "identical"),
            ("board_profile", "not-applicable"),
            ("configurations", "identical"),
            ("tables", "identical"),
            ("timings", "identical"),
        ])
    );

    let mut changed = blob.clone();
    let t1_off = parse_hex_offset(report["timings"]["items"][1]["offset"].as_str().unwrap());
    changed[t1_off] = changed[t1_off].wrapping_add(1); // tRC of entry 1
    let result = compare(&report, &memory_report(&from_bytes(&changed, "changed.rom"), true));
    assert_eq!(
        result["sections"]["timings"],
        json!({"status": "differs", "count": 1, "keys": [1], "fields": ["tRC"]})
    );
    assert_eq!(
        result["sections"]["tables"],
        json!({"status": "differs", "count": 1, "keys": ["timings"]})
    );
    assert_eq!(result["sections"]["configurations"]["status"], json!("identical"));
    assert!(!serde_json::to_string(&result).unwrap().contains("better"));

    let plain = compare(
        &report,
        &memory_report(&from_bytes(synthetic_ada_rom(false), "plain.rom"), false),
    );
    assert_eq!(plain["sections"]["timings"]["status"], json!("unavailable"));
}

#[test]
fn test_compare_bands_by_their_bytes_in_use() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let bands = parse_hex_offset(report["bands"]["offset"].as_str().unwrap()) + 6;
    let cases: [(usize, &str, Value, Value); 3] = [
        (bands + 5, "differs", json!([0]), json!(["memory clock bands"])),
        (bands + 8 + 1, "differs", json!([0]), json!(["memory clock bands"])),
        (bands + 8 + 2 * 2, "identical", json!([]), json!(["memory clock bands"])),
    ];
    for (at, exp_status, exp_keys, exp_tables) in cases {
        let mut changed = blob.clone();
        changed[at] ^= 0x40;
        let sections = &compare(&report, &memory_report(&from_bytes(&changed, "changed.rom"), false))["sections"];
        assert_eq!(sections["bands"]["status"], json!(exp_status));
        assert_eq!(sections["bands"]["keys"], exp_keys);
        assert_eq!(sections["tables"]["keys"], exp_tables);
    }
}

#[test]
fn test_compare_tables_owned_by_an_object_and_tables_without_one() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let mut other = report.clone();
    for table in other["tables"].as_array_mut().unwrap() {
        table["object"] = json!("0x0f");
    }
    let result = &compare(&report, &other)["sections"]["tables"];
    assert_eq!(result["status"], json!("differs"));
    assert_eq!(result["count"], json!(6));
    assert!(result["keys"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k == &json!("timings (0x0f)")));
}

#[test]
fn test_compare_with_a_blackwell_profile_is_not_applicable() {
    let blob = synthetic_ada_rom(true);
    let report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let mut other = report.clone();
    other["board_profile"] = board_profile(&profile_object(0, true, true).0, 0, false);
    assert_eq!(other["board_profile"]["status"], json!("recognized"));
    assert_eq!(
        compare(&report, &other)["sections"]["board_profile"],
        json!({"status": "not-applicable"})
    );
    assert_eq!(
        compare(&other, &report)["sections"]["board_profile"],
        json!({"status": "not-applicable"})
    );
}

// ============================================================================
// BoardProfileTests (ported from tests/test_memory.py)
// ============================================================================

#[test]
fn test_field_split_covers_the_paired_part_of_a_record() {
    let sum: usize = PROFILE_FIELDS.iter().sum();
    assert_eq!(2 * sum, PROFILE_LISTS);
    assert_eq!(PROFILE_FIELDS.len(), 267);
    const { assert!(PROFILE_LISTS < PROFILE_RECORD) };
}

#[test]
fn test_recognized_profile_reports_tag_fingerprint_and_raw_columns() {
    for shift in [0usize, 0x408, 0x578] {
        let (data, header, b1) = profile_object(shift, true, true);
        let profile = board_profile(&data, 0x1000, false);
        assert_eq!(profile["status"], json!("recognized"));
        assert_eq!(profile["tag"], json!(["0x0029", "0x0003"]));
        assert_eq!(profile["layout_shift"], json!(format!("{shift:#x}")));
        assert_eq!(profile["offset"], json!(format!("{:#x}", 0x1000 + header)));

        let raw_profile = board_profile(&data, 0, true);
        let mut column0 = Vec::new();
        for f in raw_profile["fields"].as_array().unwrap() {
            column0.extend_from_slice(&hex_decode(f["B1/0"].as_str().unwrap()));
        }
        let mut fp_input = Vec::new();
        fp_input.extend_from_slice(&data[header..b1]);
        fp_input.extend_from_slice(&column0);
        assert_eq!(profile["fingerprint"].as_str().unwrap(), &sha256_hex(&fp_input)[..16]);
        assert!(profile.get("fields").is_none());
    }

    let (data, _header, b1) = profile_object(0, true, true);
    let raw = board_profile(&data, 0, true);
    let first = &raw["fields"][0];
    assert_eq!(first["offset"], json!("0x000"));
    assert_eq!(first["size"], json!(1));
    assert_eq!(first["B1/0"], json!("00"));
    assert_eq!(first["B1/1"], json!("01"));
    assert_eq!(first["B2/0"], json!(format!("{:02x}", PROFILE_RECORD % 251)));
    assert_eq!(raw["fields"].as_array().unwrap().len(), PROFILE_FIELDS.len());
    assert_eq!(
        raw["records"],
        json!({"B1": format!("{b1:#x}"), "B2": format!("{:#x}", b1 + PROFILE_RECORD)})
    );
    assert_eq!(
        hex_decode(raw["index_lists"]["B1"].as_str().unwrap()).len(),
        PROFILE_RECORD - PROFILE_LISTS
    );
    assert_eq!(
        raw["arrays"]["values"],
        json!([[1000, 1000, 1000, 216], [300, 300, 300, 0]])
    );
    assert_eq!(raw["flags"]["values"], json!([1, 0]));

    let bare = board_profile(&profile_object(0, false, false).0, 0, true);
    assert_eq!(bare["status"], json!("recognized"));
    assert_eq!(bare["arrays"]["status"], json!("unrecognized"));
    assert_eq!(bare["flags"]["status"], json!("unrecognized"));
}

#[test]
fn test_any_gate_failure_is_unrecognized() {
    let (data, header, b1) = profile_object(0, true, true);
    let group = header - 0x8B0;

    let mut corrupted = data.clone();
    corrupted[group..group + 4].copy_from_slice(&[0x12, 0x12, 0x98, 0x99]);

    let mut repeated = data.clone();
    repeated[0x100..0x104].copy_from_slice(&[0x95, 0x28, 0x94, 0x28]);

    let mut other_dist = Vec::new();
    other_dist.extend_from_slice(&data[..header]);
    other_dist.extend_from_slice(&[0, 0, 0, 0]);
    other_dist.extend_from_slice(&data[header..header + 4]);
    other_dist.extend_from_slice(&data[header + 8..]);

    let unreviewed_pos = profile_object(0x10, true, true).0;
    let truncated = data[..b1 + PROFILE_RECORD].to_vec();
    let empty = Vec::new();

    for (name, damaged) in [
        ("corrupted signature", corrupted),
        ("repeated signature", repeated),
        ("other distance", other_dist),
        ("unreviewed position", unreviewed_pos),
        ("truncated", truncated),
        ("empty", empty),
    ] {
        let profile = board_profile(&damaged, 0, true);
        assert_eq!(profile["status"], json!("unrecognized"), "case {name}");
        assert!(!profile["reason"].as_str().unwrap().is_empty(), "case {name}");
    }
}

#[test]
fn test_compare_counts_differing_fields_without_ranking_them() {
    let (data, _header, b1) = profile_object(0, true, true);
    let base = json!({"status": "recognized", "tables": [], "board_profile": board_profile(&data, 0, true)});
    let mut changed = data.clone();
    changed[b1 + 4] ^= 0xFF; // field 2 (u16 at +4), column 0 of B1
    changed[b1 + PROFILE_RECORD + 1] ^= 1; // field 0 (u8 at +0), column 1 of B2
    let other = json!({"status": "recognized", "tables": [], "board_profile": board_profile(&changed, 0, true)});

    let result = &compare(&base, &other)["sections"]["board_profile"];
    assert_eq!(result["status"], json!("differs"));
    assert_eq!(result["fields"], json!(2));
    assert_eq!(result["meaning"], json!("unknown"));
    assert_eq!(
        result["configurations"],
        json!({"B1/0": 1, "B1/1": 0, "B2/0": 0, "B2/1": 1})
    );
    assert_eq!(result["fingerprint"], json!("differs"));
    assert_eq!(result["tag"], json!("identical"));
    assert_eq!(
        compare(&base, &base)["sections"]["board_profile"]["status"],
        json!("identical")
    );
    let col_set: BTreeSet<&str> = PROFILE_COLUMNS.into_iter().collect();
    assert_eq!(col_set, BTreeSet::from(["B1/0", "B1/1", "B2/0", "B2/1"]));
}

#[test]
fn test_compare_covers_every_reported_profile_byte_without_raw() {
    let (data, header, b1) = profile_object(0, true, true);
    let group = header - 0x8B0;

    let section = |left: &[u8], right: &[u8], raw: bool| -> Value {
        let a = json!({"status": "recognized", "tables": [], "board_profile": board_profile(left, 0, raw)});
        let b = json!({"status": "recognized", "tables": [], "board_profile": board_profile(right, 0, raw)});
        compare(&a, &b)["sections"]["board_profile"].clone()
    };

    let mut changed = data.clone();
    changed[group - 0x110] ^= 1; // first array value only
    let mut b2 = data.clone();
    b2[b1 + PROFILE_RECORD + 0x500] ^= 1; // B2 index lists only
    let no_flags = profile_object(0, true, false).0;

    for (name, other) in [
        ("arrays", &changed),
        ("index lists", &b2),
        ("one-sided flags", &no_flags),
    ] {
        assert_eq!(section(&data, other, false)["status"], json!("differs"), "case {name}");
        assert_eq!(section(&data, other, true)["status"], json!("differs"), "case {name}");
    }
    assert_eq!(section(&data, &changed, true)["arrays"], json!("differs"));
    assert_eq!(section(&data, &b2, true)["index_lists"], json!("differs"));
    assert_eq!(section(&data, &no_flags, true)["flags"], json!("unavailable"));
    assert_eq!(section(&data, &data, false)["status"], json!("identical"));
}

// ============================================================================
// Additional Rust unit coverage (GB20x memory objects + helpers + constants)
// ============================================================================

#[test]
fn test_blackwell_synthetic_with_profile_and_memory_objects() {
    let blob = synthetic_blackwell_rom(true);
    let report = memory_report(&from_bytes(&blob, "gb20x.rom"), true);
    assert_eq!(report["status"], json!("recognized"));
    assert_eq!(report["family"], json!("blackwell-gb20x"));
    assert_eq!(report["configurations"]["status"], json!("recognized"));
    assert_eq!(report["bands"]["status"], json!("recognized"));
    assert_eq!(report["timings"]["status"], json!("recognized"));
    assert_eq!(report["board_profile"]["status"], json!("recognized"));
    assert_eq!(report["board_profile"]["object"], json!("0x89"));
    assert_eq!(report["board_profile"]["layout_shift"], json!("0x0"));

    let tables: BTreeMap<&str, Option<&str>> = report["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["table"].as_str().unwrap(), t["object"].as_str()))
        .collect();
    assert_eq!(tables["memory configurations"], None);
    assert_eq!(tables["memory clock bands"], Some("0x0f"));
    assert_eq!(tables["timings"], Some("0x10"));
    assert_eq!(tables["training"], Some("0x22"));
}

#[test]
fn test_helpers_and_constants() {
    assert_eq!(VENDORS, &[(1, "Samsung"), (6, "SK hynix"), (0x0F, "Micron")]);
    assert_eq!(TYPES, &[(9, "GDDR6")]);
    assert_eq!(TYPE_GUESSES, &[(0x0A, "GDDR6X"), (0x0D, "GDDR7")]);
    assert_eq!(TIMING_FIELDS.len(), 6);
    assert_eq!(UNIT, "controller cycles");
    assert!(STRAP_NOTE.contains("strap"));
    assert_eq!(MEMORY_OBJECTS.len(), 6);
    assert_eq!(PROFILE_OBJECT, 0x89);
    assert_eq!(PROFILE_SIGNATURES[0], [0x12, 0x12, 0x98, 0x98]);
    assert_eq!(PROFILE_SIGNATURES[1], [0x95, 0x28, 0x94, 0x28]);
    assert_eq!(PROFILE_DISTANCE, 0x8B0);
    assert_eq!(PROFILE_GROUP, 0x6E0);
    assert_eq!(PROFILE_SHIFTS, [0, 0x408, 0x578]);
    assert_eq!(PROFILE_HEADER, 0x3A);
    assert_eq!(PROFILE_RECORD, 0x716);
    assert_eq!(ARRAYS_MARKER, [0x21, 0x43, 0x34, 0x12]);
    assert_eq!(ARRAYS_AT, 0x110);
    assert_eq!(FLAGS_BEFORE, [0x23, 0x61, 0x81, 0x29]);
    assert_eq!(FLAGS_AFTER, [0x28, 0x22, 0x29]);

    assert_eq!(
        unrecognized("oops"),
        json!({"status": "unrecognized", "reason": "oops"})
    );
    assert!(!in_use(&json!({"max_mhz": 0})));
    assert!(in_use(&json!({"max_mhz": 540})));
    assert_eq!(
        table_key(&json!({"table": "memory clock bands", "object": "0x0f"})),
        "memory clock bands (0x0f)"
    );
    assert_eq!(
        table_key(&json!({"table": "memory clock bands", "object": null})),
        "memory clock bands"
    );

    let bad = memory_report(&from_bytes(b"bad", "bad.rom"), false);
    let cmp = compare(&bad, &bad);
    assert_eq!(
        cmp["sections"]["tables"],
        json!({"status": "unavailable", "reason": "image not recognized"})
    );
}

#[test]
fn test_edge_cases_timing_outside_table_fallback_columns_and_mixed_raw_compare() {
    // 1. Timing index >= timing table count goes into timings.outside_table.
    let blob = synthetic_ada_rom(true);
    let base_report = memory_report(&from_bytes(&blob, "memory.rom"), true);
    let mut out_idx = blob.clone();
    let bands_off = parse_hex_offset(base_report["bands"]["offset"].as_str().unwrap()) + 6;
    out_idx[bands_off + 8] = 9; // band 0, column 0 -> timing index 9 (table has count 5)
    let rep_out = memory_report(&from_bytes(&out_idx, "out.rom"), false);
    assert_eq!(rep_out["timings"]["outside_table"], json!([9]));

    // 2. When configurations are unrecognized, bands falls back to all columns 0..column_count.
    let mut bad_cfg = blob.clone();
    let cfg_off = parse_hex_offset(base_report["configurations"]["offset"].as_str().unwrap());
    bad_cfg[cfg_off] = 0x11;
    let rep_fallback = memory_report(&from_bytes(&bad_cfg, "fallback.rom"), false);
    assert_eq!(rep_fallback["configurations"]["status"], json!("unrecognized"));
    assert_eq!(rep_fallback["bands"]["status"], json!("recognized"));
    assert_eq!(rep_fallback["bands"]["columns"], json!([0, 1, 2, 3]));

    // 3. Mixed raw=false vs raw=true board profile comparison leaves fields as null without configurations.
    let (prof, _, _) = profile_object(0, true, true);
    let a = json!({"status": "recognized", "tables": [], "board_profile": board_profile(&prof, 0, false)});
    let b = json!({"status": "recognized", "tables": [], "board_profile": board_profile(&prof, 0, true)});
    let mixed = compare(&a, &b);
    assert_eq!(mixed["sections"]["board_profile"]["status"], json!("identical"));
    assert!(mixed["sections"]["board_profile"]["fields"].is_null());
    assert!(mixed["sections"]["board_profile"].get("configurations").is_none());
}
