use serde_json::json;
use std::collections::BTreeMap;
use vbios_core::errors::{format_error, FormatError, VbiosError};
use vbios_core::families::{
    architecture, device_entry, editor_only_entry, expected_bios_prefix, family_of, is_ga100, lookup_device,
    product_name, ArchitectureReport, Family, DEVICES, EDITOR_ONLY, GA100_DEVICE_IDS, SOURCE,
};
use vbios_core::rom::image::{
    backend, extract_bios_versions, from_bytes, hex_encode, load, metadata, sha256_hex, sha384_bytes, BiosImage,
};
use vbios_core::rom::structure::{
    dram_points, fan_curve, gpc_curve_slot, image_chains, npde, parse_bit, quadratic_span, read_bytes,
    read_bytes_bounded, read_f32, read_i16, read_i32, read_i8, read_u16, read_u16_in, read_u32, read_u32_in, read_u8,
    scan_images, vfe_clamp_state, vfe_constant_mhz, vfe_free_slot, vfe_hook_equation, vfe_range, vfe_range_with,
    vfe_reference_counts, vfe_referrers, vfe_tree, BitToken, ImageEntry, VfeClampState, VfeLinkKind, DRAM_POINT_FLAGS,
    DRAM_POINT_OFFSET_BIT, GPC_CURVE_OFFSET_LIMIT, VFE_CRITERION_EQUATION, VFE_FREE_VARIABLE, VFE_HOOK_BODY,
    VFE_HOOK_LIMIT_UV, VFE_HOOK_VARIABLE, VFE_RESIDUE, VFE_UNCLAMPED,
};

// ---------------------------------------------------------------------------
// Helpers for building synthetic binary structures
// ---------------------------------------------------------------------------

