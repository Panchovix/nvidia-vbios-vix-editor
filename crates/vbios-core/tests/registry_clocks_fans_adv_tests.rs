//! Comprehensive synthetic unit and integration tests for all 13 resolvers in
//! `vbios_core::editor::registry::clocks_fans_adv` across GB20x, Ada, Ampere, and Turing.

use rust_decimal::Decimal;
use serde_json::{json, Value};
use vbios_core::editor::api;
use vbios_core::editor::registry::clocks_fans_adv::{
    dram_offset_points, factory_clocks, fan_closed_loop, fan_zero_rpm, fan_zero_rpm_power, fan_zero_rpm_temperatures,
    fans, gpc_curve_offset, lpwr_features, max_operating_temperature, memory, perf_cf_controllers, unknown_fields,
};
use vbios_core::editor::types::{Encoding, FieldBinding, FieldChanges};
use vbios_core::families::Family;
use vbios_core::rom::blackwell::{
    FACTORY_CLOCK_HEADER, FAN_POLICY_FLAG_OFFSET, FAN_TABLES, LPWR_TABLES, PERF_CF_CONTROLLERS, PERF_CF_POLICIES,
};
use vbios_core::rom::image::{backend, from_bytes, sha384_bytes, BiosImage, RomBackend};
use vbios_core::rom::structure::{vfe_free_slot, DRAM_POINT_OFFSET_BIT, GPC_CURVE_OFFSET_LIMIT};
use vbios_core::rom::tables::{
    ADA_CLOCK_HEADER, ADA_CLOCK_ROWS, ADA_FAN_TABLES, ADA_RAIL_HEADER, ADA_VFE_PREFIX, AMPERE_RAIL_HEADERS,
    AMPERE_VFE_PREFIX, LEGACY_LPWR_TABLES, TURING_CLOCK_HEADER, TURING_CLOCK_ROWS, TURING_FAN_TABLES,
    TURING_POLICY_BYTES, TURING_RAIL_HEADER, TURING_VFE_PREFIX,
};