fn write_u16(buf: &mut [u8], at: usize, val: u16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn write_f32(buf: &mut [u8], at: usize, val: f32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

#[allow(clippy::too_many_arguments)]
fn write_image_header(
    buf: &mut [u8],
    start: usize,
    size: usize,
    is_pcir: bool,
    vendor: u16,
    device: u16,
    code_type: u8,
    last: bool,
) {
    buf[start..start + 2].copy_from_slice(if is_pcir { b"\x55\xAA" } else { b"VN" });
    write_u16(buf, start + 0x18, 0x20);
    let h = start + 0x20;
    buf[h..h + 4].copy_from_slice(if is_pcir { b"PCIR" } else { b"NPDS" });
    write_u16(buf, h + 4, vendor);
    write_u16(buf, h + 6, device);
    write_u16(buf, h + 8, 0);
    write_u16(buf, h + 10, 0x18);
    write_u16(buf, h + 0x10, (size / 512) as u16);
    buf[h + 0x14] = code_type;
    buf[h + 0x15] = if last { 0x80 } else { 0x00 };
}

#[allow(clippy::too_many_arguments)]
fn make_vfe_eq(
    size: usize,
    width: usize,
    kind: u8,
    var: u8,
    next: usize,
    lo: f32,
    hi: f32,
    c0: f32,
    c1: f32,
    c2: f32,
    out_byte: u8,
) -> Vec<u8> {
    let mut e = vec![0u8; size];
    e[0] = kind;
    e[1] = var;
    e[2] = (next & 0xFF) as u8;
    write_f32(&mut e, 3, lo);
    write_f32(&mut e, 7, hi);
    write_f32(&mut e, 11, c0);
    write_f32(&mut e, 15, c1);
    write_f32(&mut e, 19, c2);
    e[23] = out_byte;
    if width == 2 {
        e[24] = ((next >> 8) & 0xFF) as u8;
    }
    e
}

// ---------------------------------------------------------------------------
// Errors tests
// ---------------------------------------------------------------------------

#[test]
fn errors_to_dict_and_format_conversion() {
    let err = VbiosError::new("OUT_OF_BOUNDS", "power_max_w exceeds bounds");
    assert_eq!(err.to_string(), "power_max_w exceeds bounds");
    assert!(!err.is_format_error());
    assert_eq!(
        err.to_dict(),
        json!({
            "schema_version": 1,
            "error": {
                "code": "OUT_OF_BOUNDS",
                "message": "power_max_w exceeds bounds",
                "details": {}
            }
        })
    );

    let ferr = FormatError::with_details("bad table", json!({"offset": 64}));
    assert_eq!(ferr.code(), "UNSUPPORTED_FORMAT");
    assert_eq!(ferr.to_string(), "bad table");
    let verr: VbiosError = ferr.clone().into();
    assert!(verr.is_format_error());
    assert_eq!(verr.code, "UNSUPPORTED_FORMAT");
    assert_eq!(verr.to_dict(), ferr.to_dict());
    assert_eq!(
        verr.to_dict(),
        json!({
            "schema_version": 1,
            "error": {
                "code": "UNSUPPORTED_FORMAT",
                "message": "bad table",
                "details": {"offset": 64}
            }
        })
    );

    let helper = format_error("quick format error");
    assert!(helper.is_format_error());
    assert_eq!(helper.details, json!({}));

    let inv = VbiosError::invalid_image("bad bytes");
    assert_eq!(inv.code, "INVALID_IMAGE");
    assert!(!inv.is_format_error());

    let io_err = VbiosError::io("missing file");
    assert_eq!(io_err.code, "IO_ERROR");
}

// ---------------------------------------------------------------------------
// Families tests
// ---------------------------------------------------------------------------

#[test]
fn families_inventory_invariants_and_counts() {
    assert_eq!(DEVICES.len(), 291);
    assert_eq!(EDITOR_ONLY.len(), 1);
    assert_eq!(GA100_DEVICE_IDS.len(), 10);

    // Strictly sorted by device_id with no duplicates.
    for pair in DEVICES.windows(2) {
        assert!(pair[0].device_id < pair[1].device_id);
    }
    for pair in GA100_DEVICE_IDS.windows(2) {
        assert!(pair[0] < pair[1]);
    }

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in DEVICES {
        *counts.entry(entry.family.as_str()).or_default() += 1;
    }
    assert_eq!(counts.get("ampere"), Some(&95));
    assert_eq!(counts.get("turing"), Some(&81));
    assert_eq!(counts.get("ada"), Some(&51));
    assert_eq!(counts.get("blackwell-gb20x"), Some(&43));
    assert_eq!(counts.get("excluded"), Some(&21));

    for &ga100 in GA100_DEVICE_IDS {
        assert!(is_ga100(ga100));
        assert_eq!(family_of(ga100, false), Family::Ampere);
        assert_eq!(expected_bios_prefix(ga100, false), Some("92."));
    }
}

#[test]
fn families_architecture_and_editor_only() {
    // Blackwell RTX 5090
    let r = architecture(0x2B85, &["98.02.2E.00.01"], false);
    assert_eq!(r.family, Family::BlackwellGb20x);
    assert_eq!(r.product, "NVIDIA GeForce RTX 5090");
    assert!(r.in_scope);
    assert!(r.bios_family_consistent);
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        json!({
            "family": "blackwell-gb20x",
            "product": "NVIDIA GeForce RTX 5090",
            "in_scope": true,
            "bios_family_consistent": true,
            "evidence": [
                {"source": SOURCE, "kind": "explicit-pci-id", "device": "2b85"},
                {"kind": "bios-version-family", "versions": ["98.02.2E.00.01"], "expected_prefix": "98."}
            ],
            "reason": "PCI ID identified; table recognition required independently"
        })
    );

    // Mismatched version prefix
    let bad = architecture(0x2B85, &["95.02.3C.40.EA"], true);
    assert!(bad.in_scope);
    assert!(!bad.bios_family_consistent);

    // Empty versions -> not consistent
    let empty = architecture(0x2684, &[] as &[&str], true);
    assert!(empty.in_scope);
    assert!(!empty.bios_family_consistent);

    // GA100 expects 92., NOT 94.
    assert!(architecture(0x20B0, &["92.00.36.00.01"], true).bios_family_consistent);
    assert!(!architecture(0x20B0, &["94.00.36.00.01"], true).bios_family_consistent);

    // EDITOR_ONLY 0x2501
    assert!(device_entry(0x2501).is_none());
    assert!(editor_only_entry(0x2501).is_some());
    assert_eq!(lookup_device(0x2501, false), None);
    assert_eq!(
        lookup_device(0x2501, true),
        Some((Family::Ampere, "NVIDIA GeForce RTX 3060"))
    );
    assert_eq!(product_name(0x2501, false), "unknown PCI device");
    assert_eq!(product_name(0x2501, true), "NVIDIA GeForce RTX 3060");

    let non_editor = architecture(0x2501, &["94.06.14.00.01"], false);
    assert_eq!(non_editor.family, Family::Unknown);
    assert!(!non_editor.in_scope);
    assert!(!non_editor.bios_family_consistent);

    let editor = architecture(0x2501, &["94.06.14.00.01"], true);
    assert_eq!(editor.family, Family::Ampere);
    assert!(editor.in_scope);
    assert!(editor.bios_family_consistent);
    assert_eq!(
        serde_json::to_value(&editor).unwrap()["evidence"][0],
        json!({
            "source": "pci.ids: 10de:2501 GA106 [GeForce RTX 3060] (PG190 SKU 50, BIOS 94.06)",
            "kind": "pci-ids-entry",
            "device": "2501",
            "scope": "offline editor only"
        })
    );

    // Excluded device (H100)
    let h100 = architecture(0x2330, &["96.00.74.00.01"], true);
    assert_eq!(h100.family, Family::Excluded);
    assert!(!h100.in_scope);
    assert!(!h100.bios_family_consistent);
    assert_eq!(h100.reason, "architecture excluded or unknown");
    assert_eq!(
        serde_json::to_value(&h100).unwrap()["evidence"][1]["expected_prefix"],
        json!(null)
    );

    // Ambiguous/missing helper
    let amb = ArchitectureReport::ambiguous_or_missing();
    assert_eq!(
        serde_json::to_value(&amb).unwrap(),
        json!({
            "family": "unknown",
            "product": "ambiguous or missing PCI identity",
            "in_scope": false,
            "bios_family_consistent": false,
            "evidence": [],
            "reason": "requires a unique NVIDIA legacy PCI identity"
        })
    );
}

// ---------------------------------------------------------------------------
// Structure tests: constants & bounded readers
// ---------------------------------------------------------------------------

#[test]
fn structure_constants_and_readers() {
    assert_eq!(VFE_RESIDUE, 1e-6);
    assert_eq!(VFE_CRITERION_EQUATION, 0x10);
    assert_eq!(VFE_UNCLAMPED, [0xFF, 0xFF, 0x7F, 0xFF, 0xFF, 0xFF, 0x7F, 0x7F]);
    assert_eq!(DRAM_POINT_OFFSET_BIT, 0x10);
    assert_eq!(DRAM_POINT_FLAGS, [0x03, 0x13]);
    assert_eq!(GPC_CURVE_OFFSET_LIMIT, 500);
    assert_eq!(VFE_HOOK_LIMIT_UV, 1_250_000);
    assert_eq!(VFE_HOOK_VARIABLE.len(), 29);
    assert_eq!(VFE_FREE_VARIABLE.len(), 29);
    assert_eq!(VFE_HOOK_VARIABLE[0], 0x09);
    assert_eq!(VFE_FREE_VARIABLE[0], 0x00);

    // Check VFE_HOOK_BODY exact floats
    let mut expected_body = Vec::new();
    for v in [-1_250_000.0f32, 1_250_000.0f32, 0.0, 1.0, 0.0] {
        expected_body.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(VFE_HOOK_BODY.as_slice(), expected_body.as_slice());

    // Free slot & constant MHz & hook equation
    let free24 = vfe_free_slot(24);
    assert_eq!(free24.len(), 24);
    assert_eq!(&free24[..3], &[0, 0xFF, 0xFF]);
    assert_eq!(free24[23], 0);
    let free25 = vfe_free_slot(25);
    assert_eq!(free25.len(), 25);
    assert_eq!(&free25[23..25], &[0, 0xFF]);

    let c25 = vfe_constant_mhz(25, 7, 150.0);
    assert_eq!(c25.len(), 25);
    assert_eq!(&c25[..3], &[1, 7, 0xFF]);
    assert_eq!(read_f32(&c25, 3).unwrap(), 150.0);
    assert_eq!(read_f32(&c25, 7).unwrap(), 150.0);
    assert_eq!(read_f32(&c25, 11).unwrap(), 150.0);
    assert_eq!(read_f32(&c25, 15).unwrap(), 0.0);
    assert_eq!(read_f32(&c25, 19).unwrap(), 0.0);
    assert_eq!(&c25[23..25], &[1, 0xFF]);

    let hook = vfe_hook_equation(14, 0x0134);
    assert_eq!(hook[0], 1);
    assert_eq!(hook[1], 14);
    assert_eq!(hook[2], 0x34);
    assert_eq!(&hook[3..23], &VFE_HOOK_BODY);
    assert_eq!(hook[23], 2);
    assert_eq!(hook[24], 0x01);

    // Bounded readers
    let blob = [0xFEu8, 0xFF, 0x34, 0x12, 0x00, 0x00, 0x80, 0x3F];
    assert_eq!(read_u8(&blob, 0).unwrap(), 0xFE);
    assert_eq!(read_i8(&blob, 0).unwrap(), -2);
    assert_eq!(read_u16(&blob, 2).unwrap(), 0x1234);
    assert_eq!(read_i16(&blob, 0).unwrap(), -2);
    assert_eq!(read_u32(&blob, 0).unwrap(), 0x1234_FFFE);
    assert_eq!(read_i32(&blob, 0).unwrap(), 0x1234_FFFE);
    assert_eq!(read_f32(&blob, 4).unwrap(), 1.0);
    assert_eq!(read_u16_in(&blob, 2, 4).unwrap(), 0x1234);
    assert_eq!(read_u32_in(&blob, 0, 4).unwrap(), 0x1234_FFFE);
    assert_eq!(read_bytes(&blob, 2, 2).unwrap(), &[0x34, 0x12]);

    let oob = read_bytes_bounded(&blob, 6, 4, None).unwrap_err();
    assert_eq!(oob.message, "read outside image at 0x6 (4 bytes)");
    let end_oob = read_u16_in(&blob, 3, 4).unwrap_err();
    assert_eq!(end_oob.message, "read outside image at 0x3 (2 bytes)");
    let ovf = read_bytes(&blob, usize::MAX, 2).unwrap_err();
    assert_eq!(ovf.code(), "UNSUPPORTED_FORMAT");
}

// ---------------------------------------------------------------------------
// Structure tests: dram_points & fan_curve
// ---------------------------------------------------------------------------

#[test]
fn structure_dram_points_valid_and_invalid() {
    // Version 0x50, hs=8, size=5, count=6, c1=1, s1=2, c2=1, s2=1 -> stride = 5 + 2 + 1 = 8
    let mut blob = vec![0u8; 16 + 8 + 8 * 6];
    let at = 16;
    blob[at..at + 8].copy_from_slice(&[0x50, 8, 5, 6, 1, 2, 1, 1]);
    let entries = [(0x03, 405u16), (0x03, 810), (0x13, 5001), (0x13, 14000)];
    for (idx, &(flags, mhz)) in entries.iter().enumerate() {
        let e = at + 8 + 8 * (idx + 1);
        blob[e] = flags;
        write_u16(&mut blob, e + 1, mhz);
    }

    let dp = dram_points(&blob, at, 1, 4, 0x50).unwrap();
    assert_eq!(dp.offset, at);
    assert_eq!(dp.size, 8 + 8 * 6);
    assert_eq!(dp.points.len(), 4);
    assert_eq!(dp.points[0].index, 1);
    assert_eq!(dp.points[0].mhz, 405);
    assert_eq!(dp.points[3].index, 4);
    assert_eq!(dp.points[3].mhz, 14000);

    // Wrong version
    assert!(dram_points(&blob, at, 1, 4, 0x40).is_err());
    // Too few entries (< 3)
    assert!(dram_points(&blob, at, 1, 2, 0x50).is_err());

    // Non-suffix offset bit (0x13, 0x03 at indices 3, 4)
    let mut bad_suffix = blob.clone();
    bad_suffix[at + 8 + 8 * 4] = 0x03;
    assert!(dram_points(&bad_suffix, at, 1, 4, 0x50).is_err());

    // Offset bit on idle point 1
    let mut bad_idle = blob.clone();
    bad_idle[at + 8 + 8 * 2] = 0x13;
    assert!(dram_points(&bad_idle, at, 1, 4, 0x50).is_err());

    // Non-strictly rising clock
    let mut bad_mhz = blob.clone();
    write_u16(&mut bad_mhz, at + 8 + 8 * 2 + 1, 405);
    assert!(dram_points(&bad_mhz, at, 1, 4, 0x50).is_err());

    // Unreviewed flag byte
    let mut bad_flag = blob.clone();
    bad_flag[at + 8 + 8 * 3] = 0x12;
    assert!(dram_points(&bad_flag, at, 1, 4, 0x50).is_err());
}

#[test]
fn structure_fan_curve_parse_and_bounds() {
    let mut blob = vec![0u8; 64];
    let at = 10;
    blob[at + 14..at + 17].copy_from_slice(&[30, 60, 100]);
    write_u16(&mut blob, at + 18, 55 * 32);
    write_u16(&mut blob, at + 20, 1000);
    write_u16(&mut blob, at + 22, 70 * 32);
    write_u16(&mut blob, at + 24, 2000);
    write_u16(&mut blob, at + 26, 85 * 32);
    write_u16(&mut blob, at + 28, 3300);

    let fc = fan_curve(&blob, at).unwrap();
    assert_eq!(fc.curve_levels, [30, 60, 100]);
    assert_eq!(fc.curve_points, [(55 * 32, 1000), (70 * 32, 2000), (85 * 32, 3300)]);

    assert!(fan_curve(&blob[..at + 29], at).is_err());
}

// ---------------------------------------------------------------------------
// Structure tests: VFE referrers, tree, clamp, quadratic_span, gpc_curve_slot, range
// ---------------------------------------------------------------------------

#[test]
fn structure_vfe_referrers_tree_and_criterion_u16() {
    // 25-byte entries, width=2, 260 equations so we exercise high-byte u16 links (> 255).
    let size = 25;
    let width = 2;
    let count = 260;
    let base = 16;
    let mut blob = vec![0u8; base + size * count];
    for i in 0..count {
        blob[base + i * size..base + (i + 1) * size].copy_from_slice(&vfe_free_slot(size));
    }

    // Eq 1: compare (kind 3), next=2, children=(257, 258), criterion=259 (bit 0x10 set on byte 23)
    let mut eq1 = make_vfe_eq(
        size,
        width,
        3,
        0,
        2,
        -f32::MAX,
        f32::MAX,
        0.0,
        0.0,
        0.0,
        2 | VFE_CRITERION_EQUATION,
    );
    eq1[11] = (259 & 0xFF) as u8;
    eq1[12] = (259 >> 8) as u8;
    eq1[15] = (257 & 0xFF) as u8;
    eq1[16] = (258 & 0xFF) as u8;
    eq1[19] = (257 >> 8) as u8;
    eq1[20] = (258 >> 8) as u8;
    blob[base + size..base + 2 * size].copy_from_slice(&eq1);

    // Eq 2: quadratic (kind 1), next=0xFFFF
    let eq2 = make_vfe_eq(size, width, 1, 0, 0xFFFF, 0.0, 1000.0, 500.0, 0.0, 0.0, 2);
    blob[base + 2 * size..base + 3 * size].copy_from_slice(&eq2);

    // Eq 257: min/max (kind 2), next=0xFFFF, children=(2, 258) -> shared DAG node 2 and 258
    let mut eq257 = make_vfe_eq(size, width, 2, 0, 0xFFFF, 0.0, 1000.0, 0.0, 0.0, 0.0, 2);
    eq257[11] = 2;
    eq257[12] = (258 & 0xFF) as u8;
    eq257[15] = 0;
    eq257[16] = (258 >> 8) as u8;
    blob[base + 257 * size..base + 258 * size].copy_from_slice(&eq257);

    // Eq 258 & 259: constant quadratics
    let eq258 = make_vfe_eq(size, width, 1, 0, 0xFFFF, 0.0, 2000.0, 1000.0, 0.0, 0.0, 2);
    blob[base + 258 * size..base + 259 * size].copy_from_slice(&eq258);
    let eq259 = make_vfe_eq(size, width, 1, 0, 0xFFFF, 0.0, 10.0, 5.0, 0.0, 0.0, 0);
    blob[base + 259 * size..base + 260 * size].copy_from_slice(&eq259);

    let refs = vfe_referrers(&blob, base, size, width, count).unwrap();
    assert_eq!(
        refs.get(&2),
        Some(&vec![(1, VfeLinkKind::Next), (257, VfeLinkKind::Child)])
    );
    assert_eq!(refs.get(&257), Some(&vec![(1, VfeLinkKind::Child)]));
    assert_eq!(
        refs.get(&258),
        Some(&vec![(1, VfeLinkKind::Child), (257, VfeLinkKind::Child)])
    );
    assert_eq!(refs.get(&259), Some(&vec![(1, VfeLinkKind::Criterion)]));

    let counts = vfe_reference_counts(&blob, base, size, width, count).unwrap();
    assert_eq!(counts.get(&2), Some(&2));
    assert_eq!(counts.get(&258), Some(&2));
    assert_eq!(counts.get(&259), Some(&1));

    // DFS walk order: 1 -> next(2) -> child0(257) -> child1_of_257(258) -> criterion(259)
    let tree = vfe_tree(&blob, base, size, width, count, 1).unwrap();
    assert_eq!(tree, vec![1, 2, 257, 258, 259]);

    // Unreviewed equation kind fails vfe_referrers
    let mut bad_kind = blob.clone();
    bad_kind[base + 5 * size] = 6;
    assert!(vfe_referrers(&bad_kind, base, size, width, count).is_err());

    // Out-of-bounds tree link fails vfe_tree
    let mut bad_link = blob.clone();
    bad_link[base + 2 * size + 2] = 0x20;
    bad_link[base + 2 * size + 24] = 0x05; // 0x0520 >= 260
    assert!(vfe_tree(&bad_link, base, size, width, count, 1).is_err());
}

#[test]
fn structure_vfe_clamp_state_and_quadratic_span() {
    let mut eq = make_vfe_eq(25, 2, 1, 0, 0xFFFF, -f32::MAX, f32::MAX, 0.0, 0.0, 0.0, 2);
    assert_eq!(vfe_clamp_state(&eq, 0), VfeClampState::Unclamped);

    write_f32(&mut eq, 3, 725_000.0);
    write_f32(&mut eq, 7, 725_000.0);
    assert_eq!(vfe_clamp_state(&eq, 0), VfeClampState::Pinned(725_000.0));

    write_f32(&mut eq, 3, 725_000.5);
    write_f32(&mut eq, 7, 725_000.5);
    assert_eq!(vfe_clamp_state(&eq, 0), VfeClampState::Other);

    write_f32(&mut eq, 3, 700_000.0);
    write_f32(&mut eq, 7, 800_000.0);
    assert_eq!(vfe_clamp_state(&eq, 0), VfeClampState::Other);

    // quadratic_span with inner vertex: f(x) = 100 - 20x + 2x^2 on [0, 10]
    // Vertex at x = 20 / 4 = 5 -> f(5) = 50; f(0) = 100; f(10) = 100 -> span (50, 100)
    let mut buf = vec![0u8; 128];
    let vars_base = 64;
    let var_size = 25;
    // Variable 1 range [0.0, 10.0]
    buf[vars_base + var_size] = 3;
    write_f32(&mut buf, vars_base + var_size + 1, 0.0);
    write_f32(&mut buf, vars_base + var_size + 5, 10.0);
    let q = make_vfe_eq(25, 2, 1, 1, 0xFFFF, -f32::MAX, f32::MAX, 100.0, -20.0, 2.0, 2);
    buf[0..25].copy_from_slice(&q);
    assert_eq!(quadratic_span(&buf, 0, vars_base, var_size), Some((50.0, 100.0)));

    // Inverted range lo > hi -> None
    write_f32(&mut buf, vars_base + var_size + 1, 20.0);
    assert_eq!(quadratic_span(&buf, 0, vars_base, var_size), None);
}

#[test]
fn structure_gpc_curve_slot_unlinked_linked_and_errors() {
    let size = 25;
    let width = 2;
    let count = 6;
    let base = 8;
    let mut blob = vec![0u8; base + size * count];
    for i in 0..count {
        blob[base + i * size..base + (i + 1) * size].copy_from_slice(&vfe_free_slot(size));
    }
    // Eq 0: non-free dummy quadratic
    let eq0 = make_vfe_eq(size, width, 1, 0, 0xFFFF, 0.0, 1000.0, 100.0, 0.0, 0.0, 2);
    blob[base..base + size].copy_from_slice(&eq0);
    // Eq 1: GPC root (compare, output unit 1 = MHz, var = 5, no next link)
    let mut root = make_vfe_eq(size, width, 3, 5, 0xFFFF, -f32::MAX, f32::MAX, 0.0, 0.0, 0.0, 1);
    root[15] = 0;
    root[16] = 0;
    blob[base + size..base + 2 * size].copy_from_slice(&root);

    let unlinked = gpc_curve_slot(&blob, base, size, width, count, 1).unwrap();
    assert_eq!(unlinked.root, 1);
    assert_eq!(unlinked.var, 5);
    assert_eq!(unlinked.slot, 2);
    assert_eq!(unlinked.current, 0);
    assert_eq!(unlinked.link_offsets, vec![base + size + 2, base + size + 24]);

    // Link root -> slot 2 with +150 MHz constant
    blob[base + size + 2] = 2;
    blob[base + size + 24] = 0;
    blob[base + 2 * size..base + 3 * size].copy_from_slice(&vfe_constant_mhz(size, 5, 150.0));
    let linked = gpc_curve_slot(&blob, base, size, width, count, 1).unwrap();
    assert_eq!(linked.slot, 2);
    assert_eq!(linked.current, 150);

    // Out of limit (+501 MHz) fails
    blob[base + 2 * size..base + 3 * size].copy_from_slice(&vfe_constant_mhz(size, 5, 501.0));
    assert!(gpc_curve_slot(&blob, base, size, width, count, 1).is_err());

    // Zero MHz constant fails
    blob[base + 2 * size..base + 3 * size].copy_from_slice(&vfe_constant_mhz(size, 5, 0.0));
    assert!(gpc_curve_slot(&blob, base, size, width, count, 1).is_err());
}

#[test]
fn structure_vfe_range_chains_clamped_children_hooks_and_cycles() {
    let size = 25;
    let width = 2;
    let count = 10;
    let base = 0;
    let mut blob = vec![0u8; size * count];

    // Eq 0: constant 950_000 uV clamped to [900_000, 1_000_000], next -> Eq 1
    let eq0 = make_vfe_eq(size, width, 1, 0, 1, 900_000.0, 1_000_000.0, 950_000.0, 0.0, 0.0, 2);
    blob[0..size].copy_from_slice(&eq0);
    // Eq 1: constant 50_000 uV unclamped, next -> none
    let eq1 = make_vfe_eq(size, width, 1, 0, 0xFFFF, -f32::MAX, f32::MAX, 50_000.0, 0.0, 0.0, 2);
    blob[size..2 * size].copy_from_slice(&eq1);
    assert_eq!(
        vfe_range(&blob, base, size, width, count, 0),
        Some((1_000_000.0, 1_000_000.0))
    );
    // Empty list (0xFFFF) -> (0, 0)
    assert_eq!(vfe_range(&blob, base, size, width, count, 0xFFFF), Some((0.0, 0.0)));

    // Eq 2: unclamped sloped quadratic (unbounded by itself)
    let eq2 = make_vfe_eq(
        size,
        width,
        1,
        0,
        0xFFFF,
        -f32::MAX,
        f32::MAX,
        1_000_000.0,
        -5000.0,
        0.0,
        2,
    );
    blob[2 * size..3 * size].copy_from_slice(&eq2);
    assert_eq!(vfe_range(&blob, base, size, width, count, 2), None);

    // Eq 3: compare(children = 0, 2) clamped to [1_015_000, 1_090_000]
    let mut eq3 = make_vfe_eq(size, width, 3, 0, 0xFFFF, 1_015_000.0, 1_090_000.0, 0.0, 0.0, 0.0, 2);
    eq3[15] = 0;
    eq3[16] = 2;
    blob[3 * size..4 * size].copy_from_slice(&eq3);
    // Without clamped_children -> None because child 2 is unbounded
    assert_eq!(vfe_range(&blob, base, size, width, count, 3), None);
    // With clamped_children=true -> bounded by eq3's own clamp!
    assert_eq!(
        vfe_range_with(&blob, base, size, width, count, 3, &[], true, None),
        Some((1_015_000.0, 1_090_000.0))
    );

    // Eq 4: runtime voltage-offset hook on var 14 linking Eq 0
    blob[4 * size..5 * size].copy_from_slice(&vfe_hook_equation(14, 0));
    // Without variables, hook adds [-1.25M, +1.25M] to 1.0M -> [-250k, 2.25M]
    assert_eq!(
        vfe_range(&blob, base, size, width, count, 4),
        Some((-250_000.0, 2_250_000.0))
    );
    // With var 14 = 0.0 -> adds 0 to Eq 0 -> [1_000_000, 1_000_000]
    let mut vars = BTreeMap::new();
    vars.insert(14u8, 0.0);
    assert_eq!(
        vfe_range_with(&blob, base, size, width, count, 4, &[], false, Some(&vars)),
        Some((1_000_000.0, 1_000_000.0))
    );
    vars.insert(14u8, 25_000.0);
    assert_eq!(
        vfe_range_with(&blob, base, size, width, count, 4, &[], false, Some(&vars)),
        Some((1_025_000.0, 1_025_000.0))
    );

    // Cycle: Eq 5 -> Eq 6 -> Eq 5
    let eq5 = make_vfe_eq(size, width, 1, 0, 6, 0.0, 1_000_000.0, 100.0, 0.0, 0.0, 2);
    let eq6 = make_vfe_eq(size, width, 1, 0, 5, 0.0, 1_000_000.0, 100.0, 0.0, 0.0, 2);
    blob[5 * size..6 * size].copy_from_slice(&eq5);
    blob[6 * size..7 * size].copy_from_slice(&eq6);
    assert_eq!(vfe_range(&blob, base, size, width, count, 5), None);

    // Initial `seen` rejects revisit
    assert_eq!(
        vfe_range_with(&blob, base, size, width, count, 0, &[1], false, None),
        None
    );

    // NaN constant returns None (never masked by clamp)
    let eq7 = make_vfe_eq(size, width, 1, 0, 0xFFFF, 0.0, 1_000_000.0, f32::NAN, 0.0, 0.0, 2);
    blob[7 * size..8 * size].copy_from_slice(&eq7);
    assert_eq!(vfe_range(&blob, base, size, width, count, 7), None);
}

// ---------------------------------------------------------------------------
// Structure tests: scan_images, npde, parse_bit, image_chains
// ---------------------------------------------------------------------------

#[test]
fn structure_scan_bit_npde_and_chains() {
    // Short blob (< 0x1A) must not panic
    let short = scan_images(b"tiny");
    assert!(short.pci.is_empty() && short.extended.is_empty() && short.issues.is_empty());

    // Build Legacy (2048B) + EFI (512B, 0000:0000) + E0 (512B) + E0 (1024B, last)
    let mut blob = vec![0u8; 512 + 2048 + 512 + 512 + 1024];
    let legacy_start = 512;
    write_image_header(&mut blob, legacy_start, 2048, true, 0x10DE, 0x28B0, 0, false);
    write_image_header(&mut blob, legacy_start + 2048, 512, true, 0, 0, 3, true);
    write_image_header(&mut blob, legacy_start + 2560, 512, false, 0x10DE, 0x2880, 0xE0, false);
    write_image_header(&mut blob, legacy_start + 3072, 1024, false, 0x10DE, 0x2880, 0xE0, true);

    // Put a false 0x55 0xAA signature inside prefix without PCIR magic
    blob[0] = 0x55;
    blob[1] = 0xAA;

    // Add valid BIT in legacy image at +128 with tokens 'P' and 'C'
    let bit = legacy_start + 128;
    blob[bit..bit + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
    blob[bit + 8] = 12;
    blob[bit + 9] = 6;
    blob[bit + 10] = 2;
    let sum: u8 = blob[bit..bit + 12].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    blob[bit + 11] = sum.wrapping_neg();
    blob[bit + 12] = b'P';
    blob[bit + 13] = 2;
    write_u16(&mut blob, bit + 14, 0x100);
    write_u16(&mut blob, bit + 16, 0x200);
    blob[bit + 18] = b'C';
    blob[bit + 19] = 2;
    write_u16(&mut blob, bit + 20, 0x10);
    write_u16(&mut blob, bit + 22, 0x400);

    // Add valid NPDE after first E0's NPDS (header at +0x20, len=0x18 -> aligned 16B = +0x40)
    let npde_at = legacy_start + 2560 + 0x40;
    blob[npde_at..npde_at + 4].copy_from_slice(b"NPDE");
    write_u16(&mut blob, npde_at + 4, 0x0100);
    write_u16(&mut blob, npde_at + 6, 0x0010);

    let scanned = scan_images(&blob);
    assert!(scanned.issues.is_empty());
    assert_eq!(scanned.pci.len(), 2);
    assert_eq!(scanned.extended.len(), 2);

    // Verify exact JSON keys ("type", "pcir" vs "npds")
    let pci_json = serde_json::to_value(&scanned.pci[0]).unwrap();
    assert_eq!(pci_json["type"], json!(0));
    assert!(pci_json.get("pcir").is_some());
    assert!(pci_json.get("npds").is_none());
    let npds_json = serde_json::to_value(&scanned.extended[0]).unwrap();
    assert_eq!(npds_json["type"], json!(0xE0));
    assert!(npds_json.get("npds").is_some());
    assert!(npds_json.get("pcir").is_none());

    // NPDE lookup
    assert_eq!(npde(&blob, &scanned.extended[0]), Some(npde_at));
    assert_eq!(npde(&blob, &scanned.pci[0]), None);

    // BIT parse
    let tokens = parse_bit(&blob, &scanned.pci[0]).unwrap();
    assert_eq!(
        tokens.get(&'P'),
        Some(&BitToken {
            version: 2,
            size: 0x100,
            data: legacy_start + 0x200
        })
    );
    assert_eq!(
        tokens.get(&'C'),
        Some(&BitToken {
            version: 2,
            size: 0x10,
            data: legacy_start + 0x400
        })
    );

    // Chains
    let chains = image_chains(&blob, &scanned.pci, &scanned.extended, Some(Family::Ada)).unwrap();
    assert_eq!(chains.len(), 1);
    assert_eq!(chains[0].len(), 4);

    // Foreign EFI identity fails
    let mut bad_efi = blob.clone();
    write_u16(&mut bad_efi, legacy_start + 2048 + 0x20 + 6, 0x2684);
    write_u16(&mut bad_efi, legacy_start + 2048 + 0x20 + 4, 0x10DE);
    let s = scan_images(&bad_efi);
    assert!(image_chains(&bad_efi, &s.pci, &s.extended, Some(Family::Ada)).is_err());

    // Bad BIT checksum fails
    let mut bad_bit = blob.clone();
    bad_bit[bit + 11] ^= 1;
    assert!(parse_bit(&bad_bit, &scanned.pci[0]).is_err());
}

#[test]
fn structure_chains_ampere_efi_less_and_turing_type70() {
    // Ampere EFI-less chain: legacy (0x2504, marked last) + E0 (stamped 0x2200)
    let mut amp = vec![0u8; 2048 + 1024];
    write_image_header(&mut amp, 0, 2048, true, 0x10DE, 0x2504, 0, true);
    write_image_header(&mut amp, 2048, 1024, false, 0x10DE, 0x2200, 0xE0, true);
    let s = scan_images(&amp);
    assert!(s.issues.is_empty());
    let chains = image_chains(&amp, &s.pci, &s.extended, Some(Family::Ampere)).unwrap();
    assert_eq!(chains.len(), 1);
    assert_eq!(chains[0].len(), 2);
    // Without family=Ampere/Ada/Turing, EFI-less is rejected
    assert!(image_chains(&amp, &s.pci, &s.extended, None).is_err());

    // Turing with type-0x70 tail image (device=0, last=true) after non-last E0
    let mut tur = vec![0u8; 2048 + 512 + 512];
    write_image_header(&mut tur, 0, 2048, true, 0x10DE, 0x1E07, 0, true);
    write_image_header(&mut tur, 2048, 512, false, 0x10DE, 0x1E00, 0xE0, false);
    write_image_header(&mut tur, 2560, 512, false, 0x10DE, 0x0000, 0x70, true);
    // NPDE on E0 with bit 0x80 clear -> accepted
    let npde_at = 2048 + 0x40;
    tur[npde_at..npde_at + 4].copy_from_slice(b"NPDE");
    write_u16(&mut tur, npde_at + 4, 0x0101);
    write_u16(&mut tur, npde_at + 6, 0x0010);
    tur[npde_at + 0x0A] = 0x00;

    let st = scan_images(&tur);
    let tc = image_chains(&tur, &st.pci, &st.extended, Some(Family::Turing)).unwrap();
    assert_eq!(tc.len(), 1);
    assert_eq!(tc[0].len(), 3);
    assert_eq!(tc[0][2].image_type, 0x70);

    // If NPDE flags bit 0x80 on the E0 image, chain is refused (avoid two-way read)
    tur[npde_at + 0x0A] = 0x80;
    assert!(image_chains(&tur, &st.pci, &st.extended, Some(Family::Turing)).is_err());
}

#[test]
fn structure_scan_issues_invalid_truncated_overlapping() {
    // 1. Truncated image (size exceeds blob)
    let mut trunc = vec![0u8; 512];
    write_image_header(&mut trunc, 0, 4096, true, 0x10DE, 0x2B85, 0, true);
    let st = scan_images(&trunc);
    assert_eq!(st.issues.len(), 1);
    assert_eq!(st.issues[0].code, "TRUNCATED_IMAGE");

    // 2. Overlapping images
    let mut ov = vec![0u8; 1536];
    write_image_header(&mut ov, 0, 1024, true, 0x10DE, 0x2B85, 0, false);
    write_image_header(&mut ov, 512, 1024, false, 0x10DE, 0x2B80, 0xE0, true);
    let so = scan_images(&ov);
    assert_eq!(so.issues.len(), 1);
    assert_eq!(so.issues[0].code, "OVERLAPPING_IMAGES");
    assert_eq!(so.issues[0].offset, 512);

    // 3. Invalid image header (header offset < 0x1A)
    let mut inv = vec![0u8; 512];
    inv[0..2].copy_from_slice(b"\x55\xAA");
    write_u16(&mut inv, 0x18, 0x04);
    inv[4..8].copy_from_slice(b"PCIR");
    let si = scan_images(&inv);
    assert_eq!(si.issues.len(), 1);
    assert_eq!(si.issues[0].code, "INVALID_IMAGE_HEADER");
}

// ---------------------------------------------------------------------------
// Image, hashing, metadata & backend dispatch tests
// ---------------------------------------------------------------------------

#[test]
fn image_hashing_provenance_versions_and_backend() {
    // Standard NIST vectors for SHA-256 and SHA-384
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex_encode(&sha384_bytes(b"abc")),
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    );

    // Provenance tracking through derived images
    let img = from_bytes(b"hello", "sample.rom");
    assert_eq!(img.name(), "sample.rom");
    assert_eq!(img.sha256(), img.source_sha256());
    assert_eq!(img.original_source_sha256(), img.source_sha256());
    assert!(img.source_path().is_none());

    let derived = img.with_bytes(b"world".to_vec(), "<edited>");
    assert_ne!(derived.sha256(), img.sha256());
    assert_eq!(derived.source_sha256(), img.sha256());
    assert_eq!(derived.name(), "<edited>");

    // Load from temp file & missing file IO_ERROR
    let tmp_path = std::env::temp_dir().join(format!("vbios-core-test-{}.rom", std::process::id()));
    std::fs::write(&tmp_path, b"test-rom-bytes").unwrap();
    let loaded = load(&tmp_path).unwrap();
    assert_eq!(loaded.blob(), b"test-rom-bytes");
    assert!(loaded.source_path().is_some());
    let _ = std::fs::remove_file(&tmp_path);

    let missing = load(&tmp_path).unwrap_err();
    assert_eq!(missing.code, "IO_ERROR");

    // BIOS version extraction
    let vblob = b"xx98.02.2E.00.01yy95.07.47.00.19zz98.02.2E.00.01ww89.01.02.03.04";
    assert_eq!(
        extract_bios_versions(vblob),
        vec!["95.07.47.00.19".to_string(), "98.02.2E.00.01".to_string()]
    );

    // Metadata & backend scope gates
    let raw = BiosImage::from_bytes_default(b"not a rom");
    let raw_meta = metadata(&raw);
    assert_eq!(raw_meta.schema_version, 1);
    assert_eq!(raw_meta.pci_device, None);
    assert!(!raw_meta.architecture.in_scope);
    assert_eq!(backend(&raw, true).unwrap_err().code, "UNSUPPORTED_ARCHITECTURE");

    // Valid legacy header with mismatched BIOS version -> ARCHITECTURE_MISMATCH
    let mut mismatch = vec![0u8; 2048];
    write_image_header(&mut mismatch, 0, 2048, true, 0x10DE, 0x2B85, 0, true);
    mismatch[100..114].copy_from_slice(b"95.07.47.00.19");
    let m_img = from_bytes(&mismatch, "<mismatch>");
    let m_meta = metadata(&m_img);
    assert_eq!(m_meta.pci_device.as_deref(), Some("10de:2b85"));
    assert!(m_meta.architecture.in_scope);
    assert!(!m_meta.architecture.bios_family_consistent);
    assert_eq!(backend(&m_img, true).unwrap_err().code, "ARCHITECTURE_MISMATCH");

    // Valid EDITOR_ONLY device (0x2501) is recognized by metadata(editor=true)
    let mut ed_only = vec![0u8; 2048];
    write_image_header(&mut ed_only, 0, 2048, true, 0x10DE, 0x2501, 0, true);
    ed_only[100..114].copy_from_slice(b"94.06.14.00.01");
    let ed_meta = metadata(&from_bytes(&ed_only, "<editor-only>"));
    assert_eq!(ed_meta.architecture.family, Family::Ampere);
    assert!(ed_meta.architecture.in_scope);
    assert!(ed_meta.architecture.bios_family_consistent);
}

#[test]
fn image_entry_equality_and_clone() {
    let entry = ImageEntry {
        start: 0,
        end: 512,
        size: 512,
        vendor: 0x10DE,
        device: 0x2B85,
        image_type: 0,
        last: true,
        pcir: Some(0x20),
        npds: None,
    };
    assert_eq!(entry.clone(), entry);
}