fn put_u16(buf: &mut [u8], at: usize, val: u16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_i16(buf: &mut [u8], at: usize, val: i16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, val: u32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

fn put_i32(buf: &mut [u8], at: usize, val: i32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

fn put_f32(buf: &mut [u8], at: usize, val: f32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

fn fix_checksum(slice: &mut [u8]) {
    let last = slice.len() - 1;
    let sum = slice[..last].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    slice[last] = 0u8.wrapping_sub(sum);
}

fn changes_from(v: Value) -> FieldChanges {
    v.as_object().expect("JSON object for changes").clone()
}

fn by_key<'a>(bindings: &'a [FieldBinding], key: &str) -> &'a FieldBinding {
    bindings
        .iter()
        .find(|b| b.descriptor.key == key)
        .unwrap_or_else(|| panic!("expected binding {key}"))
}

// ---------------------------------------------------------------------------
// Synthetic GB20x builder with clocks, DRAM points, GPC curve, thermal,
// factory clocks, fans, PERF_CF, and all 8 LPWR tables
// ---------------------------------------------------------------------------

#[allow(dead_code)]
struct SyntheticGb20x {
    device: u16,
    blob: Vec<u8>,
    legacy_start: usize,
    legacy_size: usize,
    meta_start: usize,
    meta_size: usize,
    npds_start: usize,
    npds_size: usize,
    bit_p_data: usize,
    fan_cooler_offset: usize,
    fan_policy_offset: usize,
    fan_mapping_offset: usize,
    fan_control_offset: usize,
    fan_speed_offset: usize,
    thermal_offset: usize,
    factory_offset: usize,
    perf_cf_ctrl_offset: usize,
    perf_cf_pol_offset: usize,
    lpwr_offsets: Vec<(&'static str, usize, u32)>,
    objects: Vec<(u32, usize, usize)>,
}

impl SyntheticGb20x {
    fn new(device: u16) -> Self {
        let legacy_start = 0usize;
        let legacy_size = 0x2000usize;
        let efi_start = legacy_start + legacy_size;
        let efi_size = 0x0400usize;
        let meta_start = efi_start + efi_size;
        let meta_size = 0x1800usize;
        let npds_start = meta_start + meta_size;
        let npds_size = 0x12000usize;
        let mut blob = vec![0u8; npds_start + npds_size];

        // Legacy PCIR
        let legacy_pcir = 0x0600usize;
        blob[0] = 0x55;
        blob[1] = 0xAA;
        put_u16(&mut blob, 0x18, legacy_pcir as u16);
        blob[legacy_pcir..legacy_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, legacy_pcir + 4, 0x10DE);
        put_u16(&mut blob, legacy_pcir + 6, device);
        put_u16(&mut blob, legacy_pcir + 10, 0x18);
        put_u16(&mut blob, legacy_pcir + 0x10, (legacy_size / 512) as u16);
        blob[0x0640..0x064E].copy_from_slice(b"98.02.2E.00.01");

        // BIT header ('P' and 'C')
        let bit_at = 0x0700usize;
        let bit_p_data = 0x0800usize;
        let bit_p_size = 0x0140usize;
        let bit_c_data = 0x0980usize;
        let bit_c_size = 0x0024usize;
        blob[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
        blob[bit_at + 7] = 1;
        blob[bit_at + 8] = 12;
        blob[bit_at + 9] = 6;
        blob[bit_at + 10] = 2;
        let bsum = blob[bit_at..bit_at + 11]
            .iter()
            .fold(0u8, |acc, &x| acc.wrapping_add(x));
        blob[bit_at + 11] = 0u8.wrapping_sub(bsum);
        blob[bit_at + 12] = b'P';
        blob[bit_at + 13] = 2;
        put_u16(&mut blob, bit_at + 14, bit_p_size as u16);
        put_u16(&mut blob, bit_at + 16, bit_p_data as u16);
        blob[bit_at + 18] = b'C';
        blob[bit_at + 19] = 2;
        put_u16(&mut blob, bit_at + 20, bit_c_size as u16);
        put_u16(&mut blob, bit_at + 22, bit_c_data as u16);

        // Rail table at legacy + 0x0B00 (2 rails: NVVDD, MSVDD)
        let rail_offset = 0x0B00usize;
        blob[rail_offset..rail_offset + 5].copy_from_slice(&[0x30, 5, 0x41, 2, 0]);
        for i in 0..2usize {
            let r = rail_offset + 5 + i * 0x41;
            blob[r] = 1;
            blob[r + 1] = (i + 1) as u8;
            for off in (5..0x40).step_by(2) {
                put_u16(&mut blob, r + off, 0xFFFF);
            }
        }
        put_u32(&mut blob, bit_p_data + 0x68, rail_offset as u32);

        // EFI image
        blob[efi_start] = 0x55;
        blob[efi_start + 1] = 0xAA;
        put_u16(&mut blob, efi_start + 0x18, 0x40);
        let efi_pcir = efi_start + 0x40;
        blob[efi_pcir..efi_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, efi_pcir + 4, 0x10DE);
        put_u16(&mut blob, efi_pcir + 6, device);
        put_u16(&mut blob, efi_pcir + 10, 0x18);
        put_u16(&mut blob, efi_pcir + 0x10, (efi_size / 512) as u16);
        blob[efi_pcir + 0x14] = 0x03;
        fix_checksum(&mut blob[efi_start..efi_start + efi_size]);

        // Metadata image (0xE0)
        blob[meta_start] = 0x55;
        blob[meta_start + 1] = 0xAA;
        put_u16(&mut blob, meta_start + 0x18, 0x1000);
        let meta_pcir = meta_start + 0x1000;
        blob[meta_pcir..meta_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, meta_pcir + 4, 0x10DE);
        put_u16(&mut blob, meta_pcir + 6, device);
        put_u16(&mut blob, meta_pcir + 10, 0x18);
        put_u16(&mut blob, meta_pcir + 0x10, (meta_size / 512) as u16);
        blob[meta_pcir + 0x14] = 0xE0;
        blob[meta_pcir + 0x15] = 0x80;

        // NPDS image (0xE0, last)
        blob[npds_start] = b'V';
        blob[npds_start + 1] = b'N';
        put_u16(&mut blob, npds_start + 0x18, 0x40);
        let npds_pcir = npds_start + 0x40;
        blob[npds_pcir..npds_pcir + 4].copy_from_slice(b"NPDS");
        put_u16(&mut blob, npds_pcir + 4, 0x10DE);
        put_u16(&mut blob, npds_pcir + 6, device);
        put_u16(&mut blob, npds_pcir + 10, 0x18);
        put_u16(&mut blob, npds_pcir + 0x10, (npds_size / 512) as u16);
        blob[npds_pcir + 0x14] = 0xE0;
        blob[npds_pcir + 0x15] = 0x80;

        let virt = |abs: usize| -> u32 { (abs - legacy_start - efi_size) as u32 };
        let mut objects: Vec<(u32, usize, usize)> = vec![(0xFB, meta_start + 0x0F80, 0x80), (0xBE, meta_pcir, 0x80)];

        // Obj 0x13: Desktop power table (20 rows, header 0x38, entry 0x66)
        let power_offset = npds_start + 0x0200;
        put_u32(&mut blob, bit_p_data + 0x2C, virt(power_offset));
        blob[power_offset..power_offset + 4].copy_from_slice(&[0x40, 0x38, 0x66, 20]);
        for i in [2usize, 7, 8] {
            let r = power_offset + 0x38 + i * 0x66;
            blob[r] = 1;
            put_u32(&mut blob, r + 13, 100_000);
            put_u32(&mut blob, r + 17, 450_000);
            put_u32(&mut blob, r + 21, 500_000);
        }
        objects.push((0x13, power_offset, 0x0A00));

        // Obj 0x03: Clocks table v0x50 (9 rows, Layout A)
        let clocks_offset = npds_start + 0x0D00;
        put_u32(&mut blob, bit_c_data + 0x08, virt(clocks_offset));
        blob[clocks_offset..clocks_offset + 6].copy_from_slice(&[0x50, 13, 15, 9, 3, 2]);
        const LAYOUT_A: [(u8, u8); 9] = [
            (13, 13),
            (17, 17),
            (8, 12),
            (15, 15),
            (14, 14),
            (16, 16),
            (22, 26),
            (0, 7),
            (18, 21),
        ];
        const DESCRIPTORS: [u16; 9] = [0x43, 0x84, 0x182, 0xC5, 0x106, 0x147, 0x8, 0x200, 0x1C1];
        for i in 0..9usize {
            let r = clocks_offset + 13 + i * 21;
            blob[r] = 2;
            blob[r + 1] = LAYOUT_A[i].0;
            blob[r + 2] = LAYOUT_A[i].1;
            put_i16(&mut blob, r + 3, -1000);
            put_i16(&mut blob, r + 5, if i == 2 { 6000 } else { 1000 });
            put_u16(&mut blob, r + 9, DESCRIPTORS[i]);
        }
        objects.push((0x03, clocks_offset, 0x0200));

        // Obj 0x04: Clock programming table v0x50 (27 entries, stride 8)
        let prog_offset = npds_start + 0x1000;
        put_u32(&mut blob, bit_c_data + 0x0C, virt(prog_offset));
        blob[prog_offset..prog_offset + 8].copy_from_slice(&[0x50, 8, 8, 27, 0, 0, 0, 0]);
        // DRAM entries 8..=12: 405, 810, 5001, 10501, 14001 MHz
        let dram_entries: [(u8, u16); 5] = [(0x03, 405), (0x03, 810), (0x03, 5001), (0x03, 10501), (0x13, 14001)];
        for (idx, &(fl, mhz)) in dram_entries.iter().enumerate() {
            let e = prog_offset + 8 + (8 + idx) * 8;
            blob[e] = fl;
            put_u16(&mut blob, e + 1, mhz);
        }
        // GPC entry 13: VFE root equation index = 2
        let gpc_e = prog_offset + 8 + 13 * 8;
        blob[gpc_e] = 0x01;
        put_u16(&mut blob, gpc_e + 3, 2);
        objects.push((0x04, prog_offset, 0x0200));

        // Obj 0x14: VFE table (255 vars * 29 bytes + 8 equations * 25 bytes)
        let vfe_offset = npds_start + 0x1400;
        put_u32(&mut blob, bit_p_data + 0x20, virt(vfe_offset));
        blob[vfe_offset..vfe_offset + 6].copy_from_slice(&[0x30, 14, 29, 255, 25, 8]);
        let eq_base = vfe_offset + 14 + 255 * 29;
        // eq 0 & 1: simple quadratic children
        for idx in 0..2usize {
            let at = eq_base + idx * 25;
            blob[at] = 1;
            blob[at + 1] = 0;
            blob[at + 2] = 0xFF;
            put_f32(&mut blob, at + 3, 1000.0);
            put_f32(&mut blob, at + 7, 3000.0);
            put_f32(&mut blob, at + 11, 2000.0);
            blob[at + 23] = 1;
            blob[at + 24] = 0xFF;
        }
        // eq 2: compare root (type 3, MHz output 1, var 5, no next link)
        let root_at = eq_base + 2 * 25;
        blob[root_at] = 3;
        blob[root_at + 1] = 5;
        blob[root_at + 2] = 0xFF;
        blob[root_at + 15] = 0;
        blob[root_at + 16] = 1;
        blob[root_at + 23] = 1;
        blob[root_at + 24] = 0xFF;
        // eq 3..8: clean free slots
        let free = vfe_free_slot(25);
        for idx in 3..8usize {
            let at = eq_base + idx * 25;
            blob[at..at + 25].copy_from_slice(&free);
        }
        objects.push((0x14, vfe_offset, 0x2000));

        // Fan tables: 2 active channels (0, 1), 1 stored disabled channel (2), 2 extra curves (4, 5)
        let fan_cooler_offset = npds_start + 0x3600;
        let fan_policy_offset = npds_start + 0x3700;
        let fan_mapping_offset = npds_start + 0x3A00;
        let fan_control_offset = npds_start + 0x3B00;
        let fan_speed_offset = npds_start + 0x3C00;
        let fan_offs = [
            fan_cooler_offset,
            fan_policy_offset,
            fan_mapping_offset,
            fan_control_offset,
            fan_speed_offset,
        ];
        for (spec, &off) in FAN_TABLES.iter().zip(fan_offs.iter()) {
            put_u32(&mut blob, bit_p_data + spec.pointer, virt(off));
            blob[off..off + 4].copy_from_slice(&spec.header);
            objects.push((
                spec.owner,
                off,
                0x0100.max(spec.header_size + spec.entry_size * spec.entries),
            ));
        }
        blob[fan_cooler_offset + 4..fan_cooler_offset + 8].copy_from_slice(&[0, 1, 0xFF, 0xFF]);
        for i in 0..3usize {
            let active = i < 2;
            let c = fan_cooler_offset + FAN_TABLES[0].header_size + i * FAN_TABLES[0].entry_size;
            blob[c] = if active { 2 } else { 0 };
            blob[c + 2] = 20;
            blob[c + 3] = 100;
            blob[c + 4] = (i + 1) as u8; // distinct identity per row
            blob[c + 10] = (i + 10) as u8;
            put_u32(&mut blob, c + 11, 25_000);
            put_u16(&mut blob, c + 14, 1000);
            put_u16(&mut blob, c + 16, 3500);

            let p = fan_policy_offset + FAN_TABLES[1].header_size + i * FAN_TABLES[1].entry_size;
            blob[p] = if active { 1 } else { 0 };
            blob[p + 1] = 1;
            blob[p + 14..p + 17].copy_from_slice(&[30, 60, 95]);
            put_u16(&mut blob, p + 18, 55 * 32);
            put_u16(&mut blob, p + 20, 1100);
            put_u16(&mut blob, p + 22, 70 * 32);
            put_u16(&mut blob, p + 24, 2200);
            put_u16(&mut blob, p + 26, 85 * 32);
            put_u16(&mut blob, p + 28, 3300);
            put_u16(&mut blob, p + 30, 43 * 32);
            put_u16(&mut blob, p + 32, 50 * 32);
            put_u32(&mut blob, p + 34, 50_000);
            put_u32(&mut blob, p + 38, 100_000);
            put_u16(&mut blob, p + 42, 61);
            put_u16(&mut blob, p + 44, 5000);
            blob[p + 46] = 0;
            blob[p + FAN_POLICY_FLAG_OFFSET] = 0x17;

            let m = fan_mapping_offset + FAN_TABLES[2].header_size + i * FAN_TABLES[2].entry_size;
            blob[m] = if active { 1 } else { 0 };
            blob[m + 1] = i as u8;

            let ctrl = fan_control_offset + FAN_TABLES[3].header_size + i * FAN_TABLES[3].entry_size;
            blob[ctrl] = if active { 1 } else { 0 };
            blob[ctrl + 2] = i as u8;
            blob[ctrl + 5] = 0x30 | (1u8 << i);

            let spd = fan_speed_offset + FAN_TABLES[4].header_size + i * FAN_TABLES[4].entry_size;
            blob[spd] = if active { 1 } else { 0 };
            blob[spd + 1] = i as u8;
            put_u16(&mut blob, spd + 2, 2400);
        }
        // Extra curves 4 and 5
        for (idx, pol_idx) in [4usize, 5].into_iter().enumerate() {
            let p = fan_policy_offset + FAN_TABLES[1].header_size + pol_idx * FAN_TABLES[1].entry_size;
            blob[p] = 1;
            blob[p + 1] = if idx == 0 { 0 } else { 2 };
            blob[p + 14..p + 17].copy_from_slice(&[30, 65, 90]);
            put_u16(&mut blob, p + 18, 92 * 32);
            put_u16(&mut blob, p + 20, 1200);
            put_u16(&mut blob, p + 22, 98 * 32);
            put_u16(&mut blob, p + 24, 2400);
            put_u16(&mut blob, p + 26, 104 * 32);
            put_u16(&mut blob, p + 28, 3200);
            put_u16(&mut blob, p + 30, 60 * 32);
            put_u16(&mut blob, p + 32, 70 * 32);
            put_u32(&mut blob, p + 34, 50_000);
            put_u32(&mut blob, p + 38, 100_000);
            put_u16(&mut blob, p + 42, 61);
            put_u16(&mut blob, p + 44, 5000);
            blob[p + 46] = 0;
            blob[p + FAN_POLICY_FLAG_OFFSET] = 0x07;
        }

        // Obj 0x1B: Thermal policy table (P+0x50, v0x20, hs 12, es 48, 3 entries)
        let thermal_offset = npds_start + 0x3E00;
        put_u32(&mut blob, bit_p_data + 0x50, virt(thermal_offset));
        blob[thermal_offset..thermal_offset + 4].copy_from_slice(&[0x20, 12, 48, 3]);
        let t0 = thermal_offset + 12;
        blob[t0] = 1;
        blob[t0 + 1] = 1;
        put_i16(&mut blob, t0 + 2, 90 * 32);
        put_i16(&mut blob, t0 + 4, 90 * 32);
        put_i16(&mut blob, t0 + 6, 90 * 32);
        objects.push((0x1B, thermal_offset, 0x0100));

        // Obj 0x26: Factory clock record (P+0x98)
        let factory_offset = npds_start + 0x4000;
        put_u32(&mut blob, bit_p_data + 0x98, virt(factory_offset));
        blob[factory_offset..factory_offset + 7].copy_from_slice(&FACTORY_CLOCK_HEADER);
        // A0: flag 1, +120000 kHz; A1: flag 0, 0; B0: flag 0, 0; B1: flag 1, 2655000 kHz
        blob[factory_offset + 7] = 1;
        put_i32(&mut blob, factory_offset + 8, 120_000);
        blob[factory_offset + 22] = 1;
        put_u32(&mut blob, factory_offset + 23, 2_655_000);
        objects.push((0x26, factory_offset, 0x0100));

        // Obj 0x60 / 0x61: PERF_CF controller & policy tables
        let perf_cf_ctrl_offset = npds_start + 0x4200;
        put_u32(&mut blob, bit_p_data + 0xA8, virt(perf_cf_ctrl_offset));
        blob[perf_cf_ctrl_offset..perf_cf_ctrl_offset + 4].copy_from_slice(&[0x10, 6, 57, 4]);
        let stock_cf: [(u8, u32, u32, u8, u8); 3] = [
            (0, 0x0666, 0x0C00, 1, 9),
            (2, 0x0851, 0x0A3D, 1, 4),
            (4, 0x0A66, 0x0D9A, 1, 9),
        ];
        for (i, &(dom, tgt, jmp, up, down)) in stock_cf.iter().enumerate() {
            let e = perf_cf_ctrl_offset + 6 + i * 57;
            blob[e] = 1;
            put_u32(&mut blob, e + 3, tgt);
            put_u32(&mut blob, e + 7, jmp);
            blob[e + 19] = dom;
            blob[e + 20] = up;
            blob[e + 21] = down;
        }
        objects.push((PERF_CF_CONTROLLERS.owner, perf_cf_ctrl_offset, 0x0200));

        let perf_cf_pol_offset = npds_start + 0x4500;
        put_u32(&mut blob, bit_p_data + 0xAC, virt(perf_cf_pol_offset));
        blob[perf_cf_pol_offset..perf_cf_pol_offset + 5].copy_from_slice(&[0x10, 5, 10, 2, 0]);
        let pol0 = perf_cf_pol_offset + 5;
        blob[pol0] = 0x81; // active + kind 1
        put_u32(&mut blob, pol0 + 6, 0x0000_2007); // controllers 0, 1, 2, 13
        objects.push((PERF_CF_POLICIES.owner, perf_cf_pol_offset, 0x0100));

        // LPWR tables (all 8)
        let mut lpwr_offsets = Vec::new();
        let mut cursor = npds_start + 0x4700;
        for spec in &LPWR_TABLES {
            put_u32(&mut blob, bit_p_data + spec.pointer, virt(cursor));
            blob[cursor] = 0x10;
            blob[cursor + 1] = spec.header_size as u8;
            blob[cursor + 2] = spec.entry_size as u8;
            blob[cursor + 3] = 5;
            if spec.name == "difr" {
                put_u16(&mut blob, cursor + 5, 1000);
                put_u16(&mut blob, cursor + 7, 15);
                put_u16(&mut blob, cursor + 9, 15);
            } else if spec.name == "gr_rg" {
                put_u16(&mut blob, cursor + 5, 50);
            }
            for i in 0..5usize {
                let e = cursor + spec.header_size + i * spec.entry_size;
                match spec.name {
                    "gr_pg" => put_u32(&mut blob, e, if i < 2 { 0xFFFF_FEFF } else { 0xFFFF_FE00 }),
                    "ms" => put_u32(&mut blob, e, if i < 3 { 0xFFFF_F0FF } else { 0xFFFF_F000 }),
                    "difr" => put_u32(&mut blob, e, if i == 0 { 0xFFFF_F8FF } else { 0xFFFF_F800 }),
                    "gr_rg" => blob[e] = if i == 0 { 0xFF } else { 0xFC },
                    _ => put_u16(&mut blob, e, 0x0001),
                }
            }
            objects.push((spec.owner, cursor, 0x0100));
            lpwr_offsets.push((spec.name, cursor, spec.owner));
            cursor += 0x0100;
        }

        Self {
            device,
            blob,
            legacy_start,
            legacy_size,
            meta_start,
            meta_size,
            npds_start,
            npds_size,
            bit_p_data,
            fan_cooler_offset,
            fan_policy_offset,
            fan_mapping_offset,
            fan_control_offset,
            fan_speed_offset,
            thermal_offset,
            factory_offset,
            perf_cf_ctrl_offset,
            perf_cf_pol_offset,
            lpwr_offsets,
            objects,
        }
    }

    fn finalize(&mut self) -> BiosImage {
        // Legacy object directory at legacy + 0x0300, digest at legacy + 0x0209
        let ldir = self.legacy_start + 0x0300;
        let rail_count = self.blob[0x0B00 + 3] as usize;
        let lspecs: [(u32, usize, usize); 3] = [
            (0xFA, self.legacy_start + 0x0580, 0x80),
            (0xBD, self.legacy_start + 0x0600, 0x80),
            (0x21, 0x0B00, 5 + rail_count * 0x41),
        ];
        let lbase = ldir + 16 + lspecs.len() * 60;
        put_u32(&mut self.blob, ldir, 3);
        put_u32(&mut self.blob, ldir + 4, 16);
        put_u32(&mut self.blob, ldir + 8, lspecs.len() as u32);
        put_u32(&mut self.blob, ldir + 12, u32::from(self.device));
        for (idx, &(oid, abs, size)) in lspecs.iter().enumerate() {
            let h = ldir + 16 + idx * 60;
            put_u32(&mut self.blob, h, oid);
            put_u32(&mut self.blob, h + 4, (abs - lbase) as u32);
            put_u32(&mut self.blob, h + 8, size as u32);
            let digest = sha384_bytes(&self.blob[abs..abs + size]);
            self.blob[h + 12..h + 60].copy_from_slice(&digest);
        }
        let ldir_digest = sha384_bytes(&self.blob[ldir..lbase]);
        self.blob[ldir - 0xF7..ldir - 0xF7 + 48].copy_from_slice(&ldir_digest);

        // Main object directory at meta + 0x0300, digest at meta + 0x0209
        let dir = self.meta_start + 0x0300;
        let count = self.objects.len();
        let data_base = dir + 16 + count * 60;
        put_u32(&mut self.blob, dir, 3);
        put_u32(&mut self.blob, dir + 4, 16);
        put_u32(&mut self.blob, dir + 8, count as u32);
        put_u32(&mut self.blob, dir + 12, u32::from(self.device));
        for (idx, &(id, abs, size)) in self.objects.iter().enumerate() {
            let e = dir + 16 + idx * 60;
            put_u32(&mut self.blob, e, id);
            put_u32(&mut self.blob, e + 4, (abs - data_base) as u32);
            put_u32(&mut self.blob, e + 8, size as u32);
            let digest = sha384_bytes(&self.blob[abs..abs + size]);
            self.blob[e + 12..e + 60].copy_from_slice(&digest);
        }
        let dir_digest = sha384_bytes(&self.blob[dir..data_base]);
        self.blob[dir - 0xF7..dir - 0xF7 + 48].copy_from_slice(&dir_digest);

        fix_checksum(&mut self.blob[self.legacy_start..self.legacy_start + self.legacy_size]);
        fix_checksum(&mut self.blob[self.meta_start..self.meta_start + self.meta_size]);
        fix_checksum(&mut self.blob[self.npds_start..self.npds_start + self.npds_size]);
        from_bytes(&self.blob, "synthetic-gb20x.rom")
    }
}

// ---------------------------------------------------------------------------
// Synthetic legacy TableRom builder (Ada, Ampere, Turing)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
struct SyntheticLegacy {
    family: Family,
    device: u16,
    legacy: Vec<u8>,
    data: Vec<u8>,
    duplicate_chains: usize,
    fan_cooler_rel: usize,
    fan_policy_rel: usize,
    fan_control_rel: usize,
    fan_speed_rel: usize,
    clocks_rel: usize,
    thermal_rel: usize,
    factory_rel: usize,
    perf_cf_ctrl_rel: usize,
    perf_cf_pol_rel: usize,
    lpwr_rels: Vec<(&'static str, usize)>,
}

impl SyntheticLegacy {
    fn new(family: Family, device: u16, version_str: &[u8; 14]) -> Self {
        let legacy_size = 0x2000usize;
        let data_size = 0x8000usize;
        let mut legacy = vec![0u8; legacy_size];
        let mut data = vec![0u8; data_size];

        // Legacy PCIR
        legacy[0] = 0x55;
        legacy[1] = 0xAA;
        put_u16(&mut legacy, 0x18, 0x40);
        legacy[0x40..0x44].copy_from_slice(b"PCIR");
        put_u16(&mut legacy, 0x44, 0x10DE);
        put_u16(&mut legacy, 0x46, device);
        put_u16(&mut legacy, 0x4A, 0x18);
        put_u16(&mut legacy, 0x50, (legacy_size / 512) as u16);
        legacy[0x54] = 0x00;
        legacy[0x55] = 0x00;
        legacy[0x80..0x8E].copy_from_slice(version_str);
        legacy[legacy_size - 16..legacy_size - 1].fill(0xFF);

        // Data NPDS (0xE0, last)
        data[0] = b'V';
        data[1] = b'N';
        put_u16(&mut data, 0x18, 0x40);
        data[0x40..0x44].copy_from_slice(b"NPDS");
        put_u16(&mut data, 0x44, 0x10DE);
        put_u16(&mut data, 0x46, device);
        put_u16(&mut data, 0x4A, 0x18);
        put_u16(&mut data, 0x50, (data_size / 512) as u16);
        data[0x54] = 0xE0;
        data[0x55] = 0x80;
        data[data_size - 16..data_size - 1].fill(0xFF);

        // BIT header ('P' and 'C')
        let bit_at = 0x0100usize;
        let bit_p = 0x0200usize;
        let bit_c = 0x0380usize;
        legacy[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
        legacy[bit_at + 7] = 1;
        legacy[bit_at + 8] = 12;
        legacy[bit_at + 9] = 6;
        legacy[bit_at + 10] = 2;
        let bsum = legacy[bit_at..bit_at + 11]
            .iter()
            .fold(0u8, |acc, &x| acc.wrapping_add(x));
        legacy[bit_at + 11] = 0u8.wrapping_sub(bsum);
        legacy[bit_at + 12] = b'P';
        legacy[bit_at + 13] = 2;
        put_u16(&mut legacy, bit_at + 14, 0x0100);
        put_u16(&mut legacy, bit_at + 16, bit_p as u16);
        legacy[bit_at + 18] = b'C';
        legacy[bit_at + 19] = 2;
        put_u16(&mut legacy, bit_at + 20, 0x0024);
        put_u16(&mut legacy, bit_at + 22, bit_c as u16);

        // Rail table + VFE table inside data image
        let rail_rel = 0x0200usize;
        let vfe_rel = 0x0400usize;
        put_u32(&mut legacy, bit_p + 0x68, (legacy_size + rail_rel) as u32);
        put_u32(&mut legacy, bit_p + 0x20, (legacy_size + vfe_rel) as u32);

        match family {
            Family::Ada => {
                data[rail_rel..rail_rel + 5].copy_from_slice(&ADA_RAIL_HEADER);
                let r = rail_rel + 5;
                data[r + 4] = 0xFF;
                data[r + 5] = 0xFF;
                data[r + 6] = 0xFF;
                data[r + 7] = 0xFF;
                data[r + 11] = 0xFF;

                data[vfe_rel..vfe_rel + 5].copy_from_slice(&ADA_VFE_PREFIX);
                data[vfe_rel + 5] = 8; // eq count
                let eq_base = vfe_rel + 0x0B + 0x19 * 0x32;
                let root = eq_base + 2 * 25;
                data[root] = 3;
                data[root + 1] = 4;
                data[root + 2] = 0xFF;
                data[root + 15] = 0;
                data[root + 16] = 1;
                data[root + 23] = 1;
                data[root + 24] = 0xFF;
                for i in 0..2usize {
                    let a = eq_base + i * 25;
                    data[a] = 1;
                    data[a + 2] = 0xFF;
                    data[a + 23] = 1;
                    data[a + 24] = 0xFF;
                }
                let free = vfe_free_slot(25);
                for i in 3..8usize {
                    let a = eq_base + i * 25;
                    data[a..a + 25].copy_from_slice(&free);
                }
            }
            Family::Ampere => {
                data[rail_rel..rail_rel + 5].copy_from_slice(&AMPERE_RAIL_HEADERS[0].0);
                let r = rail_rel + 5;
                data[r + 4] = 0xFF;
                data[r + 5] = 0xFF;
                data[r + 6] = 0xFF;
                data[r + 7] = 0xFF;
                data[r + 11] = 0xFF;

                data[vfe_rel..vfe_rel + 5].copy_from_slice(&AMPERE_VFE_PREFIX);
                data[vfe_rel + 5] = 8;
                let eq_base = vfe_rel + 0x09 + 0x19 * 0x32;
                let root = eq_base + 2 * 24;
                data[root] = 3;
                data[root + 1] = 4;
                data[root + 2] = 0xFF;
                data[root + 15] = 0;
                data[root + 16] = 1;
                data[root + 23] = 1;
                for i in 0..2usize {
                    let a = eq_base + i * 24;
                    data[a] = 1;
                    data[a + 2] = 0xFF;
                    data[a + 23] = 1;
                }
                let free = vfe_free_slot(24);
                for i in 3..8usize {
                    let a = eq_base + i * 24;
                    data[a..a + 24].copy_from_slice(&free);
                }
            }
            Family::Turing => {
                data[rail_rel..rail_rel + 5].copy_from_slice(&TURING_RAIL_HEADER);
                let r = rail_rel + 5;
                data[r + 4] = 0xFF;
                data[r + 5] = 0xFF;
                data[r + 6] = 0xFF;
                data[r + 8] = 0xFF;
                data[r + 9] = 0xFF;
                data[r + 10] = 0xFF;

                data[vfe_rel..vfe_rel + 5].copy_from_slice(&TURING_VFE_PREFIX);
                data[vfe_rel + 5] = 4;
            }
            _ => unreachable!(),
        }

        // Clocks table (C+8) + clock programming table (C+0x0C)
        let clocks_rel = if family == Family::Turing { 0x0600 } else { 0x1400 };
        if family == Family::Turing {
            put_u32(&mut legacy, bit_c + 0x08, clocks_rel as u32);
            legacy[clocks_rel..clocks_rel + 9].copy_from_slice(&TURING_CLOCK_HEADER);
            for (i, &(name, usage, ordering)) in TURING_CLOCK_ROWS.iter().enumerate() {
                let r = clocks_rel + 9 + i * 11;
                legacy[r] = usage;
                if usage == 1 {
                    put_i16(&mut legacy, r + 3, -1000);
                    put_i16(&mut legacy, r + 5, if name == "DRAM" { 3000 } else { 1000 });
                }
                legacy[r + 7] = ordering;
                legacy[r + 8] = 0;
                legacy[r + 9..r + 11].copy_from_slice(&[0xFF, 0xFF]);
            }
        } else {
            put_u32(&mut legacy, bit_c + 0x08, (legacy_size + clocks_rel) as u32);
            let (hs, es, subsize) = if family == Family::Ada {
                data[clocks_rel..clocks_rel + 9].copy_from_slice(&ADA_CLOCK_HEADER);
                (0x0Dusize, 0x0Fusize, 1usize)
            } else {
                data[clocks_rel..clocks_rel + 9]
                    .copy_from_slice(&[0x40, 0x0B, 0x0D, 0x0A, 0x03, 0x01, 0x03, 0xE8, 0x03]);
                (0x0Busize, 0x0Dusize, 1usize)
            };
            let stride = es + 3 * subsize;
            for (i, &(name, usage, ordering, mut rail)) in ADA_CLOCK_ROWS.iter().enumerate() {
                if family == Family::Ampere && name == "VID" {
                    rail = 2;
                }
                let r = clocks_rel + hs + i * stride;
                data[r] = usage;
                let (first, last) = match name {
                    "GPC" => (0u8, 0u8),
                    "DRAM" => (1u8, 5u8),
                    _ => (6u8, 6u8),
                };
                data[r + 1] = first;
                data[r + 2] = last;
                put_i16(&mut data, r + 3, -1000);
                put_i16(&mut data, r + 5, if name == "DRAM" { 3000 } else { 1000 });
                data[r + 7] = ordering;
                data[r + 8] = 0;
                data[r + 9..r + 11].copy_from_slice(&[0xFF, 0xFF]);
                data[r + es] = rail;
                if usage == 1 && rail == 1 {
                    data[r + es + 1] = first;
                    data[r + es + 2] = last;
                }
            }
            // C+0x20 points right after clocks table
            put_u32(
                &mut legacy,
                bit_c + 0x20,
                (legacy_size + clocks_rel + hs + stride * 10) as u32,
            );

            // Clock programming table (C+0x0C, v0x40)
            let prog_rel = 0x1600usize;
            put_u32(&mut legacy, bit_c + 0x0C, (legacy_size + prog_rel) as u32);
            let prog_es = if family == Family::Ada { 15usize } else { 13usize };
            data[prog_rel..prog_rel + 8].copy_from_slice(&[0x40, 8, prog_es as u8, 8, 0, 0, 0, 0]);
            // Entry 0: GPC root VFE eq 2
            let gpc_e = prog_rel + 8;
            data[gpc_e] = 0x01;
            data[gpc_e + 3] = 2;
            // Entries 1..=5: DRAM points 405, 810, 5001, 7001, 9501 MHz
            let pts: [(u8, u16); 5] = [(0x03, 405), (0x03, 810), (0x03, 5001), (0x03, 7001), (0x13, 9501)];
            for (k, &(fl, mhz)) in pts.iter().enumerate() {
                let e = prog_rel + 8 + (1 + k) * prog_es;
                data[e] = fl;
                put_u16(&mut data, e + 1, mhz);
            }
        }

        // Fan tables
        let fan_cooler_rel = 0x2000usize;
        let fan_policy_rel = 0x2100usize;
        let fan_mapping_rel = 0x2400usize;
        let fan_control_rel = 0x2500usize;
        let fan_speed_rel = 0x2600usize;
        if family == Family::Turing {
            let rels = [fan_cooler_rel, fan_policy_rel, fan_mapping_rel];
            for (spec, &rel) in TURING_FAN_TABLES.iter().zip(rels.iter()) {
                put_u32(&mut legacy, bit_p + spec.pointer, (legacy_size + rel) as u32);
                data[rel..rel + 4].copy_from_slice(&spec.header);
            }
            data[fan_cooler_rel + 4..fan_cooler_rel + 6].copy_from_slice(&[0, 0xFF]);
            data[fan_policy_rel + 4..fan_policy_rel + 6].copy_from_slice(&[0, 0xFF]);
            let c0 = fan_cooler_rel + 6;
            data[c0] = 2;
            data[c0 + 2] = 30;
            data[c0 + 3] = 100;
            put_u32(&mut data, c0 + 11, 27_000);
            put_u16(&mut data, c0 + 14, 1000);
            put_u16(&mut data, c0 + 16, 3000);
            let p0 = fan_policy_rel + 6;
            data[p0] = 1;
            data[p0 + 2] = 0;
            data[p0 + 9..p0 + 17].copy_from_slice(&TURING_POLICY_BYTES);
            // Shifted by +3: levels at +17..+20, points at +21..+33
            data[p0 + 17..p0 + 20].copy_from_slice(&[35, 65, 95]);
            put_u16(&mut data, p0 + 21, 50 * 32);
            put_u16(&mut data, p0 + 23, 1200);
            put_u16(&mut data, p0 + 25, 70 * 32);
            put_u16(&mut data, p0 + 27, 2000);
            put_u16(&mut data, p0 + 29, 85 * 32);
            put_u16(&mut data, p0 + 31, 2800);
            let m0 = fan_mapping_rel + 4;
            data[m0] = 1;
            data[m0 + 1] = 0;
        } else {
            let rels = [
                fan_cooler_rel,
                fan_policy_rel,
                fan_mapping_rel,
                fan_control_rel,
                fan_speed_rel,
            ];
            for (spec, &rel) in ADA_FAN_TABLES.iter().zip(rels.iter()) {
                put_u32(&mut legacy, bit_p + spec.pointer, (legacy_size + rel) as u32);
                data[rel..rel + 4].copy_from_slice(&spec.header);
            }
            data[fan_cooler_rel + 4..fan_cooler_rel + 6].copy_from_slice(&[0, 0xFF]);
            // Channel 0 active, channel 1 disabled
            let c0 = fan_cooler_rel + 6;
            data[c0] = 2;
            data[c0 + 2] = 30;
            data[c0 + 3] = 100;
            data[c0 + 4] = 1;
            put_u32(&mut data, c0 + 11, 25_000);
            put_u16(&mut data, c0 + 14, 1000);
            put_u16(&mut data, c0 + 16, 3500);
            let p0 = fan_policy_rel + 4;
            data[p0] = 1;
            data[p0 + 1] = 0;
            data[p0 + 14..p0 + 17].copy_from_slice(&[35, 65, 95]);
            put_u16(&mut data, p0 + 18, 55 * 32);
            put_u16(&mut data, p0 + 20, 1200);
            put_u16(&mut data, p0 + 22, 70 * 32);
            put_u16(&mut data, p0 + 24, 2200);
            put_u16(&mut data, p0 + 26, 85 * 32);
            put_u16(&mut data, p0 + 28, 3200);
            put_u16(&mut data, p0 + 30, 40 * 32);
            put_u16(&mut data, p0 + 32, 50 * 32);
            put_u32(&mut data, p0 + 34, 30_000);
            put_u32(&mut data, p0 + 38, 100_000);
            put_u16(&mut data, p0 + 42, 61);
            put_u16(&mut data, p0 + 44, 5000);
            data[p0 + 46] = 0;
            data[p0 + FAN_POLICY_FLAG_OFFSET] = 0x17;
            let m0 = fan_mapping_rel + 4;
            data[m0] = 1;
            data[m0 + 1] = 0;
            let ctrl0 = fan_control_rel + 4;
            data[ctrl0] = 1;
            data[ctrl0 + 2] = 0;
            data[ctrl0 + 5] = 0x0D; // entries 0, 2, 3
            let spd0 = fan_speed_rel + 4;
            data[spd0] = 1;
            data[spd0 + 1] = 0;
            put_u16(&mut data, spd0 + 2, 2200);

            // Extra curves at policy entries 2 and 3
            for (k, pol_idx) in [2usize, 3].into_iter().enumerate() {
                let p = fan_policy_rel + 4 + pol_idx * 0x33;
                data[p] = 1;
                data[p + 1] = if k == 0 {
                    1
                } else if family == Family::Ada {
                    7
                } else {
                    9
                };
                data[p + 14..p + 17].copy_from_slice(&[35, 65, 90]);
                put_u16(&mut data, p + 18, 92 * 32);
                put_u16(&mut data, p + 20, 1200);
                put_u16(&mut data, p + 22, 98 * 32);
                put_u16(&mut data, p + 24, 2200);
                put_u16(&mut data, p + 26, 104 * 32);
                put_u16(&mut data, p + 28, 3200);
                put_u16(&mut data, p + 30, 50 * 32);
                put_u16(&mut data, p + 32, 70 * 32);
                put_u32(&mut data, p + 34, 30_000);
                put_u32(&mut data, p + 38, 100_000);
                put_u16(&mut data, p + 42, 61);
                put_u16(&mut data, p + 44, 5000);
                data[p + 46] = 0;
                data[p + FAN_POLICY_FLAG_OFFSET] = 0x07;
            }
        }

        // Thermal policy table (P+0x50, v0x10)
        let thermal_rel = 0x2800usize;
        put_u32(&mut legacy, bit_p + 0x50, (legacy_size + thermal_rel) as u32);
        let t_hs = if family == Family::Ada { 0x0Busize } else { 0x0Ausize };
        data[thermal_rel..thermal_rel + 4].copy_from_slice(&[0x10, t_hs as u8, 0x28, 3]);
        data[thermal_rel + 4] = 0xFF;
        data[thermal_rel + 5] = 0xFF;
        data[thermal_rel + 6] = 0xFF;
        data[thermal_rel + 9] = 0; // max_temp_index = 0
        let te0 = thermal_rel + t_hs;
        data[te0] = 1;
        data[te0 + 1] = 0;
        put_i16(&mut data, te0 + 2, 90 * 32);
        put_i16(&mut data, te0 + 4, 90 * 32);
        put_i16(&mut data, te0 + 6, 90 * 32);

        // Factory clock record (P+0x98)
        let factory_rel = 0x2A00usize;
        put_u32(&mut legacy, bit_p + 0x98, (legacy_size + factory_rel) as u32);
        let f_hs = if family == Family::Turing {
            data[factory_rel..factory_rel + 6].copy_from_slice(&[0x10, 0x06, 0x05, 0x02, 0x05, 0x02]);
            6usize
        } else {
            data[factory_rel..factory_rel + 7].copy_from_slice(&[0x10, 0x07, 0x05, 0x02, 0x05, 0x02, 0x00]);
            7usize
        };
        data[factory_rel + f_hs] = 1;
        put_i32(&mut data, factory_rel + f_hs + 1, 45_000);
        data[factory_rel + f_hs + 15] = 1;
        put_u32(&mut data, factory_rel + f_hs + 16, 2_550_000);

        // PERF_CF tables (P+0xA8, P+0xAC)
        let perf_cf_ctrl_rel = 0x2C00usize;
        let perf_cf_pol_rel = 0x2E00usize;
        put_u32(&mut legacy, bit_p + 0xA8, (legacy_size + perf_cf_ctrl_rel) as u32);
        put_u32(&mut legacy, bit_p + 0xAC, (legacy_size + perf_cf_pol_rel) as u32);
        let c_es = match family {
            Family::Turing => 24usize,
            Family::Ampere => 32usize,
            Family::Ada => 49usize,
            _ => unreachable!(),
        };
        data[perf_cf_ctrl_rel..perf_cf_ctrl_rel + 4].copy_from_slice(&[0x10, 6, c_es as u8, 4]);
        let legacy_cf: [(u8, u32, u32, u8, u8); 3] = [
            (0, 0x0666, 0x0C00, 1, 9),
            (2, 0x0A66, 0x0CCC, 1, 4),
            (5, 0x0A66, 0x0D9A, 1, 9),
        ];
        for (i, &(dom, tgt, jmp, up, down)) in legacy_cf.iter().enumerate() {
            let e = perf_cf_ctrl_rel + 6 + i * c_es;
            data[e] = 1;
            put_u32(&mut data, e + 3, tgt);
            put_u32(&mut data, e + 7, jmp);
            data[e + 19] = dom;
            data[e + 20] = up;
            data[e + 21] = down;
        }
        data[perf_cf_pol_rel..perf_cf_pol_rel + 5].copy_from_slice(&[0x10, 5, 10, 2, 0]);
        data[perf_cf_pol_rel + 5] = 0x81;
        put_u32(&mut data, perf_cf_pol_rel + 11, 0x0000_0007);

        // LPWR tables
        let mut lpwr_rels = Vec::new();
        let mut cur = 0x3000usize;
        for spec in &LEGACY_LPWR_TABLES {
            let include = match family {
                Family::Turing => matches!(spec.name, "gr_pg" | "ms"),
                Family::Ampere => matches!(spec.name, "gr_pg" | "ms" | "gr_rg"),
                Family::Ada => true,
                _ => false,
            };
            if !include {
                continue;
            }
            put_u32(&mut legacy, bit_p + spec.pointer, (legacy_size + cur) as u32);
            data[cur] = 0x10;
            data[cur + 1] = spec.header_size as u8;
            data[cur + 2] = spec.entry_size as u8;
            data[cur + 3] = 5;
            if spec.name == "difr" {
                put_u16(&mut data, cur + 5, 1000);
                put_u16(&mut data, cur + 7, 15);
                put_u16(&mut data, cur + 9, 15);
            } else if spec.name == "gr_rg" {
                put_u16(&mut data, cur + 5, 500);
            }
            for i in 0..5usize {
                let e = cur + spec.header_size + i * spec.entry_size;
                match (family, spec.name) {
                    (Family::Turing, "gr_pg") => {
                        put_u32(
                            &mut data,
                            e,
                            if matches!(i, 0 | 1 | 4) {
                                0xFFFF_FFE7
                            } else {
                                0xFFFF_FFE6
                            },
                        );
                    }
                    (Family::Turing, "ms") => {
                        put_u32(&mut data, e, if i < 2 { 0xFFFF_FFED } else { 0xFFFF_FFEC });
                    }
                    (_, "gr_pg") => {
                        put_u32(&mut data, e, if i < 2 { 0xFFFF_FF81 } else { 0xFFFF_FF80 });
                    }
                    (_, "ms") => {
                        put_u32(&mut data, e, if i < 2 { 0xFFFF_FC01 } else { 0xFFFF_FC00 });
                    }
                    (_, "gr_rg") => {
                        data[e] = if i < 2 { 0xFF } else { 0xFE };
                    }
                    (_, "difr") => {
                        put_u32(&mut data, e, if i == 0 { 0xFFFF_FFFF } else { 0xFFFF_FFFE });
                    }
                    _ => {}
                }
            }
            lpwr_rels.push((spec.name, cur));
            cur += 0x0100;
        }

        Self {
            family,
            device,
            legacy,
            data,
            duplicate_chains: 1,
            fan_cooler_rel,
            fan_policy_rel,
            fan_control_rel,
            fan_speed_rel,
            clocks_rel,
            thermal_rel,
            factory_rel,
            perf_cf_ctrl_rel,
            perf_cf_pol_rel,
            lpwr_rels,
        }
    }

    fn finalize(&mut self) -> BiosImage {
        let mut efi = vec![0u8; 0x0400];
        efi[0] = 0x55;
        efi[1] = 0xAA;
        put_u16(&mut efi, 0x18, 0x40);
        efi[0x40..0x44].copy_from_slice(b"PCIR");
        put_u16(&mut efi, 0x44, 0x10DE);
        put_u16(&mut efi, 0x46, self.device);
        put_u16(&mut efi, 0x4A, 0x18);
        let efi_blocks = (efi.len() / 512) as u16;
        put_u16(&mut efi, 0x50, efi_blocks);
        efi[0x54] = 0x03;
        efi[0x55] = 0x00;
        fix_checksum(&mut efi);
        fix_checksum(&mut self.legacy);
        fix_checksum(&mut self.data);
        let mut chain = Vec::with_capacity(self.legacy.len() + efi.len() + self.data.len());
        chain.extend_from_slice(&self.legacy);
        chain.extend_from_slice(&efi);
        chain.extend_from_slice(&self.data);
        let mut full = Vec::with_capacity(chain.len() * self.duplicate_chains);
        for _ in 0..self.duplicate_chains {
            full.extend_from_slice(&chain);
        }
        from_bytes(
            &full,
            format!("synthetic-{}-{:04x}.rom", self.family.as_str(), self.device),
        )
    }
}

fn parse(img: &BiosImage) -> RomBackend {
    backend(img, true).expect("synthetic ROM should parse cleanly")
}

// ---------------------------------------------------------------------------
// 1. Fans, channel counts, limits, curves, PR #39 lower_only, HP OEM copies,
//    RTX 3050 low extra curve, Turing v0x10
// ---------------------------------------------------------------------------

#[test]
fn gb20x_fans_channels_limits_curves_and_roundtrips() {
    let mut rom = SyntheticGb20x::new(0x2B85);
    let img = rom.finalize();
    let parser = parse(&img);

    let items = fans(&img, &parser).expect("fans");
    let ch = by_key(&items, "fan_channels");
    assert!(ch.descriptor.editable);
    assert_eq!(ch.descriptor.current, Some(json!(2)));
    assert_eq!(ch.descriptor.bounds.minimum, Some(json!(1)));
    assert_eq!(ch.descriptor.bounds.maximum, Some(json!(3)));
    assert_eq!(ch.layout.len(), 3);

    let pwm = by_key(&items, "fan_pwm_frequency_hz");
    assert!(pwm.descriptor.editable);
    assert_eq!(pwm.descriptor.current, Some(json!(25000)));
    assert_eq!(pwm.offsets.len(), 3); // active 0, 1 + stored 2

    // HARDWARE_TESTED drops experimental on GB20x fan_N_max_rpm only
    let f1_max_rpm = by_key(&items, "fan_1_max_rpm");
    assert!(f1_max_rpm.descriptor.editable);
    assert_eq!(f1_max_rpm.descriptor.experimental, None);
    let f1_min_rpm = by_key(&items, "fan_1_min_rpm");
    assert_eq!(f1_min_rpm.descriptor.experimental, Some(true));

    // GB20x level max and curve point 3 level carry issue #33 note
    let f1_max_pct = by_key(&items, "fan_1_max_pct");
    assert!(f1_max_pct.descriptor.reason.as_deref().unwrap().contains("issue #33"));
    assert_eq!(f1_max_pct.descriptor.opt_in, Some(true));
    let f1_c3_pct = by_key(&items, "fan_1_curve_3_pct");
    assert!(f1_c3_pct.descriptor.reason.as_deref().unwrap().contains("issue #33"));

    // Round-trip fan_channels 2 -> 3 -> 2 restores exact bytes
    let raised = api::edit(&img, &changes_from(json!({ "fan_channels": 3 })), false).expect("raise channels");
    let restored =
        api::edit(&raised.image, &changes_from(json!({ "fan_channels": 2 })), false).expect("restore channels");
    assert_eq!(restored.blob(), img.blob());

    // Round-trip PWM + curve + limit edit
    let edited = api::edit(
        &img,
        &changes_from(json!({
            "fan_pwm_frequency_hz": 27000,
            "fan_1_max_rpm": 4000,
            "fan_1_curve_1_temp_c": 56.5,
            "fan_extra_1_curve_1_temp_c": 90.0,
        })),
        false,
    )
    .expect("fan edit");
    let p2 = parse(&edited.image);
    let items2 = fans(&edited.image, &p2).expect("fans after");
    assert_eq!(
        by_key(&items2, "fan_pwm_frequency_hz").descriptor.current,
        Some(json!(27000))
    );
    assert_eq!(by_key(&items2, "fan_1_max_rpm").descriptor.current, Some(json!(4000)));
    assert_eq!(
        by_key(&items2, "fan_1_curve_1_temp_c").descriptor.current,
        Some(json!(56.5))
    );
    assert_eq!(
        by_key(&items2, "fan_extra_1_curve_1_temp_c").descriptor.current,
        Some(json!(90.0))
    );
}

#[test]
fn ada_corrective_rpm_lower_only_and_ampere_copies_and_low_extra() {
    // Ada PR #39 corrective RPM minimum decrease: rpm_minimum 3000 > speed_rpm 2200, curve_1_rpm 3000
    let mut ada = SyntheticLegacy::new(Family::Ada, 0x2684, b"95.02.3C.00.01");
    ada.duplicate_chains = 2;
    let c0 = ada.fan_cooler_rel + 6;
    put_u16(&mut ada.data, c0 + 14, 3000); // min rpm > speed_rpm (2200)
    put_u16(&mut ada.data, c0 + 16, 4000);
    let p0 = ada.fan_policy_rel + 4;
    put_u16(&mut ada.data, p0 + 20, 3000);
    put_u16(&mut ada.data, p0 + 24, 3400);
    put_u16(&mut ada.data, p0 + 28, 3800);
    let img = ada.finalize();
    let parser = parse(&img);
    let items = fans(&img, &parser).expect("ada fans");
    let min_rpm = by_key(&items, "fan_1_min_rpm");
    assert!(min_rpm.descriptor.editable);
    assert_eq!(min_rpm.descriptor.experimental, None); // HARDWARE_TESTED on Ada
    assert_eq!(min_rpm.descriptor.bounds.maximum, Some(json!(2200)));
    assert_eq!(min_rpm.offsets.len(), 2); // duplicated across 2 chains
    assert!(min_rpm
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("stored above the speed-table value"));

    // Ampere HP OEM policy copy: disabled channel 1 policy is exact copy of channel 0 policy
    let mut hp = SyntheticLegacy::new(Family::Ampere, 0x2503, b"94.06.14.00.01");
    let pol0 = hp.fan_policy_rel + 4;
    let pol1 = hp.fan_policy_rel + 4 + 0x33;
    let copy_bytes = hp.data[pol0..pol0 + 0x33].to_vec();
    hp.data[pol1..pol1 + 0x33].copy_from_slice(&copy_bytes);
    let hp_img = hp.finalize();
    let hp_parser = parse(&hp_img);
    let hp_fans = fans(&hp_img, &hp_parser).expect("hp fans");
    let hp_ch = by_key(&hp_fans, "fan_channels");
    assert!(!hp_ch.descriptor.editable);
    assert!(hp_ch
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("keeps a copy of an active channel's fan policy entry"));
    let hp_c1 = by_key(&hp_fans, "fan_1_curve_1_rpm");
    assert!(hp_c1.descriptor.editable);
    assert_eq!(hp_c1.descriptor.experimental, None); // HARDWARE_TESTED on Ampere
    assert_eq!(hp_c1.offsets.len(), 2); // original + policy mirror copy
    assert_eq!(
        hp_c1.descriptor.extra_get("fan_policy_copies"),
        Some(&json!([{ "entry": 1, "copy_of": 0 }]))
    );

    // Ampere RTX 3050 low extra curve: policy entry 1 enabled and in control 0 mask (0x03)
    let mut low_extra = SyntheticLegacy::new(Family::Ampere, 0x2507, b"94.06.39.00.01");
    let pol1_le = low_extra.fan_policy_rel + 4 + 0x33;
    let pol2_le = low_extra.fan_policy_rel + 4 + 2 * 0x33;
    let pol3_le = low_extra.fan_policy_rel + 4 + 3 * 0x33;
    let extra_bytes = low_extra.data[pol2_le..pol2_le + 0x33].to_vec();
    low_extra.data[pol1_le..pol1_le + 0x33].copy_from_slice(&extra_bytes);
    low_extra.data[pol2_le] = 0;
    low_extra.data[pol3_le] = 0;
    low_extra.data[low_extra.fan_control_rel + 4 + 5] = 0x03;
    let le_img = low_extra.finalize();
    let le_parser = parse(&le_img);
    let le_fans = fans(&le_img, &le_parser).expect("low extra fans");
    assert!(!by_key(&le_fans, "fan_channels").descriptor.editable);
    assert!(by_key(&le_fans, "fan_channels")
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("extra fan curve"));
    let extra_t1 = by_key(&le_fans, "fan_extra_1_curve_1_temp_c");
    assert!(extra_t1.descriptor.editable);
    assert_eq!(extra_t1.descriptor.extra_usize("fan_policy"), Some(1));
}

#[test]
fn turing_v0x10_fans_and_zero_rpm_omissions() {
    let mut tur = SyntheticLegacy::new(Family::Turing, 0x1E07, b"90.02.17.00.01");
    let img = tur.finalize();
    let parser = parse(&img);

    let items = fans(&img, &parser).expect("turing fans");
    assert!(!by_key(&items, "fan_channels").descriptor.editable);
    assert!(by_key(&items, "fan_channels")
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("Turing fan policy"));
    assert!(by_key(&items, "fan_pwm_frequency_hz").descriptor.editable);
    assert!(by_key(&items, "fan_1_curve_1_temp_c").descriptor.editable);

    // Zero-RPM, closed-loop, DRAM points, and GPC curve offset return empty on Turing
    assert!(fan_zero_rpm(&img, &parser).expect("turing zero_rpm").is_empty());
    assert!(fan_closed_loop(&img, &parser).expect("turing closed_loop").is_empty());
    assert!(fan_zero_rpm_temperatures(&img, &parser)
        .expect("turing zrpm temps")
        .is_empty());
    assert!(fan_zero_rpm_power(&img, &parser).expect("turing zrpm power").is_empty());
    assert!(dram_offset_points(&img, &parser)
        .expect("turing dram_points")
        .is_empty());
    assert!(gpc_curve_offset(&img, &parser).expect("turing gpc_curve").is_empty());

    // Round-trip Turing fan curve edit
    let edited = api::edit(&img, &changes_from(json!({ "fan_1_curve_1_temp_c": 52.0 })), false).expect("turing edit");
    let p2 = parse(&edited.image);
    let items2 = fans(&edited.image, &p2).expect("turing fans after");
    assert_eq!(
        by_key(&items2, "fan_1_curve_1_temp_c").descriptor.current,
        Some(json!(52.0))
    );
}

// ---------------------------------------------------------------------------
// 2. Fan zero RPM, blower templates, closed loop, zero-RPM temps & power
// ---------------------------------------------------------------------------

#[test]
fn gb20x_zero_rpm_blower_template_and_closed_loop() {
    // 1) Stock GB20x Max-Q (0x2BB4) with unset fan-stop blocks triggers WORKSTATION_FAN_STOP template
    let mut maxq = SyntheticGb20x::new(0x2BB4);
    // Single active channel (0) + extra curves (4, 5), no stored channel 2
    maxq.blob[maxq.fan_cooler_offset + 4..maxq.fan_cooler_offset + 8].copy_from_slice(&[0, 0xFF, 0xFF, 0xFF]);
    for i in 1..3usize {
        maxq.blob[maxq.fan_cooler_offset + FAN_TABLES[0].header_size + i * FAN_TABLES[0].entry_size] = 0;
        maxq.blob[maxq.fan_policy_offset + FAN_TABLES[1].header_size + i * FAN_TABLES[1].entry_size] = 0;
        maxq.blob[maxq.fan_policy_offset + FAN_TABLES[1].header_size + i * FAN_TABLES[1].entry_size + 1] = 0;
        maxq.blob[maxq.fan_mapping_offset + FAN_TABLES[2].header_size + i * FAN_TABLES[2].entry_size] = 0;
        maxq.blob[maxq.fan_control_offset + FAN_TABLES[3].header_size + i * FAN_TABLES[3].entry_size] = 0;
        maxq.blob[maxq.fan_speed_offset + FAN_TABLES[4].header_size + i * FAN_TABLES[4].entry_size] = 0;
    }
    let unset = [0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF];
    for (pol_idx, b1) in [(0usize, 1u8), (4, 0), (5, 2)] {
        let p = maxq.fan_policy_offset + FAN_TABLES[1].header_size + pol_idx * FAN_TABLES[1].entry_size;
        maxq.blob[p] = 1;
        maxq.blob[p + 1] = b1;
        maxq.blob[p + 30..p + 47].copy_from_slice(&unset);
        maxq.blob[p + 47..p + 50].copy_from_slice(&[0, 0, 0]);
        maxq.blob[p + FAN_POLICY_FLAG_OFFSET] = 0x01; // zero RPM off, bit 4 clear
    }
    let img = maxq.finalize();
    let parser = parse(&img);
    let zr = fan_zero_rpm(&img, &parser).expect("maxq zero rpm");
    let f = by_key(&zr, "fan_zero_rpm");
    assert!(f.descriptor.editable);
    assert_eq!(f.descriptor.current, Some(json!(0)));
    assert_eq!(f.descriptor.experimental, Some(true)); // template + bit4 clear force experimental
    assert_eq!(f.descriptor.extra_get("channel_bit4_clear"), Some(&json!(true)));
    let tmpl = f.descriptor.extra_get("fan_stop_template").expect("template metadata");
    assert_eq!(tmpl["state"], json!("stock"));
    assert_eq!(tmpl["donor"], json!("RTX PRO 6000 Workstation"));
    assert_eq!(f.companion.len(), 1);
    assert_eq!(f.companion[0].0, Some(1));
    assert_eq!(f.companion[0].1.len(), 3);
    // No temps/power offered while blocks are unset
    assert!(fan_zero_rpm_temperatures(&img, &parser).expect("temps").is_empty());
    assert!(fan_zero_rpm_power(&img, &parser).expect("power").is_empty());

    // Apply template (fan_zero_rpm=1) -> temps & power appear, template state becomes "copy" -> restore 0 byte-for-byte
    let on = api::edit(&img, &changes_from(json!({ "fan_zero_rpm": 1 })), false).expect("template on");
    let p_on = parse(&on.image);
    let zr_on = fan_zero_rpm(&on.image, &p_on).expect("zero rpm copy");
    let f_on = by_key(&zr_on, "fan_zero_rpm");
    assert_eq!(f_on.descriptor.current, Some(json!(1)));
    assert_eq!(
        f_on.descriptor.extra_get("fan_stop_template").unwrap()["state"],
        json!("copy")
    );
    assert_eq!(f_on.companion[0].0, Some(0));
    let temps_on = fan_zero_rpm_temperatures(&on.image, &p_on).expect("temps on");
    assert_eq!(temps_on.len(), 6);
    assert_eq!(
        by_key(&temps_on, "fan_1_zero_rpm_high_temp_c").descriptor.experimental,
        None
    ); // HARDWARE_TESTED
    let power_on = fan_zero_rpm_power(&on.image, &p_on).expect("power on");
    assert_eq!(power_on.len(), 6);
    assert_eq!(
        by_key(&power_on, "fan_1_zero_rpm_low_power_w").descriptor.current,
        Some(json!(30.0))
    );
    assert_eq!(
        by_key(&power_on, "fan_1_zero_rpm_high_power_w").descriptor.current,
        Some(json!(100.0))
    );

    let restored = api::edit(&on.image, &changes_from(json!({ "fan_zero_rpm": 0 })), false).expect("restore stock");
    assert_eq!(restored.blob(), img.blob());

    // 2) Closed-loop toggle on standard GB20x desktop -> open-loop prose appears on fans -> restore byte-for-byte
    let mut desk = SyntheticGb20x::new(0x2B85);
    let d_img = desk.finalize();
    let d_parser = parse(&d_img);
    let cl = fan_closed_loop(&d_img, &d_parser).expect("closed_loop");
    assert!(by_key(&cl, "fan_closed_loop").descriptor.editable);
    assert_eq!(by_key(&cl, "fan_closed_loop").descriptor.current, Some(json!(1)));

    let open = api::edit(&d_img, &changes_from(json!({ "fan_closed_loop": 0 })), false).expect("open loop");
    let p_open = parse(&open.image);
    let open_fans = fans(&open.image, &p_open).expect("open fans");
    // Open loop makes fan_1_max_rpm experimental and adds open-loop speed/level/curve notes
    assert_eq!(by_key(&open_fans, "fan_1_max_rpm").descriptor.experimental, Some(true));
    assert!(by_key(&open_fans, "fan_1_max_rpm")
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("fan_closed_loop 0"));
    assert!(by_key(&open_fans, "fan_1_min_pct")
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("fan_closed_loop 0"));
    assert!(by_key(&open_fans, "fan_1_curve_1_rpm")
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("followed the level points"));

    let cl_back =
        api::edit(&open.image, &changes_from(json!({ "fan_closed_loop": 1 })), false).expect("closed loop back");
    assert_eq!(cl_back.blob(), d_img.blob());

    // 3) XOC/Lightning cooler enable byte 1 -> fan_closed_loop read-only
    let mut xoc = SyntheticGb20x::new(0x2B85);
    for i in 0..2usize {
        xoc.blob[xoc.fan_cooler_offset + FAN_TABLES[0].header_size + i * FAN_TABLES[0].entry_size] = 1;
        xoc.blob[xoc.fan_policy_offset
            + FAN_TABLES[1].header_size
            + i * FAN_TABLES[1].entry_size
            + FAN_POLICY_FLAG_OFFSET] = 0x16;
    }
    for pol_idx in [4usize, 5] {
        xoc.blob[xoc.fan_policy_offset
            + FAN_TABLES[1].header_size
            + pol_idx * FAN_TABLES[1].entry_size
            + FAN_POLICY_FLAG_OFFSET] = 0x06;
    }
    let xoc_img = xoc.finalize();
    let xoc_parser = parse(&xoc_img);
    let xoc_cl = fan_closed_loop(&xoc_img, &xoc_parser).expect("xoc closed_loop");
    assert!(!by_key(&xoc_cl, "fan_closed_loop").descriptor.editable);
    assert_eq!(by_key(&xoc_cl, "fan_closed_loop").descriptor.current, Some(json!(0)));
}

#[test]
fn legacy_zero_rpm_mixed_flat_pair_and_temps_power_edits() {
    // Mixed state (0x13 on channel 0, 0x07 on extra curves) -> read-only flag_state "mixed" & temps/power read-only
    let mut amp = SyntheticLegacy::new(Family::Ampere, 0x2503, b"94.06.14.00.01");
    let p0 = amp.fan_policy_rel + 4;
    amp.data[p0 + FAN_POLICY_FLAG_OFFSET] = 0x13;
    let mixed_img = amp.finalize();
    let mixed_parser = parse(&mixed_img);
    let mixed_zr = fan_zero_rpm(&mixed_img, &mixed_parser).expect("mixed zero rpm");
    let f = by_key(&mixed_zr, "fan_zero_rpm");
    assert!(!f.descriptor.editable);
    assert_eq!(f.descriptor.current, None);
    assert_eq!(f.descriptor.extra_str("flag_state"), Some("mixed"));
    let mixed_temps = fan_zero_rpm_temperatures(&mixed_img, &mixed_parser).expect("mixed temps");
    assert!(!by_key(&mixed_temps, "fan_1_zero_rpm_low_temp_c").descriptor.editable);
    let mixed_power = fan_zero_rpm_power(&mixed_img, &mixed_parser).expect("mixed power");
    assert!(!by_key(&mixed_power, "fan_1_zero_rpm_low_power_w").descriptor.editable);

    // Flat pair (low == high = 40 C) on offered Ampere ROM -> zero_rpm_flat_pairs metadata + hysteresis note
    let mut flat = SyntheticLegacy::new(Family::Ampere, 0x2503, b"94.06.14.00.01");
    let fp0 = flat.fan_policy_rel + 4;
    put_u16(&mut flat.data, fp0 + 30, 40 * 32);
    put_u16(&mut flat.data, fp0 + 32, 40 * 32);
    let flat_img = flat.finalize();
    let flat_parser = parse(&flat_img);
    let flat_zr = fan_zero_rpm(&flat_img, &flat_parser).expect("flat zero rpm");
    let fz = by_key(&flat_zr, "fan_zero_rpm");
    assert!(fz.descriptor.editable);
    assert_eq!(
        fz.descriptor.extra_get("zero_rpm_flat_pairs"),
        Some(&json!([{ "field": "fan_1_zero_rpm_low_temp_c", "temp_c": 40.0 }]))
    );
    let flat_temps = fan_zero_rpm_temperatures(&flat_img, &flat_parser).expect("flat temps");
    assert!(by_key(&flat_temps, "fan_1_zero_rpm_low_temp_c")
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("stored equal to the upper"));

    // Power threshold edit round-trip on Ada
    let mut ada = SyntheticLegacy::new(Family::Ada, 0x2684, b"95.02.3C.00.01");
    let ada_img = ada.finalize();
    let edited = api::edit(
        &ada_img,
        &changes_from(json!({
            "fan_1_zero_rpm_low_power_w": 45.0,
            "fan_1_zero_rpm_high_power_w": 120.0,
        })),
        false,
    )
    .expect("zero rpm power edit");
    let p_after = parse(&edited.image);
    let pwr = fan_zero_rpm_power(&edited.image, &p_after).expect("power after");
    assert_eq!(
        by_key(&pwr, "fan_1_zero_rpm_low_power_w").descriptor.current,
        Some(json!(45.0))
    );
    assert_eq!(
        by_key(&pwr, "fan_1_zero_rpm_high_power_w").descriptor.current,
        Some(json!(120.0))
    );
}

// ---------------------------------------------------------------------------
// 3. DRAM offset points, GPC curve offset, clocks (`memory`)
// ---------------------------------------------------------------------------

#[test]
fn dram_offset_points_gpc_curve_and_clocks_across_families() {
    // GB20x
    let mut gb = SyntheticGb20x::new(0x2B85);
    let img = gb.finalize();
    let parser = parse(&img);

    let pts = dram_offset_points(&img, &parser).expect("dram points");
    assert_eq!(pts.len(), 2); // 5001 and 10501 MHz
    assert_eq!(
        by_key(&pts, "memory_point_1_follows_offset").descriptor.bounds.maximum,
        Some(json!(0))
    );
    assert_eq!(
        by_key(&pts, "memory_point_2_follows_offset").descriptor.bounds.maximum,
        Some(json!(1))
    );
    let pts_edited = api::edit(
        &img,
        &changes_from(json!({ "memory_point_2_follows_offset": 1 })),
        false,
    )
    .expect("edit dram point");
    let pts_after = dram_offset_points(&pts_edited.image, &parse(&pts_edited.image)).expect("pts after");
    assert_eq!(
        by_key(&pts_after, "memory_point_2_follows_offset").descriptor.current,
        Some(json!(1))
    );
    assert_eq!(
        by_key(&pts_after, "memory_point_1_follows_offset")
            .descriptor
            .bounds
            .maximum,
        Some(json!(1))
    );

    // GPC curve offset: 0 -> +150 -> -80 -> 0 byte-for-byte stock restore
    let gpc = gpc_curve_offset(&img, &parser).expect("gpc curve");
    let gpc_f = by_key(&gpc, "gpc_curve_offset_mhz");
    assert!(gpc_f.descriptor.editable);
    assert_eq!(gpc_f.layout.len(), (2 * GPC_CURVE_OFFSET_LIMIT + 1) as usize);
    let g1 = api::edit(&img, &changes_from(json!({ "gpc_curve_offset_mhz": 150 })), false).expect("gpc +150");
    let g2 = api::edit(&g1.image, &changes_from(json!({ "gpc_curve_offset_mhz": -80 })), false).expect("gpc -80");
    assert_eq!(
        by_key(
            &gpc_curve_offset(&g2.image, &parse(&g2.image)).unwrap(),
            "gpc_curve_offset_mhz"
        )
        .descriptor
        .current,
        Some(json!(-80))
    );
    let g0 = api::edit(&g2.image, &changes_from(json!({ "gpc_curve_offset_mhz": 0 })), false).expect("gpc 0");
    assert_eq!(g0.blob(), img.blob());

    // Clocks (`memory`) on GB20x: 12 fields (DRAM max/min + aliases, GPC max/min, XBAR/SYS/VID max/min)
    let mem = memory(&img, &parser).expect("gb20x memory");
    assert_eq!(mem.len(), 12);
    assert_eq!(
        by_key(&mem, "memory_offset_max_mhz").descriptor.current,
        Some(json!(12000))
    );
    assert_eq!(by_key(&mem, "memory_offset_max_mhz").scale, Decimal::new(5, 1));
    assert_eq!(by_key(&mem, "memory_offset_min_mhz").descriptor.experimental, None); // HARDWARE_TESTED
    assert_eq!(by_key(&mem, "gpc_offset_max_mhz").descriptor.experimental, None); // HARDWARE_TESTED
    assert_eq!(
        by_key(&mem, "dram_min_table_mhz").descriptor.alias_of.as_deref(),
        Some("memory_offset_min_mhz")
    );

    // Ampere 0..0 disabled range -> read-only while keeping offsets and encoding "<h"
    let mut amp = SyntheticLegacy::new(Family::Ampere, 0x2235, b"94.02.42.00.01");
    let dram_row = amp.clocks_rel + 0x0B + 2 * 16;
    put_i16(&mut amp.data, dram_row + 3, 0);
    put_i16(&mut amp.data, dram_row + 5, 0);
    let amp_img = amp.finalize();
    let amp_mem = memory(&amp_img, &parse(&amp_img)).expect("ampere memory");
    let dram_max = by_key(&amp_mem, "memory_offset_max_mhz");
    assert!(!dram_max.descriptor.editable);
    assert_eq!(dram_max.encoding, Encoding::I16);
    assert!(!dram_max.offsets.is_empty());
    assert!(dram_max.descriptor.reason.as_deref().unwrap().contains("0..0"));

    // Turing: slave rows (XBAR, SYS, VID) omitted -> 6 clock fields; unpadded legacy -> read-only
    let mut tur = SyntheticLegacy::new(Family::Turing, 0x1E07, b"90.02.17.00.01");
    let tur_img = tur.finalize();
    let tur_mem = memory(&tur_img, &parse(&tur_img)).expect("turing memory");
    assert_eq!(tur_mem.len(), 6);
    assert!(by_key(&tur_mem, "memory_offset_max_mhz").descriptor.editable);

    let mut tur_unpad = SyntheticLegacy::new(Family::Turing, 0x1E07, b"90.02.17.00.01");
    let len = tur_unpad.legacy.len();
    tur_unpad.legacy[len - 16..len - 1].fill(0x00);
    let unpad_img = tur_unpad.finalize();
    let unpad_mem = memory(&unpad_img, &parse(&unpad_img)).expect("turing unpadded memory");
    assert!(!by_key(&unpad_mem, "memory_offset_max_mhz").descriptor.editable);
    assert!(by_key(&unpad_mem, "memory_offset_max_mhz")
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("lacks the reviewed checksum padding"));

    // Verify DRAM_POINT_OFFSET_BIT usage sanity
    assert_eq!(DRAM_POINT_OFFSET_BIT, 0x10);
}

// ---------------------------------------------------------------------------
// 4. Max operating temperature & Factory clocks
// ---------------------------------------------------------------------------

#[test]
fn max_operating_temperature_variants_and_roundtrip() {
    // GB20x listed product (0x2B85 -> stock 90 C -> max 93 C) + notebook entry 2 caveat
    let mut gb = SyntheticGb20x::new(0x2B85);
    let t2 = gb.thermal_offset + 12 + 2 * 48;
    gb.blob[t2] = 1;
    gb.blob[t2 + 1] = 1;
    put_i16(&mut gb.blob, t2 + 2, 87 * 32);
    put_i16(&mut gb.blob, t2 + 4, 75 * 32);
    put_i16(&mut gb.blob, t2 + 6, 87 * 32);
    let img = gb.finalize();
    let res = max_operating_temperature(&img, &parse(&img)).expect("gb temp");
    let f = by_key(&res, "max_operating_temp_c");
    assert!(f.descriptor.editable);
    assert_eq!(f.descriptor.bounds.minimum, Some(json!(40.0)));
    assert_eq!(f.descriptor.bounds.maximum, Some(json!(93.0)));
    assert_eq!(f.descriptor.extra_get("stock_c"), Some(&json!(90)));
    assert!(f.descriptor.reason.as_deref().unwrap().contains("entry 2 (87/75/87 C)"));
    assert_eq!(f.offsets.len(), 3);

    let edited = api::edit(&img, &changes_from(json!({ "max_operating_temp_c": 92.5 })), false).expect("temp edit");
    let after = max_operating_temperature(&edited.image, &parse(&edited.image)).expect("temp after");
    assert_eq!(
        by_key(&after, "max_operating_temp_c").descriptor.current,
        Some(json!(92.5))
    );

    // Disabled entry (XOC style) -> read-only
    let mut xoc = SyntheticGb20x::new(0x2B85);
    xoc.blob[xoc.thermal_offset + 12] = 0;
    let xoc_img = xoc.finalize();
    let xoc_res = max_operating_temperature(&xoc_img, &parse(&xoc_img)).expect("xoc temp");
    assert!(!by_key(&xoc_res, "max_operating_temp_c").descriptor.editable);

    // Ada laptop lower_limits -> read-only with lower_limits extra
    let mut ada_lap = SyntheticLegacy::new(Family::Ada, 0x2730, b"95.03.2B.00.01");
    let e0 = ada_lap.thermal_rel + 0x0B;
    put_i16(&mut ada_lap.data, e0 + 2, 105 * 32);
    put_i16(&mut ada_lap.data, e0 + 4, 105 * 32);
    put_i16(&mut ada_lap.data, e0 + 6, 105 * 32);
    let e2 = ada_lap.thermal_rel + 0x0B + 2 * 0x28;
    ada_lap.data[e2] = 1;
    put_i16(&mut ada_lap.data, e2 + 2, 89 * 32);
    put_i16(&mut ada_lap.data, e2 + 4, 89 * 32);
    put_i16(&mut ada_lap.data, e2 + 6, 89 * 32);
    let lap_img = ada_lap.finalize();
    let lap_res = max_operating_temperature(&lap_img, &parse(&lap_img)).expect("ada lap temp");
    let lf = by_key(&lap_res, "max_operating_temp_c");
    assert!(!lf.descriptor.editable);
    assert_eq!(
        lf.descriptor.extra_get("lower_limits"),
        Some(&json!(["entry 2 (89 C)"]))
    );

    // Turing header byte 9 = 0xFF -> MAX_TEMP_NO_POLICY_REASON, current = None
    let mut tur_xoc = SyntheticLegacy::new(Family::Turing, 0x1E07, b"90.02.17.00.01");
    tur_xoc.data[tur_xoc.thermal_rel + 9] = 0xFF;
    let tx_img = tur_xoc.finalize();
    let tx_res = max_operating_temperature(&tx_img, &parse(&tx_img)).expect("tur xoc temp");
    let tf = by_key(&tx_res, "max_operating_temp_c");
    assert!(!tf.descriptor.editable);
    assert_eq!(tf.descriptor.current, None);
}

#[test]
fn factory_clocks_encoding_semantics_fractional_and_unreviewed() {
    let mut gb = SyntheticGb20x::new(0x2B85);
    let img = gb.finalize();
    let res = factory_clocks(&img, &parse(&img)).expect("factory clocks");
    assert_eq!(res.len(), 3);
    let gpc = by_key(&res, "factory_gpc_offset_mhz");
    assert!(gpc.descriptor.editable);
    assert_eq!(gpc.encoding, Encoding::PadI32);
    assert_eq!(gpc.descriptor.unit_metadata.storage_encoding.as_deref(), Some("<xi"));
    assert_eq!(gpc.descriptor.unit_metadata.storage_signed, Some(true));
    assert_eq!(gpc.descriptor.value_semantics, "stored-factory-gpc-offset");
    assert_eq!(gpc.descriptor.current, Some(json!(120)));
    assert_eq!(gpc.descriptor.extra_get("rated_boost_mhz"), Some(&json!(2655)));
    assert_eq!(gpc.layout_for(0), Some(&[vec![0, 0, 0, 0, 0]][..]));
    assert_eq!(gpc.layout_for(-30), Some(&[vec![1, 0xD0, 0x8A, 0xFF, 0xFF]][..]));

    let mem = by_key(&res, "factory_memory_offset_mhz");
    assert_eq!(mem.descriptor.value_semantics, "stored-factory-memory-offset");
    assert_eq!(mem.descriptor.current, Some(json!(0)));
    assert_eq!(mem.layout.len(), 10_001);

    let boost = by_key(&res, "factory_rated_boost_mhz");
    assert!(!boost.descriptor.editable);
    assert_eq!(boost.descriptor.current, Some(json!(2655)));
    assert_eq!(boost.descriptor.value_semantics, "stored-factory-rated-boost");

    // Fractional kHz (+12500 -> 12.5 MHz) -> read-only
    let mut frac = SyntheticGb20x::new(0x2B85);
    put_i32(&mut frac.blob, frac.factory_offset + 8, 12_500);
    let frac_img = frac.finalize();
    let frac_res = factory_clocks(&frac_img, &parse(&frac_img)).expect("frac factory");
    let fg = by_key(&frac_res, "factory_gpc_offset_mhz");
    assert!(!fg.descriptor.editable);
    assert_eq!(fg.descriptor.current, Some(json!(12.5)));
    assert!(fg
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("not a whole number of MHz"));

    // Unreviewed header -> read-only with null current and null rated_boost_mhz
    let mut unrev = SyntheticGb20x::new(0x2B85);
    unrev.blob[unrev.factory_offset + 6] = 0x99;
    let unrev_img = unrev.finalize();
    let unrev_res = factory_clocks(&unrev_img, &parse(&unrev_img)).expect("unrev factory");
    assert_eq!(unrev_res.len(), 2);
    let ug = by_key(&unrev_res, "factory_gpc_offset_mhz");
    assert!(!ug.descriptor.editable);
    assert_eq!(ug.descriptor.current, None);
    assert_eq!(ug.descriptor.extra_get("rated_boost_mhz"), Some(&Value::Null));
}

// ---------------------------------------------------------------------------
// 5. Advanced section: PERF_CF controllers & LPWR features
// ---------------------------------------------------------------------------

#[test]
fn perf_cf_and_lpwr_across_gb20x_and_legacy_families() {
    // GB20x PERF_CF + LPWR
    let mut gb = SyntheticGb20x::new(0x2C33); // RTX PRO 4000 SFF (in LPWR_STOCK gr_rg)
    let img = gb.finalize();
    let parser = parse(&img);

    let cf = perf_cf_controllers(&img, &parser).expect("gb perf_cf");
    assert_eq!(cf.len(), 13); // 1 switch + 3 * 4 controller fields
    let sw = by_key(&cf, "perf_cf_util_policy");
    assert!(sw.descriptor.editable);
    assert_eq!(sw.descriptor.section.as_deref(), Some("advanced"));
    let dram_tgt = by_key(&cf, "perf_cf_dram_target_pct");
    assert_eq!(dram_tgt.descriptor.current, Some(json!(52)));
    assert_eq!(dram_tgt.descriptor.value_semantics, "stored-perf-cf-target");
    assert_eq!(dram_tgt.descriptor.extra_get("stock"), Some(&json!(52)));
    // Stock 52 % preserves exact 0x0851 fraction (not nearest 0x0852)
    assert_eq!(dram_tgt.layout_for(52), Some(&[0x0851u32.to_le_bytes().to_vec()][..]));
    assert_eq!(
        by_key(&cf, "perf_cf_gpc_jump_pct").descriptor.value_semantics,
        "stored-perf-cf-jump"
    );
    assert_eq!(
        by_key(&cf, "perf_cf_gpc_hysteresis_down").descriptor.value_semantics,
        "stored-perf-cf-hysteresis"
    );

    // Round-trip perf_cf_util_policy switch 1 -> 0 -> 1 byte-for-byte
    let cf_off = api::edit(&img, &changes_from(json!({ "perf_cf_util_policy": 0 })), false).expect("cf off");
    let cf_on = api::edit(&cf_off.image, &changes_from(json!({ "perf_cf_util_policy": 1 })), false).expect("cf on");
    assert_eq!(cf_on.blob(), img.blob());

    // GB20x LPWR: all 8 switches + 4 idle times = 12 fields
    let lpwr = lpwr_features(&img, &parser).expect("gb lpwr");
    assert_eq!(lpwr.len(), 12);
    let gr_rg = by_key(&lpwr, "lpwr_gr_rail_gating");
    assert!(gr_rg.descriptor.editable);
    assert_eq!(gr_rg.descriptor.value_semantics, "stored-lpwr-switch");
    assert_eq!(gr_rg.descriptor.extra_str("switch"), Some("stock-off"));
    assert_eq!(gr_rg.descriptor.extra_get("lpwr_coverage"), None); // 0x2C33 is in LPWR_STOCK
    let gr_rg_time = by_key(&lpwr, "lpwr_gr_rail_gating_idle_us");
    assert_eq!(gr_rg_time.descriptor.current, Some(json!(500)));
    assert_eq!(gr_rg_time.descriptor.bounds.minimum, Some(json!(250)));
    assert_eq!(gr_rg_time.descriptor.bounds.maximum, Some(json!(2000)));
    assert_eq!(gr_rg_time.scale, Decimal::new(1, 1));

    // Round-trip LPWR idle time
    let t_edit = api::edit(
        &img,
        &changes_from(json!({ "lpwr_gr_rail_gating_idle_us": 750 })),
        false,
    )
    .expect("lpwr time");
    let lpwr_after = lpwr_features(&t_edit.image, &parse(&t_edit.image)).expect("lpwr after");
    assert_eq!(
        by_key(&lpwr_after, "lpwr_gr_rail_gating_idle_us").descriptor.current,
        Some(json!(750))
    );

    // Unlisted GB20x device (0x2B85) with gr_rg entry 0 = 0xFF -> structural lpwr_coverage: "enabled-entries"
    let mut unl = SyntheticGb20x::new(0x2B85);
    let unl_img = unl.finalize();
    let unl_lpwr = lpwr_features(&unl_img, &parse(&unl_img)).expect("unlisted lpwr");
    assert_eq!(
        by_key(&unl_lpwr, "lpwr_gr_rail_gating")
            .descriptor
            .extra_str("lpwr_coverage"),
        Some("enabled-entries")
    );

    // Turing PERF_CF rejects type 5 subclass and preserves LEGACY_PERF_CF_STOCK_FRACTIONS (80 % -> 0x0CCC)
    let mut tur = SyntheticLegacy::new(Family::Turing, 0x1E07, b"90.02.17.00.01");
    tur.data[tur.perf_cf_ctrl_rel + 6] = 5; // controller 0 type 5 -> rejected on Turing
    let tur_img = tur.finalize();
    let tur_cf = perf_cf_controllers(&tur_img, &parse(&tur_img)).expect("turing perf_cf");
    assert!(!by_key(&tur_cf, "perf_cf_gpc_target_pct").descriptor.editable);
    let tur_dram_jump = by_key(&tur_cf, "perf_cf_dram_jump_pct");
    assert!(tur_dram_jump.descriptor.editable);
    assert_eq!(tur_dram_jump.descriptor.current, Some(json!(80)));
    assert_eq!(
        tur_dram_jump.layout_for(80),
        Some(&[0x0CCCu32.to_le_bytes().to_vec()][..])
    );
    assert_eq!(tur_dram_jump.descriptor.extra_get("stock"), None); // no stock key on legacy

    // Turing LPWR covers gr_pg and ms
    let tur_lpwr = lpwr_features(&tur_img, &parse(&tur_img)).expect("turing lpwr");
    assert_eq!(tur_lpwr.len(), 2);
    assert!(by_key(&tur_lpwr, "lpwr_gr_power_gating").descriptor.editable);
    assert!(by_key(&tur_lpwr, "lpwr_mscg").descriptor.editable);
}

// ---------------------------------------------------------------------------
// 6. Unknown / placeholder fields (`unknown_fields`)
// ---------------------------------------------------------------------------

#[test]
fn unknown_fields_single_rail_and_clock_fallback() {
    // Dual-rail GB20x -> only current_limit_a and ocp_limit_a (no msvdd_rel_max_mv)
    let mut gb2 = SyntheticGb20x::new(0x2B85);
    let gb2_img = gb2.finalize();
    let u2 = unknown_fields(&gb2_img, &parse(&gb2_img)).expect("gb2 unknown");
    assert_eq!(u2.len(), 2);
    assert_eq!(u2[0].descriptor.key, "current_limit_a");
    assert_eq!(u2[1].descriptor.key, "ocp_limit_a");

    // Single-rail GB20x -> adds msvdd_rel_max_mv
    let mut gb1 = SyntheticGb20x::new(0x2B85);
    gb1.blob[0x0B00 + 3] = 1; // 1 rail
    let gb1_img = gb1.finalize();
    let u1 = unknown_fields(&gb1_img, &parse(&gb1_img)).expect("gb1 unknown");
    assert_eq!(u1.len(), 3);
    assert_eq!(u1[2].descriptor.key, "msvdd_rel_max_mv");
    assert_eq!(u1[2].descriptor.capability.vbios.writable, "unsupported");

    // Ada with broken clocks table -> emits fallback memory_offset_max_mhz AND msvdd_rel_max_mv
    let mut ada = SyntheticLegacy::new(Family::Ada, 0x2684, b"95.02.3C.00.01");
    ada.data[ada.clocks_rel] = 0x99; // break clock header so memory() errors
    let ada_img = ada.finalize();
    let ua = unknown_fields(&ada_img, &parse(&ada_img)).expect("ada unknown");
    let keys: Vec<&str> = ua.iter().map(|b| b.descriptor.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "current_limit_a",
            "ocp_limit_a",
            "memory_offset_max_mhz",
            "msvdd_rel_max_mv"
        ]
    );
}
