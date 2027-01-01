//! Comprehensive unit tests for `vbios_core::rom::blackwell` and `vbios_core::rom::vfe_layout`
//! using self-contained synthetic GB20x images.

use serde_json::{json, Value};
use std::collections::BTreeSet;
use vbios_core::rom::blackwell::{
    BlackwellRom, PowerProfileField, RuntimeHooksState, VminTreeKind, VminTreeState, CONNECTOR_INPUT_CHANNEL,
    FACTORY_CLOCK_HEADER, FAN_POLICY_FLAG_OFFSET, HOOK_PARTIAL_BLOCKED, HOOK_PARTIAL_DIAGNOSTIC, HOOK_REMOVE_WAITS,
    HOOK_VFE_HEADER, NOTEBOOK_BASE_TGP_OFFSET, NOTEBOOK_TGP_ROW_PREFIX, NVVDD_CHANNEL, NVVDD_POWER_DEVICE,
};
use vbios_core::rom::image::{from_bytes, sha256_hex, sha384_bytes};
use vbios_core::rom::structure::{
    vfe_constant_mhz, vfe_free_slot, vfe_hook_equation, VFE_FREE_VARIABLE, VFE_HOOK_LIMIT_UV, VFE_HOOK_VARIABLE,
    VFE_UNCLAMPED,
};
use vbios_core::rom::vfe_layout::{
    document_from_hooks, layout_bytes, layout_document, layout_document_value, payload_layout, MASK_BYTES, SCHEMA,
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

fn const_voltage_eq(var: u8, uv: f32) -> [u8; 25] {
    let mut e = [0u8; 25];
    e[0] = 1;
    e[1] = var;
    e[2] = 0xFF;
    put_f32(&mut e, 3, uv);
    put_f32(&mut e, 7, uv);
    put_f32(&mut e, 11, uv);
    e[23] = 2;
    e[24] = 0xFF;
    e
}

fn minmax_voltage_eq(left: u16, right: u16, clamp: [u8; 8]) -> [u8; 25] {
    let mut e = [0u8; 25];
    e[0] = 2;
    e[2] = 0xFF;
    e[3..11].copy_from_slice(&clamp);
    e[11] = (left & 0xFF) as u8;
    e[12] = (right & 0xFF) as u8;
    e[15] = (left >> 8) as u8;
    e[16] = (right >> 8) as u8;
    e[23] = 2;
    e[24] = 0xFF;
    e
}

fn compare_voltage_eq(left: u16, right: u16, clamp: [u8; 8]) -> [u8; 25] {
    let mut e = [0u8; 25];
    e[0] = 3;
    e[2] = 0xFF;
    e[3..11].copy_from_slice(&clamp);
    e[15] = (left & 0xFF) as u8;
    e[16] = (right & 0xFF) as u8;
    e[19] = (left >> 8) as u8;
    e[20] = (right >> 8) as u8;
    e[23] = 2;
    e[24] = 0xFF;
    e
}

/// Self-contained synthetic GB20x VBIOS fixture covering all major table structures.
#[allow(dead_code)]
struct SyntheticBlackwell {
    blob: Vec<u8>,
    legacy_start: usize,
    legacy_size: usize,
    efi_start: usize,
    efi_size: usize,
    meta_start: usize,
    meta_size: usize,
    npds_start: usize,
    npds_size: usize,
    rail_offset: usize,
    vfe_offset: usize,
    power_offset: usize,
    profiles_offset: usize,
    clocks_offset: usize,
    clk_prog_offset: usize,
    fll_offset: usize,
    channels_offset: usize,
    devices_offset: usize,
    thermal_offset: usize,
    factory_offset: usize,
    perf_ctrl_offset: usize,
    perf_pol_offset: usize,
    lpwr_gr_pg_offset: usize,
    lpwr_gr_rg_offset: usize,
    lpwr_nvdec_offset: usize,
    fan_cooler_offset: usize,
    fan_policy_offset: usize,
    fan_mapping_offset: usize,
    fan_control_offset: usize,
    fan_speed_offset: usize,
    p104_offset: usize,
    volt_pol_offset: usize,
    has_legacy_dir: bool,
}

impl SyntheticBlackwell {
    fn new(device: u16, rail_rows: u8, with_legacy_dir: bool) -> Self {
        let legacy_start = 0usize;
        let legacy_size = 0x2000usize; // 8 KiB
        let efi_start = legacy_start + legacy_size;
        let efi_size = 0x0400usize; // 1 KiB
        let meta_start = efi_start + efi_size;
        let meta_size = 0x1000usize; // 4 KiB
        let npds_start = meta_start + meta_size;
        let npds_size = 0x14000usize; // 80 KiB (fits 255*29 + 2048*25 = 58595 bytes VFE + all other tables)
        let total = npds_start + npds_size;
        let mut blob = vec![0u8; total];

        // --- Legacy image ---
        let legacy_pcir = 0x0600usize;
        blob[legacy_start] = 0x55;
        blob[legacy_start + 1] = 0xAA;
        put_u16(&mut blob, legacy_start + 0x18, legacy_pcir as u16);
        blob[legacy_pcir..legacy_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, legacy_pcir + 4, 0x10DE);
        put_u16(&mut blob, legacy_pcir + 6, device);
        put_u16(&mut blob, legacy_pcir + 10, 0x18);
        put_u16(&mut blob, legacy_pcir + 0x10, (legacy_size / 512) as u16);
        blob[legacy_pcir + 0x14] = 0x00;
        blob[legacy_pcir + 0x15] = 0x00;
        // BIOS version string
        blob[0x0640..0x064E].copy_from_slice(b"98.02.2E.00.01");

        // BIT header at 0x0700 (header 12 bytes, 2 tokens of 6 bytes: 'P' and 'C')
        let bit_at = 0x0700usize;
        let bit_p_data = 0x0800usize;
        let bit_p_size = 0x0130usize; // >= HOOK_BIT_P_SIZE (0xF8) and reaches 0x128 LPWR nvjpg
        let bit_c_data = 0x0980usize;
        let bit_c_size = 0x0020usize;
        blob[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
        blob[bit_at + 6] = 0x00;
        blob[bit_at + 7] = 0x01;
        blob[bit_at + 8] = 12;
        blob[bit_at + 9] = 6;
        blob[bit_at + 10] = 2;
        let bsum = blob[bit_at..bit_at + 11]
            .iter()
            .fold(0u8, |acc, &x| acc.wrapping_add(x));
        blob[bit_at + 11] = 0u8.wrapping_sub(bsum);
        // Token 'P'
        blob[bit_at + 12] = b'P';
        blob[bit_at + 13] = 2;
        put_u16(&mut blob, bit_at + 14, bit_p_size as u16);
        put_u16(&mut blob, bit_at + 16, bit_p_data as u16);
        // Token 'C'
        blob[bit_at + 18] = b'C';
        blob[bit_at + 19] = 2;
        put_u16(&mut blob, bit_at + 20, bit_c_size as u16);
        put_u16(&mut blob, bit_at + 22, bit_c_data as u16);

        // Rail table at 0x0B00 inside legacy image
        let rail_offset = 0x0B00usize;
        let rail_size = 5 + 65 * (rail_rows as usize);
        blob[rail_offset..rail_offset + 5].copy_from_slice(&[0x30, 5, 0x41, rail_rows, 0]);
        for i in 0..(rail_rows as usize) {
            let row = rail_offset + 5 + 65 * i;
            blob[row] = 1;
            blob[row + 1] = (i + 1) as u8;
            // Default all selector words to 0xFFFF first
            for off in [
                0x0D, 0x0F, 0x11, 0x13, 0x15, 0x17, 0x1D, 0x1F, 0x21, 0x23, 0x29, 0x2B, 0x2D, 0x2F, 0x31, 0x33, 0x35,
                0x37, 0x39, 0x3B, 0x3D, 0x3F,
            ] {
                put_u16(&mut blob, row + off, 0xFFFF);
            }
            put_u32(&mut blob, row + 0x19, 850_000);
            if i == 0 {
                // NVVDD: REL=0, ALT=1, OV=2 (const 1200 mV), VMIN(+0x13)=8 (const 800 mV), INFO VMIN(+0x21)=0xFFFF
                put_u16(&mut blob, row + 0x0D, 0);
                put_u16(&mut blob, row + 0x0F, 1);
                put_u16(&mut blob, row + 0x11, 2);
                put_u16(&mut blob, row + 0x13, 8);
            } else {
                // MSVDD: REL=4, ALT=5, OV=6, VMIN(+0x13)=9 (min-max root over 10 & 11)
                put_u16(&mut blob, row + 0x0D, 4);
                put_u16(&mut blob, row + 0x0F, 5);
                put_u16(&mut blob, row + 0x11, 6);
                put_u16(&mut blob, row + 0x13, 9);
            }
        }

        // Voltage policy table (P+0x70) inside legacy image
        let volt_pol_offset = 0x0C00usize;
        blob[volt_pol_offset..volt_pol_offset + 4].copy_from_slice(&[0x20, 4, 5, 1]);
        blob[volt_pol_offset + 4] = 1;
        put_u16(&mut blob, volt_pol_offset + 5, 0xFFFF);
        put_u16(&mut blob, volt_pol_offset + 7, 0xFFFF);

        // --- EFI image ---
        blob[efi_start] = 0x55;
        blob[efi_start + 1] = 0xAA;
        put_u16(&mut blob, efi_start + 0x18, 0x40);
        let efi_pcir = efi_start + 0x40;
        blob[efi_pcir..efi_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, efi_pcir + 4, 0);
        put_u16(&mut blob, efi_pcir + 6, 0);
        put_u16(&mut blob, efi_pcir + 10, 0x18);
        put_u16(&mut blob, efi_pcir + 0x10, (efi_size / 512) as u16);
        blob[efi_pcir + 0x14] = 3;
        blob[efi_pcir + 0x15] = 0;

        // --- Signed metadata image ---
        let meta_pcir = meta_start + 0x0D00;
        blob[meta_start] = 0x55;
        blob[meta_start + 1] = 0xAA;
        put_u16(&mut blob, meta_start + 0x18, 0x0D00);
        blob[meta_pcir..meta_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, meta_pcir + 4, 0x10DE);
        put_u16(&mut blob, meta_pcir + 6, device);
        put_u16(&mut blob, meta_pcir + 10, 0x18);
        put_u16(&mut blob, meta_pcir + 0x10, (meta_size / 512) as u16);
        blob[meta_pcir + 0x14] = 0xE0;
        blob[meta_pcir + 0x15] = 0x00;

        // --- NPDS extended data image ---
        blob[npds_start] = b'V';
        blob[npds_start + 1] = b'N';
        put_u16(&mut blob, npds_start + 0x18, 0x20);
        let npds_hdr = npds_start + 0x20;
        blob[npds_hdr..npds_hdr + 4].copy_from_slice(b"NPDS");
        put_u16(&mut blob, npds_hdr + 4, 0x10DE);
        put_u16(&mut blob, npds_hdr + 6, device);
        put_u16(&mut blob, npds_hdr + 10, 0x18);
        put_u16(&mut blob, npds_hdr + 0x10, (npds_size / 512) as u16);
        blob[npds_hdr + 0x14] = 0xE0;
        blob[npds_hdr + 0x15] = 0x80; // last image

        // --- Layout tables inside NPDS (starting at npds_start + 0x100) ---
        let mut cursor = npds_start + 0x100;
        let mut alloc = |size: usize| -> usize {
            let at = cursor;
            cursor += (size + 15) & !15;
            at
        };

        // 1. Clocks table (object 0x03): 13 + 9 * (15 + 3 * 2) = 202 bytes
        let clocks_size = 13 + 9 * 21;
        let clocks_offset = alloc(clocks_size);
        blob[clocks_offset..clocks_offset + 6].copy_from_slice(&[0x50, 13, 15, 9, 3, 2]);
        let ranges = [
            (13u8, 13u8),
            (17, 17),
            (8, 12),
            (15, 15),
            (14, 14),
            (16, 16),
            (22, 26),
            (0, 7),
            (18, 21),
        ];
        let descs: [u16; 9] = [0x43, 0x84, 0x182, 0xC5, 0x106, 0x147, 0x8, 0x200, 0x1C1];
        for i in 0..9 {
            let row = clocks_offset + 13 + 21 * i;
            blob[row] = 2;
            blob[row + 1] = ranges[i].0;
            blob[row + 2] = ranges[i].1;
            put_i16(&mut blob, row + 3, -500);
            put_i16(&mut blob, row + 5, 1000);
            put_u16(&mut blob, row + 9, descs[i]);
        }

        // 2. Clock programming table (object 0x04): 27 entries, stride 6
        let clk_prog_size = 8 + 27 * 6;
        let clk_prog_offset = alloc(clk_prog_size);
        blob[clk_prog_offset..clk_prog_offset + 8].copy_from_slice(&[0x50, 8, 6, 27, 0, 0, 0, 0]);
        blob[clk_prog_offset + 8..clk_prog_offset + clk_prog_size].fill(0xFF);
        // DRAM entries 8..=12
        let dram_mhz: [(u8, u16); 5] = [(0x03, 405), (0x03, 810), (0x13, 5001), (0x13, 10001), (0x13, 14001)];
        for (k, &(flag, mhz)) in dram_mhz.iter().enumerate() {
            let e = clk_prog_offset + 8 + (8 + k) * 6;
            blob[e] = flag;
            put_u16(&mut blob, e + 1, mhz);
        }
        // GPC entry 13 -> root equation 12 (type 3 MHz output)
        let gpc_e = clk_prog_offset + 8 + 13 * 6;
        blob[gpc_e] = 0x01;
        put_u16(&mut blob, gpc_e + 3, 12);

        // 3. FLL table (object 0x05): 7 + 13 * 1 = 20 bytes
        let fll_size = 7 + 13;
        let fll_offset = alloc(fll_size);
        blob[fll_offset..fll_offset + 4].copy_from_slice(&[0x20, 7, 13, 1]);
        put_u16(&mut blob, fll_offset + 5, 0xFFFF);
        blob[fll_offset + 7..fll_offset + 20].fill(0xFF);

        // 4. Power device table (object 0x12): 0x18 + 0x19 * 0x0B = 299 bytes
        let devices_size = 0x18 + 0x19 * 0x0B;
        let devices_offset = alloc(devices_size);
        blob[devices_offset..devices_offset + 4].copy_from_slice(&[0x30, 0x18, 0x19, 0x0B]);
        blob[devices_offset + 0x18 + 0x19 * 9..devices_offset + 0x18 + 0x19 * 10].copy_from_slice(&NVVDD_POWER_DEVICE);

        // 5. Power channel table (object 0x16): 0x11 + 0x1A * 0x20 = 849 bytes
        let channels_size = 0x11 + 0x1A * 0x20;
        let channels_offset = alloc(channels_size);
        blob[channels_offset..channels_offset + 4].copy_from_slice(&[0x20, 0x11, 0x1A, 0x20]);
        blob[channels_offset + 0x11 + 0x1A * 26..channels_offset + 0x11 + 0x1A * 27].copy_from_slice(&NVVDD_CHANNEL);
        blob[channels_offset + 0x11 + 0x1A * 2..channels_offset + 0x11 + 0x1A * 3]
            .copy_from_slice(&CONNECTOR_INPUT_CHANNEL);

        // 6. Power policy table (object 0x13) + override profiles (also inside object 0x13)
        let power_tbl_size = 0x38 + 20 * 0x66;
        let profiles_size = 0xFE + 16 * 0x49;
        let power_obj_size = power_tbl_size + 16 + profiles_size;
        let power_offset = alloc(power_obj_size);
        let profiles_offset = power_offset + power_tbl_size + 16;
        blob[power_offset..power_offset + 4].copy_from_slice(&[0x40, 0x38, 0x66, 20]);
        blob[power_offset + 21..power_offset + 24].copy_from_slice(&[0xFF, 8, 0xFF]);
        for (idx, ty, lo, def, hi) in [
            (2usize, 1u8, 100_000u32, 450_000u32, 600_000u32),
            (7, 13, 100_000, 450_000, 600_000),
            (8, 12, 100_000, 450_000, 600_000),
            (9, 11, 5_000, 45_000, 55_000),
        ] {
            let row = power_offset + 0x38 + idx * 0x66;
            blob[row] = ty;
            if idx == 9 {
                blob[row + 1] = 1;
            }
            put_u32(&mut blob, row + 13, lo);
            put_u32(&mut blob, row + 17, def);
            put_u32(&mut blob, row + 21, hi);
        }
        // Override profiles header + selection stages + profile 0 matching base
        blob[profiles_offset..profiles_offset + 10]
            .copy_from_slice(&[0x10, 0x0A, 0x05, 0x04, 0x07, 0x08, 0x01, 0x10, 0x09, 0x08]);
        blob[profiles_offset + 0x0A..profiles_offset + 0x0F].copy_from_slice(&[0x01, 0x08, 0x00, 0x00, 0x00]);
        blob[profiles_offset + 0x47..profiles_offset + 0x4C].copy_from_slice(&[0x02, 0x00, 0x00, 0x00, 0x00]);
        // Stage 1: code 0 -> 150000, code 1 -> 300000, code 3 -> 600000
        for (j, (mw, code)) in [(150_000u32, 0u8), (300_000, 1), (600_000, 3)].into_iter().enumerate() {
            let e = profiles_offset + 0x0A + 5 + 7 * j;
            blob[e] = 1;
            blob[e + 1] = 0xFF;
            put_u32(&mut blob, e + 2, mw);
            blob[e + 6] = code;
        }
        // Stage 2: 150000 -> profile 2, 300000 -> profile 1, 600000 -> profile 0
        for (j, (prof, mw)) in [(2u8, 150_000u32), (1, 300_000), (0, 600_000)].into_iter().enumerate() {
            let e = profiles_offset + 0x47 + 5 + 7 * j;
            blob[e] = 1;
            blob[e + 1] = prof;
            put_u32(&mut blob, e + 2, mw);
        }
        let write_profile = |b: &mut [u8], p_idx: usize, vals: &[(usize, u32, u32)]| {
            let row = profiles_offset + 0xFE + p_idx * 0x49;
            b[row] = 1;
            let mut slot = 0usize;
            for &(pol, def, max) in vals {
                for (fcode, val) in [(0u32, max), (1u32, def)] {
                    let e = row + 1 + slot * 9;
                    b[e] = 1;
                    put_u32(b, e + 1, (pol as u32) | (fcode << 8));
                    put_u32(b, e + 5, val);
                    slot += 1;
                }
            }
        };
        write_profile(
            &mut blob,
            0,
            &[
                (2, 450_000, 600_000),
                (7, 450_000, 600_000),
                (8, 450_000, 600_000),
                (9, 45_000, 55_000),
            ],
        );
        write_profile(
            &mut blob,
            1,
            &[
                (2, 300_000, 300_000),
                (7, 300_000, 300_000),
                (8, 300_000, 300_000),
                (9, 25_000, 25_000),
            ],
        );
        write_profile(
            &mut blob,
            2,
            &[
                (2, 150_000, 150_000),
                (7, 150_000, 150_000),
                (8, 150_000, 150_000),
                (9, 12_000, 12_000),
            ],
        );

        // 7. VFE table (object 0x14): 14-byte header + 255*29 vars + 2048*25 eqs = 58609 bytes
        let vfe_count = 2048usize;
        let vfe_size = 14 + 255 * 29 + vfe_count * 25;
        let vfe_offset = alloc(vfe_size);
        blob[vfe_offset..vfe_offset + 6].copy_from_slice(&HOOK_VFE_HEADER.0);
        blob[vfe_offset + 6] = 0x14;
        blob[vfe_offset + 7..vfe_offset + 14].copy_from_slice(&HOOK_VFE_HEADER.1);
        let vars_at = vfe_offset + 14;
        let eqs_at = vars_at + 255 * 29;
        // Variables 0..20 used (4 and 5 hold stock template VFE_HOOK_VARIABLE); 20..255 clean unused
        for v in 0..20 {
            let at = vars_at + 29 * v;
            if v == 4 || v == 5 {
                blob[at..at + 29].copy_from_slice(&VFE_HOOK_VARIABLE);
            } else {
                blob[at] = 1;
            }
        }
        for v in 20..255 {
            let at = vars_at + 29 * v;
            blob[at..at + 29].copy_from_slice(&VFE_FREE_VARIABLE);
        }
        // Equations 0..16 used, 16..2048 clean unused
        let free_eq = vfe_free_slot(25);
        for e in 0..vfe_count {
            let at = eqs_at + 25 * e;
            blob[at..at + 25].copy_from_slice(&free_eq);
        }
        // Eq 0,1: NVVDD REL/ALT (1100 mV), Eq 2: NVVDD OV (1200 mV)
        blob[eqs_at..eqs_at + 25].copy_from_slice(&const_voltage_eq(1, 1_100_000.0));
        blob[eqs_at + 25..eqs_at + 50].copy_from_slice(&const_voltage_eq(1, 1_100_000.0));
        blob[eqs_at + 50..eqs_at + 75].copy_from_slice(&const_voltage_eq(1, 1_200_000.0));
        blob[eqs_at + 75..eqs_at + 100].copy_from_slice(&const_voltage_eq(1, 900_000.0));
        // Eq 4,5,6: MSVDD REL/ALT/OV
        blob[eqs_at + 100..eqs_at + 125].copy_from_slice(&const_voltage_eq(1, 1_050_000.0));
        blob[eqs_at + 125..eqs_at + 150].copy_from_slice(&const_voltage_eq(1, 1_050_000.0));
        blob[eqs_at + 150..eqs_at + 175].copy_from_slice(&const_voltage_eq(1, 1_150_000.0));
        blob[eqs_at + 175..eqs_at + 200].copy_from_slice(&const_voltage_eq(1, 900_000.0));
        // Eq 8: NVVDD VMIN constant 800 mV
        blob[eqs_at + 200..eqs_at + 225].copy_from_slice(&const_voltage_eq(1, 800_000.0));
        // Eq 9: MSVDD VMIN unclamped min-max root over 10 & 11
        blob[eqs_at + 225..eqs_at + 250].copy_from_slice(&minmax_voltage_eq(10, 11, VFE_UNCLAMPED));
        blob[eqs_at + 250..eqs_at + 275].copy_from_slice(&const_voltage_eq(1, 750_000.0));
        blob[eqs_at + 275..eqs_at + 300].copy_from_slice(&const_voltage_eq(1, 780_000.0));
        // Eq 12: GPC VF curve root (type 3, MHz unit 1, var 3, no next link)
        let eq12 = eqs_at + 12 * 25;
        blob[eq12] = 3;
        blob[eq12 + 1] = 3;
        blob[eq12 + 2] = 0xFF;
        blob[eq12 + 15] = 13;
        blob[eq12 + 16] = 14;
        blob[eq12 + 23] = 1;
        blob[eq12 + 24] = 0xFF;
        // Eq 13, 14, 15: used filler equations so free equations start cleanly at 16
        for idx in 13..=15 {
            blob[eqs_at + idx * 25..eqs_at + (idx + 1) * 25].copy_from_slice(&const_voltage_eq(1, 700_000.0));
        }

        // 8. Thermal policies (object 0x1B): 12 + 48 * 2 = 108 bytes
        let thermal_size = 12 + 48 * 2;
        let thermal_offset = alloc(thermal_size);
        blob[thermal_offset..thermal_offset + 4].copy_from_slice(&[0x20, 12, 48, 2]);
        let th0 = thermal_offset + 12;
        blob[th0] = 1;
        blob[th0 + 1] = 1;
        put_i16(&mut blob, th0 + 2, 2080); // 65 C
        put_i16(&mut blob, th0 + 4, 2656); // 83 C
        put_i16(&mut blob, th0 + 6, 2816); // 88 C

        // 9. Factory clocks (object 0x26): 27 bytes
        let factory_offset = alloc(27);
        blob[factory_offset..factory_offset + 7].copy_from_slice(&FACTORY_CLOCK_HEADER);
        blob[factory_offset + 7] = 1;
        put_i32(&mut blob, factory_offset + 8, -15_000);
        blob[factory_offset + 22] = 1;
        put_u32(&mut blob, factory_offset + 23, 2_610_000);

        // 10. PERF_CF controllers (object 0x60) + policies (object 0x61)
        let perf_ctrl_size = 6 + 57 * 3;
        let perf_ctrl_offset = alloc(perf_ctrl_size);
        blob[perf_ctrl_offset..perf_ctrl_offset + 4].copy_from_slice(&[0x10, 6, 57, 3]);
        for i in 0..3 {
            let e = perf_ctrl_offset + 6 + 57 * i;
            blob[e] = 0x11;
            put_u32(&mut blob, e + 3, 0x0CCC);
            put_u32(&mut blob, e + 7, 0x0E00);
            blob[e + 19] = (i * 2) as u8;
            blob[e + 20] = 2;
            blob[e + 21] = 4;
        }
        let perf_pol_size = 5 + 10 * 2;
        let perf_pol_offset = alloc(perf_pol_size);
        blob[perf_pol_offset..perf_pol_offset + 5].copy_from_slice(&[0x10, 5, 10, 2, 0]);
        blob[perf_pol_offset + 5] = 0x81;
        put_u32(&mut blob, perf_pol_offset + 7, 0x0002);
        put_u32(&mut blob, perf_pol_offset + 11, 0x0007);
        blob[perf_pol_offset + 15] = 0x01;

        // 11. LPWR tables: gr_pg (0x39), gr_rg (0x7E), nvdec (0xB4)
        let lpwr_gr_pg_offset = alloc(10 + 5 * 2);
        blob[lpwr_gr_pg_offset..lpwr_gr_pg_offset + 4].copy_from_slice(&[0x10, 10, 5, 2]);
        put_u32(&mut blob, lpwr_gr_pg_offset + 10, 1);
        put_u32(&mut blob, lpwr_gr_pg_offset + 15, 0);

        let lpwr_gr_rg_offset = alloc(12 + 2);
        blob[lpwr_gr_rg_offset..lpwr_gr_rg_offset + 4].copy_from_slice(&[0x10, 12, 1, 2]);
        blob[lpwr_gr_rg_offset + 12] = 1;

        let lpwr_nvdec_offset = alloc(10 + 2 * 2);
        blob[lpwr_nvdec_offset..lpwr_nvdec_offset + 4].copy_from_slice(&[0x10, 10, 2, 2]);
        put_u16(&mut blob, lpwr_nvdec_offset + 10, 1);

        // 12. Fan tables (0x1D, 0x1E, 0x20, 0x80, 0x83) with 2 active channels
        let fan_cooler_offset = alloc(9 + 0x1A * 4);
        let fan_policy_offset = alloc(4 + 0x33 * 0x0B);
        let fan_mapping_offset = alloc(4 + 5 * 4);
        let fan_control_offset = alloc(4 + 0x0D * 4);
        let fan_speed_offset = alloc(4 + 6 * 4);
        blob[fan_cooler_offset..fan_cooler_offset + 8].copy_from_slice(&[0x10, 9, 0x1A, 4, 0, 1, 0xFF, 0xFF]);
        blob[fan_policy_offset..fan_policy_offset + 4].copy_from_slice(&[0x20, 4, 0x33, 0x0B]);
        blob[fan_mapping_offset..fan_mapping_offset + 4].copy_from_slice(&[0x10, 4, 5, 4]);
        blob[fan_control_offset..fan_control_offset + 4].copy_from_slice(&[0x10, 4, 0x0D, 4]);
        blob[fan_speed_offset..fan_speed_offset + 4].copy_from_slice(&[0x10, 4, 6, 4]);
        for i in 0..2 {
            let row = fan_cooler_offset + 9 + 0x1A * i;
            blob[row] = 1;
            blob[row + 2] = 30;
            blob[row + 3] = 100;
            blob[row + 11..row + 14].copy_from_slice(&27_000u32.to_le_bytes()[..3]);
            put_u16(&mut blob, row + 14, 1000);
            put_u16(&mut blob, row + 16, 3200);

            let pol = fan_policy_offset + 4 + 0x33 * i;
            blob[pol] = 1;
            blob[pol + 1] = 1;
            blob[pol + 14..pol + 17].copy_from_slice(&[30, 60, 100]);
            put_u16(&mut blob, pol + 18, 960);
            put_u16(&mut blob, pol + 20, 1000);
            put_u16(&mut blob, pol + 22, 1920);
            put_u16(&mut blob, pol + 24, 2000);
            put_u16(&mut blob, pol + 26, 2560);
            put_u16(&mut blob, pol + 28, 3000);
            blob[pol + FAN_POLICY_FLAG_OFFSET] = 0x01;

            let map = fan_mapping_offset + 4 + 5 * i;
            blob[map] = 1;
            blob[map + 1] = i as u8;

            let ctl = fan_control_offset + 4 + 0x0D * i;
            blob[ctl] = 1;
            blob[ctl + 2] = i as u8;
            blob[ctl + 5] = 0x30 | (1u8 << i);

            let spd = fan_speed_offset + 4 + 6 * i;
            blob[spd] = 1;
            blob[spd + 1] = i as u8;
            put_u16(&mut blob, spd + 2, 1500);
        }
        // One extra curve at policy index 4
        let extra4 = fan_policy_offset + 4 + 0x33 * 4;
        blob[extra4] = 1;
        blob[extra4 + 14..extra4 + 17].copy_from_slice(&[30, 70, 100]);
        blob[extra4 + FAN_POLICY_FLAG_OFFSET] = 0x03;

        // 13. P+0x104 table (object 0xA7): 5 + 21 * 1 = 26 bytes
        let p104_size = 5 + 21;
        let p104_offset = alloc(p104_size);
        blob[p104_offset..p104_offset + 4].copy_from_slice(&[0x10, 5, 21, 1]);
        blob[p104_offset + 5] = 1;
        put_u16(&mut blob, p104_offset + 10, 0xFFFF);
        put_u16(&mut blob, p104_offset + 12, 0xFFFF);

        // --- Wire BIT P and C pointers (virtual offset excludes EFI) ---
        let to_vptr = |phys: usize| -> u32 {
            if phys >= efi_start + efi_size {
                (phys - efi_size - legacy_start) as u32
            } else {
                (phys - legacy_start) as u32
            }
        };
        put_u32(&mut blob, bit_c_data + 8, to_vptr(clocks_offset));
        put_u32(&mut blob, bit_c_data + 0x0C, to_vptr(clk_prog_offset));
        put_u32(&mut blob, bit_c_data + 0x10, to_vptr(fll_offset));

        put_u32(&mut blob, bit_p_data + 0x20, to_vptr(vfe_offset));
        put_u32(&mut blob, bit_p_data + 0x28, to_vptr(devices_offset));
        put_u32(&mut blob, bit_p_data + 0x2C, to_vptr(power_offset));
        put_u32(&mut blob, bit_p_data + 0x3C, to_vptr(channels_offset));
        put_u32(&mut blob, bit_p_data + 0x50, to_vptr(thermal_offset));
        put_u32(&mut blob, bit_p_data + 0x58, to_vptr(fan_cooler_offset));
        put_u32(&mut blob, bit_p_data + 0x5C, to_vptr(fan_policy_offset));
        put_u32(&mut blob, bit_p_data + 0x64, to_vptr(fan_mapping_offset));
        put_u32(&mut blob, bit_p_data + 0x68, to_vptr(rail_offset));
        put_u32(&mut blob, bit_p_data + 0x70, to_vptr(volt_pol_offset));
        put_u32(&mut blob, bit_p_data + 0x80, to_vptr(lpwr_gr_pg_offset));
        put_u32(&mut blob, bit_p_data + 0x98, to_vptr(factory_offset));
        put_u32(&mut blob, bit_p_data + 0xA8, to_vptr(perf_ctrl_offset));
        put_u32(&mut blob, bit_p_data + 0xAC, to_vptr(perf_pol_offset));
        put_u32(&mut blob, bit_p_data + 0xD4, to_vptr(lpwr_gr_rg_offset));
        put_u32(&mut blob, bit_p_data + 0xDC, to_vptr(fan_control_offset));
        put_u32(&mut blob, bit_p_data + 0xE0, to_vptr(fan_speed_offset));
        put_u32(&mut blob, bit_p_data + 0xF4, to_vptr(profiles_offset));
        put_u32(&mut blob, bit_p_data + 0x104, to_vptr(p104_offset));
        put_u32(&mut blob, bit_p_data + 0x11C, to_vptr(lpwr_nvdec_offset));

        // --- Main object directory inside meta at meta_start + 0x300 ---
        let main_dir_at = meta_start + 0x300;
        let main_objs: Vec<(u32, usize, usize)> = vec![
            (0xFB, meta_pcir + 0x40, 0x20),
            (0xBE, meta_pcir, 0x18),
            (0x03, clocks_offset, clocks_size),
            (0x04, clk_prog_offset, clk_prog_size),
            (0x05, fll_offset, fll_size),
            (0x12, devices_offset, devices_size),
            (0x13, power_offset, power_obj_size),
            (0x14, vfe_offset, vfe_size),
            (0x16, channels_offset, channels_size),
            (0x1B, thermal_offset, thermal_size),
            (0x1D, fan_cooler_offset, 9 + 0x1A * 4),
            (0x1E, fan_policy_offset, 4 + 0x33 * 0x0B),
            (0x20, fan_mapping_offset, 4 + 5 * 4),
            (0x26, factory_offset, 27),
            (0x39, lpwr_gr_pg_offset, 10 + 5 * 2),
            (0x60, perf_ctrl_offset, perf_ctrl_size),
            (0x61, perf_pol_offset, perf_pol_size),
            (0x7E, lpwr_gr_rg_offset, 12 + 2),
            (0x80, fan_control_offset, 4 + 0x0D * 4),
            (0x83, fan_speed_offset, 4 + 6 * 4),
            (0xA7, p104_offset, p104_size),
            (0xB4, lpwr_nvdec_offset, 10 + 2 * 2),
        ];
        let main_base = main_dir_at + 16 + main_objs.len() * 60;
        assert!(main_base <= meta_pcir);
        put_u32(&mut blob, main_dir_at, 3);
        put_u32(&mut blob, main_dir_at + 4, 16);
        put_u32(&mut blob, main_dir_at + 8, main_objs.len() as u32);
        put_u32(&mut blob, main_dir_at + 12, device as u32);
        for (i, &(oid, data, size)) in main_objs.iter().enumerate() {
            let hdr = main_dir_at + 16 + i * 60;
            put_u32(&mut blob, hdr, oid);
            put_u32(&mut blob, hdr + 4, (data - main_base) as u32);
            put_u32(&mut blob, hdr + 8, size as u32);
        }

        // --- Optional legacy object directory at legacy_start + 0x300 ---
        if with_legacy_dir {
            let leg_dir_at = legacy_start + 0x300;
            let leg_objs: Vec<(u32, usize, usize)> = vec![
                (0xFA, legacy_pcir + 0x20, 0x20),
                (0xBD, legacy_pcir, 0x18),
                (0x21, rail_offset, rail_size),
                (0x35, rail_offset, rail_size + 0x40), // overlapping superset object like real ROMs
            ];
            let leg_base = leg_dir_at + 16 + leg_objs.len() * 60;
            assert!(leg_base <= legacy_pcir);
            put_u32(&mut blob, leg_dir_at, 3);
            put_u32(&mut blob, leg_dir_at + 4, 16);
            put_u32(&mut blob, leg_dir_at + 8, leg_objs.len() as u32);
            put_u32(&mut blob, leg_dir_at + 12, device as u32);
            for (i, &(oid, data, size)) in leg_objs.iter().enumerate() {
                let hdr = leg_dir_at + 16 + i * 60;
                put_u32(&mut blob, hdr, oid);
                put_u32(&mut blob, hdr + 4, (data - leg_base) as u32);
                put_u32(&mut blob, hdr + 8, size as u32);
            }
        }

        let mut fixture = Self {
            blob,
            legacy_start,
            legacy_size,
            efi_start,
            efi_size,
            meta_start,
            meta_size,
            npds_start,
            npds_size,
            rail_offset,
            vfe_offset,
            power_offset,
            profiles_offset,
            clocks_offset,
            clk_prog_offset,
            fll_offset,
            channels_offset,
            devices_offset,
            thermal_offset,
            factory_offset,
            perf_ctrl_offset,
            perf_pol_offset,
            lpwr_gr_pg_offset,
            lpwr_gr_rg_offset,
            lpwr_nvdec_offset,
            fan_cooler_offset,
            fan_policy_offset,
            fan_mapping_offset,
            fan_control_offset,
            fan_speed_offset,
            p104_offset,
            volt_pol_offset,
            has_legacy_dir: with_legacy_dir,
        };
        fixture.rehash();
        fixture
    }

    fn vars_at(&self) -> usize {
        self.vfe_offset + 14
    }

    fn eqs_at(&self) -> usize {
        self.vars_at() + 255 * 29
    }

    fn rehash(&mut self) {
        let parsed = BlackwellRom::parse(self.blob.clone(), "<synthetic>").expect("synthetic ROM must parse");
        for obj in &parsed.objects {
            let h = sha384_bytes(&self.blob[obj.data..obj.data + obj.size]);
            self.blob[obj.hash_offset..obj.hash_offset + 48].copy_from_slice(&h);
        }
        let d = parsed.directory;
        let dh = sha384_bytes(&self.blob[d.header..d.data_base]);
        self.blob[d.digest_offset..d.digest_offset + 48].copy_from_slice(&dh);

        if let Some(ld) = parsed.legacy_directory {
            for obj in &parsed.legacy_objects {
                let h = sha384_bytes(&self.blob[obj.data..obj.data + obj.size]);
                self.blob[obj.hash_offset..obj.hash_offset + 48].copy_from_slice(&h);
            }
            let ldh = sha384_bytes(&self.blob[ld.header..ld.data_base]);
            self.blob[ld.digest_offset..ld.digest_offset + 48].copy_from_slice(&ldh);
        }

        for &(start, end) in &[
            (self.legacy_start, self.legacy_start + self.legacy_size),
            (self.efi_start, self.efi_start + self.efi_size),
            (self.meta_start, self.meta_start + self.meta_size),
            (self.npds_start, self.npds_start + self.npds_size),
        ] {
            let sum = self.blob[start..end].iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
            self.blob[end - 1] = self.blob[end - 1].wrapping_sub(sum);
        }
    }

    fn parse(&self) -> BlackwellRom {
        BlackwellRom::parse(self.blob.clone(), "<synthetic>").expect("parse")
    }

    fn install_hooks(&mut self) {
        let rom = self.parse();
        let hooks = rom.runtime_hooks().expect("hooks");
        assert_eq!(hooks.state, RuntimeHooksState::Off);
        assert!(hooks.blocked.is_none());
        let mut patches: Vec<(usize, Vec<u8>)> = Vec::new();
        for (slot, &w) in hooks.slots.iter().zip(hooks.words[&1].iter()) {
            patches.push((slot.selector_offset, (w as u16).to_le_bytes().to_vec()));
        }
        for (at, data) in &hooks.writes[&1] {
            patches.push((*at, data.clone()));
        }
        let refs: Vec<(usize, &[u8])> = patches.iter().map(|(a, d)| (*a, d.as_slice())).collect();
        let (patched, _) = rom.patch(&refs).expect("patch hooks");
        self.blob = patched;
    }
}

#[test]
fn parse_integrity_legacy_directory_and_ownership() {
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();
    assert_eq!(rom.legacy.device, 0x2B85);
    assert_eq!(rom.image_regions.len(), 2);
    assert!(rom.legacy_valid());
    let report = rom.integrity_report();
    assert!(report.valid);
    assert!(report.bad_object_ids.is_empty());
    assert!(report.directory_sha384_valid);
    assert_eq!(report.image_checksums, vec![0, 0]);
    assert_eq!(report.cryptographic_signature, "not verified");
    assert!(report.legacy_directory.as_ref().unwrap().directory_sha384_valid);

    // JSON key order and exact schema check
    let val = rom.integrity();
    let keys: Vec<&String> = val.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        vec![
            "object_count",
            "bad_object_ids",
            "directory_sha384_valid",
            "image_checksums",
            "pci_image_checksums",
            "legacy_directory",
            "valid",
            "cryptographic_signature",
        ]
    );

    // Legacy ownership picks smallest overlapping object (0x21 < 0x35)
    let owner = rom.write_owner(fx.rail_offset + 5, 2).unwrap();
    assert_eq!(owner.id, 0x21);
    // Writing outside rail table inside legacy is refused
    let err = rom.write_owner(fx.volt_pol_offset, 2).unwrap_err();
    assert!(err.message.contains("limited to the rail table"));
    // Main object ownership works
    assert_eq!(rom.write_owner(fx.power_offset + 0x38, 4).unwrap().id, 0x13);

    // Corrupting one byte breaks main object hash and validity
    fx.blob[fx.power_offset + 10] ^= 0xFF;
    let bad = fx.parse();
    let bad_rep = bad.integrity_report();
    assert!(!bad_rep.valid);
    assert_eq!(bad_rep.bad_object_ids, vec![0x13]);

    // Without legacy directory: legacy_directory is None, legacy writes refused
    let no_leg = SyntheticBlackwell::new(0x2B85, 2, false);
    let rom_nl = no_leg.parse();
    assert!(rom_nl.legacy_directory.is_none());
    assert!(!rom_nl.legacy_valid());
    assert!(rom_nl.write_owner(no_leg.rail_offset + 5, 2).is_err());
    assert!(rom_nl.integrity_report().valid);
    assert!(fx.has_legacy_dir);
    let _ = (
        fx.channels_offset,
        fx.devices_offset,
        fx.thermal_offset,
        fx.factory_offset,
    );
    let _ = (
        fx.perf_ctrl_offset,
        fx.perf_pol_offset,
        fx.lpwr_gr_pg_offset,
        fx.lpwr_gr_rg_offset,
        fx.lpwr_nvdec_offset,
    );
    let _ = (
        fx.fan_cooler_offset,
        fx.fan_policy_offset,
        fx.fan_mapping_offset,
        fx.fan_control_offset,
        fx.fan_speed_offset,
    );
    let _ = (fx.p104_offset, fx.fll_offset, fx.clk_prog_offset, fx.clocks_offset);
}

#[test]
fn parse_rejects_structural_corruption() {
    // Empty blob
    assert!(BlackwellRom::parse(Vec::<u8>::new(), "<empty>").is_err());

    // Bad EFI PCI identity
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    put_u16(&mut fx.blob, fx.efi_start + 0x44, 0x1234);
    assert_eq!(
        BlackwellRom::parse(fx.blob.clone(), "<bad-efi>").unwrap_err().message,
        "EFI PCI identity disagrees with the legacy image"
    );

    // Mismatched meta chip identity
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    put_u16(&mut fx.blob, fx.meta_start + 0x0D06, 0x2C05);
    assert_eq!(
        BlackwellRom::parse(fx.blob.clone(), "<bad-meta>").unwrap_err().message,
        "metadata chip identity disagrees with the legacy image"
    );

    // Non-last NPDS image
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    fx.blob[fx.npds_start + 0x20 + 0x15] = 0x00;
    assert_eq!(
        BlackwellRom::parse(fx.blob.clone(), "<non-last>").unwrap_err().message,
        "NPDS identity or last-image flag is inconsistent"
    );

    // Duplicate object ID in main directory
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();
    let second_table_hdr = rom.objects[3].header;
    put_u32(&mut fx.blob, second_table_hdr, rom.objects[2].id);
    assert_eq!(
        BlackwellRom::parse(fx.blob.clone(), "<dup-oid>").unwrap_err().message,
        "duplicate object IDs"
    );
}

#[test]
fn clocks_dram_gpc_thermal_factory_perf_cf_lpwr_and_fans() {
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();

    // Clocks
    let clocks = rom.clock_ranges().unwrap();
    assert_eq!(clocks.len(), 9);
    assert_eq!(clocks[0].domain, "GPC");
    assert_eq!(clocks[2].domain, "DRAM");
    assert_eq!((clocks[0].minimum_mhz, clocks[0].maximum_mhz), (-500, 1000));

    // DRAM points
    let dram = rom.dram_points().unwrap();
    assert_eq!(dram.points.len(), 5);
    assert_eq!(dram.points[4].mhz, 14001);

    // GPC curve (stock -> free slot 16, current 0)
    let gpc = rom.gpc_curve().unwrap();
    assert_eq!(gpc.root, 12);
    assert_eq!(gpc.slot, 16);
    assert_eq!(gpc.current, 0);

    // Link a +150 MHz GPC curve offset at slot 16 and verify detection
    let eq12 = fx.eqs_at() + 12 * 25;
    fx.blob[eq12 + 2] = 16;
    fx.blob[eq12 + 24] = 0;
    let eq16 = fx.eqs_at() + 16 * 25;
    fx.blob[eq16..eq16 + 25].copy_from_slice(&vfe_constant_mhz(25, 3, 150.0));
    fx.rehash();
    assert_eq!(fx.parse().gpc_curve().unwrap().current, 150);

    // Reset GPC offset
    let fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();

    // Thermal policies
    let th = rom.thermal_policies().unwrap().unwrap();
    assert_eq!(th.header_size, 12);
    assert_eq!(th.entries.len(), 2);
    assert_eq!(th.entries[0].temperatures_raw, [2080, 2656, 2816]);

    // Factory clocks
    let fc = rom.factory_clocks().unwrap().unwrap();
    assert!(fc.reviewed);
    assert_eq!(fc.size, Some(27));
    assert_eq!(fc.header, FACTORY_CLOCK_HEADER);
    assert_eq!(fc.offsets[0].khz, -15_000);
    assert_eq!(fc.clocks[1].khz, 2_610_000);

    // PERF_CF
    let cf = rom.perf_cf().unwrap().unwrap();
    assert_eq!(cf.controllers.entries.len(), 3);
    assert_eq!(cf.controllers.entries[0].target_raw, 0x0CCC);
    assert_eq!(cf.policies.entries.len(), 2);
    assert!(cf.policies.entries[0].active);
    assert!(!cf.policies.entries[1].active);

    // LPWR tables
    let gr_pg = rom.lpwr_table("gr_pg").unwrap().unwrap();
    assert_eq!(gr_pg.entries[0].value, 1);
    let gr_rg = rom.lpwr_table("gr_rg").unwrap().unwrap();
    assert_eq!(gr_rg.entries[0].value, 1);
    let nvdec = rom.lpwr_table("nvdec").unwrap().unwrap();
    assert_eq!(nvdec.entries[0].value, 1);
    assert!(rom.lpwr_table("difr").unwrap().is_none());
    assert!(rom.lpwr_table("nonexistent").is_err());

    // Fan regions and coolers
    assert_eq!(rom.fan_regions().len(), 5);
    let fans = rom.fan_coolers().unwrap().unwrap();
    assert_eq!(fans.channels, vec![0, 1]);
    assert_eq!(fans.rows[0].pwm_frequency_hz, 27_000);
    assert_eq!(fans.rows[0].rpm_maximum, 3200);
    assert!(fans.rows[0].stored);
    assert_eq!(fans.extra_curves.len(), 1);
    assert_eq!(fans.extra_curves[0].index, 4);
    assert_eq!(fans.extra_curves[0].flag_byte, 0x03);

    // Notebook all-0xFF inactive fans return None
    let mut nb = SyntheticBlackwell::new(0x2C59, 2, true);
    nb.blob[nb.fan_cooler_offset + 4..nb.fan_cooler_offset + 8].fill(0xFF);
    for i in 0..4 {
        nb.blob[nb.fan_cooler_offset + 9 + 0x1A * i] = 0;
        nb.blob[nb.fan_policy_offset + 4 + 0x33 * i] = 0;
        nb.blob[nb.fan_mapping_offset + 4 + 5 * i] = 0;
        nb.blob[nb.fan_control_offset + 4 + 0x0D * i] = 0;
        nb.blob[nb.fan_speed_offset + 4 + 6 * i] = 0;
    }
    nb.rehash();
    assert!(nb.parse().fan_coolers().unwrap().is_none());
}

#[test]
fn power_profiles_selection_sense_levels_notebook_and_chains() {
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();

    // Base matches profile 0; intermediate sense level code 1 reaches profile 1
    assert_eq!(rom.matching_power_profiles().unwrap().len(), 1);
    assert!(rom.selected_top_profile().is_err());
    let sense = rom.sense_level_profiles();
    assert_eq!(sense.len(), 1);
    assert_eq!(sense[0].0, 1);
    assert_eq!(sense[0].1, 300_000);
    assert_eq!(sense[0].2.index, 1);

    // Raise base table above profile 0 -> selected_top_profile picks profile 0 (XOC-style)
    for idx in [2usize, 7, 8] {
        let row = fx.power_offset + 0x38 + idx * 0x66;
        put_u32(&mut fx.blob, row + 17, 1_000_000);
        put_u32(&mut fx.blob, row + 21, 1_000_000);
    }
    put_u32(&mut fx.blob, fx.power_offset + 0x38 + 9 * 0x66 + 17, 90_000);
    put_u32(&mut fx.blob, fx.power_offset + 0x38 + 9 * 0x66 + 21, 90_000);
    fx.rehash();
    let rom2 = fx.parse();
    assert!(rom2.matching_power_profiles().unwrap().is_empty());
    let top = rom2.selected_top_profile().unwrap();
    assert_eq!(top.index, 0);
    assert_eq!(top.selection_code, 3);
    assert_eq!(top.selection_power_raw, 600_000);
    assert_eq!(top.values[&(8, PowerProfileField::Maximum)], 600_000);
    assert!(rom2.top_power_profile().is_some());

    // Break profile 0 ordering (default > maximum) -> structured details error
    let def_off = top
        .entries
        .iter()
        .find(|e| e.policy == 8 && e.field == PowerProfileField::Default)
        .unwrap()
        .value_offset;
    put_u32(&mut fx.blob, def_off, 700_000);
    fx.rehash();
    let err = fx.parse().selected_top_profile().unwrap_err();
    assert_eq!(
        err.details,
        json!({ "policy": 8, "field": "default", "ordering": true })
    );

    // Notebook layout + runtime_limit_slot + notebook_base_tgp
    let mut nb = SyntheticBlackwell::new(0x2C59, 2, true);
    nb.blob[nb.power_offset + 21..nb.power_offset + 24].copy_from_slice(&[0xFF, 0xFF, 2]);
    let r2 = nb.power_offset + 0x38 + 2 * 0x66;
    nb.blob[r2..r2 + NOTEBOOK_TGP_ROW_PREFIX.len()].copy_from_slice(&NOTEBOOK_TGP_ROW_PREFIX);
    put_u32(&mut nb.blob, r2 + 13, 5_000);
    put_u32(&mut nb.blob, r2 + 17, 95_000);
    put_u32(&mut nb.blob, r2 + 21, 175_000);
    put_u32(&mut nb.blob, r2 + NOTEBOOK_BASE_TGP_OFFSET, 150_000);
    for idx in [7usize, 8] {
        let r = nb.power_offset + 0x38 + idx * 0x66;
        nb.blob[r] = 0;
        put_u32(&mut nb.blob, r + 21, 0);
    }
    nb.rehash();
    let nb_rom = nb.parse();
    assert!(nb_rom.notebook_power_layout().unwrap());
    let slot = nb_rom.runtime_limit_slot().unwrap().unwrap();
    assert_eq!(slot.row, 2);
    assert_eq!(slot.state, 0);
    let base_tgp = nb_rom.notebook_base_tgp().unwrap().unwrap();
    assert_eq!(base_tgp.value_raw, 150_000);
    assert_eq!(base_tgp.rated_raw, 95_000);
    assert_eq!(base_tgp.maximum_raw, 175_000);

    // Power channel / device chain and single-rail vs split-rail
    assert!(nb_rom.split_rail());
    assert!(!nb_rom.single_rail());
    assert!(nb_rom.nvvdd_channel_chain(26));
    assert!(!nb_rom.nvvdd_channel_chain(2));
    assert_eq!(nb_rom.power_channel(2).unwrap(), CONNECTOR_INPUT_CHANNEL.as_slice());

    let single = SyntheticBlackwell::new(0x2D04, 1, true);
    assert!(single.parse().single_rail());
    assert!(!single.parse().split_rail());
}

#[test]
fn rail_equations_vmin_trees_follow_ov_and_report() {
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();

    let eqs = rom.rail_equations().unwrap();
    assert_eq!(eqs.len(), 8);
    assert!(eqs[0].layout_recognized);
    assert_eq!(eqs[0].output_maximum_uv, Some(1_100_000.0));
    assert!(eqs[3].absent); // NVVDD INFO VMIN (+0x21) = 0xFFFF

    let limits = rom.rail_limits().unwrap();
    assert_eq!(limits.len(), 2);
    assert_eq!(limits[0].output_maximum_uv, 1_100_000.0);
    assert_eq!(limits[1].output_maximum_uv, 1_050_000.0);

    // VMIN: NVVDD is dedicated constant 800 mV; MSVDD is stock min-max tree (3 nodes)
    let vmins = rom.rail_vmin().unwrap();
    assert_eq!(vmins[0].value_uv, Some(800_000.0));
    assert!(vmins[0].pinned);
    assert!(vmins[0].tree.is_none());
    assert_eq!(vmins[1].value_uv, None);
    assert!(!vmins[1].pinned);
    let tree = vmins[1].tree.as_ref().unwrap();
    assert_eq!(tree.state, VminTreeState::Stock);
    assert_eq!(tree.kind, VminTreeKind::MinMax);
    assert_eq!(tree.nodes, 3);

    // Pin MSVDD min-max root clamp to 790 mV and verify pinned state
    let eq9 = fx.eqs_at() + 9 * 25;
    put_f32(&mut fx.blob, eq9 + 3, 790_000.0);
    put_f32(&mut fx.blob, eq9 + 7, 790_000.0);
    fx.rehash();
    let vmins_pinned = fx.parse().rail_vmin().unwrap();
    assert!(vmins_pinned[1].pinned);
    assert_eq!(vmins_pinned[1].value_uv, Some(790_000.0));
    assert_eq!(vmins_pinned[1].tree.as_ref().unwrap().state, VminTreeState::Pinned);

    // Replace eq 9 with a compare root and verify compare tree kind
    fx.blob[eq9..eq9 + 25].copy_from_slice(&compare_voltage_eq(10, 11, VFE_UNCLAMPED));
    fx.rehash();
    assert_eq!(
        fx.parse().rail_vmin().unwrap()[1].tree.as_ref().unwrap().kind,
        VminTreeKind::Compare
    );

    // follow_ov_equation: dedicated NVVDD OV equation (index 2)
    let fov = fx.parse().follow_ov_equation().unwrap().unwrap();
    assert!(fov.dedicated);
    assert_eq!(fov.index, 2);
    assert_eq!(fov.value_uv, 1_200_000.0);

    // Make OV equation shared by pointing MSVDD +0x15 at index 2 -> uses clean copy slot 16
    let msvdd_row = fx.rail_offset + 5 + 65;
    put_u16(&mut fx.blob, msvdd_row + 0x15, 2);
    fx.rehash();
    let fov_shared = fx.parse().follow_ov_equation().unwrap().unwrap();
    assert!(!fov_shared.dedicated);
    assert_eq!(fov_shared.slot, Some(16));

    // Full standalone report works and contains expected top-level keys
    let rep = fx.parse().report().unwrap();
    assert_eq!(rep["pci_device"], "10de:2b85");
    assert_eq!(rep["board_budget_candidate_watts"]["maximum"], 600.0);
}

#[test]
fn runtime_hooks_lifecycle_partial_diagnostics_and_remove_waits() {
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();

    let off = rom.runtime_hooks().unwrap();
    assert_eq!(off.state, RuntimeHooksState::Off);
    assert!(off.blocked.is_none());
    assert!(off.layout);
    assert!(off.unused_tail);
    assert!(off.dirty.is_empty());
    assert_eq!(off.slots.len(), 8);
    assert_eq!(off.new.as_ref().unwrap().variables, (20..28).collect::<Vec<_>>());
    assert_eq!(off.new.as_ref().unwrap().equations, (16..24).collect::<Vec<_>>());

    // Dirty check: non-clean unused variable byte still type 0 -> listed in dirty
    let mut dirty_fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let dirty_at = dirty_fx.vars_at() + 29 * 20 + 2;
    dirty_fx.blob[dirty_at] = 0x55;
    dirty_fx.rehash();
    assert_eq!(dirty_fx.parse().runtime_hooks().unwrap().dirty, vec!["variable 20"]);

    // Install hooks via patch()
    fx.install_hooks();
    let hooked = fx.parse();
    assert!(hooked.integrity_report().valid);
    assert!(hooked.legacy_valid());
    let on = hooked.runtime_hooks().unwrap();
    assert_eq!(on.state, RuntimeHooksState::On);
    assert!(on.blocked.is_none());
    assert_eq!(on.reference, Some(4));
    assert_eq!(hooked.hook_equations(), (16..24).collect::<BTreeSet<_>>());
    // Decoders follow installed hooks transparently
    assert_eq!(hooked.rail_limits().unwrap()[0].rel_equation_index_inferred, 0);
    assert_eq!(hooked.rail_vmin().unwrap()[0].value_uv, Some(800_000.0));
    assert!(hooked.rail_equations().unwrap()[0].runtime_hook.is_some());

    // Shared follow_ov_equation is refused while hooks are installed
    let mut shared_hooked = SyntheticBlackwell::new(0x2B85, 2, true);
    put_u16(&mut shared_hooked.blob, shared_hooked.rail_offset + 5 + 65 + 0x15, 2);
    shared_hooked.rehash();
    shared_hooked.install_hooks();
    let fov_msg = shared_hooked.parse().follow_ov_equation().unwrap().unwrap_err();
    assert!(fov_msg.contains("runtime_voltage_offsets"));

    // Taking the next equation after installed hooks (eq 24) blocks removal with HOOK_REMOVE_WAITS
    let mut waits = SyntheticBlackwell::new(0x2B85, 2, true);
    waits.install_hooks();
    let eq24 = waits.eqs_at() + 24 * 25;
    waits.blob[eq24..eq24 + 25].copy_from_slice(&const_voltage_eq(1, 700_000.0));
    waits.rehash();
    let wait_rep = waits.parse().runtime_hooks().unwrap();
    assert_eq!(wait_rep.state, RuntimeHooksState::On);
    assert_eq!(wait_rep.blocked.as_deref(), Some(HOOK_REMOVE_WAITS));

    // Remove hooks cleanly back to stock via patch()
    let mut rm_patches: Vec<(usize, Vec<u8>)> = Vec::new();
    for (slot, &w) in on.slots.iter().zip(on.words[&0].iter()) {
        rm_patches.push((slot.selector_offset, (w as u16).to_le_bytes().to_vec()));
    }
    for (at, data) in &on.writes[&0] {
        rm_patches.push((*at, data.clone()));
    }
    let rm_refs: Vec<(usize, &[u8])> = rm_patches.iter().map(|(a, d)| (*a, d.as_slice())).collect();
    let (removed_bytes, _) = hooked.patch(&rm_refs).unwrap();
    let restored = BlackwellRom::parse(removed_bytes, "<restored>").unwrap();
    assert!(restored.integrity_report().valid);
    assert!(restored.legacy_valid());
    assert_eq!(restored.runtime_hooks().unwrap().state, RuntimeHooksState::Off);

    // Partial hook: corrupt one hook variable byte -> partial + HOOK_PARTIAL_DIAGNOSTIC
    let mut partial_fx = SyntheticBlackwell::new(0x2B85, 2, true);
    partial_fx.install_hooks();
    let var0_off = partial_fx.parse().runtime_hooks().unwrap().slots[0]
        .variable_offset
        .unwrap();
    partial_fx.blob[var0_off] = 1;
    partial_fx.rehash();
    let p_rom = partial_fx.parse();
    let p_rep = p_rom.runtime_hooks().unwrap();
    assert_eq!(p_rep.state, RuntimeHooksState::Partial);
    assert!(p_rep.blocked.as_deref().unwrap().starts_with(HOOK_PARTIAL_BLOCKED));
    assert_eq!(
        p_rom.rail_equations().unwrap()[0].diagnostic.as_deref(),
        Some(HOOK_PARTIAL_DIAGNOSTIC)
    );
    assert_eq!(p_rom.rail_limits().unwrap_err().message, HOOK_PARTIAL_DIAGNOSTIC);
}

#[test]
fn vfe_layout_document_exact_bytes_and_all_refusals() {
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let stock_img = from_bytes(&fx.blob, "<stock>");

    // Stock GB20x image: layout_document -> NO_RUNTIME_HOOKS, payload_layout -> Ok(None)
    let err = layout_document(&stock_img).unwrap_err();
    assert_eq!(err.code, "NO_RUNTIME_HOOKS");
    assert_eq!(err.details, json!({ "state": "off" }));
    assert_eq!(payload_layout(&fx.blob, "<stock>").unwrap(), None);

    // Arbitrary / non-GB20x bytes -> payload_layout returns Ok(None), layout_document returns UNSUPPORTED_ARCHITECTURE
    assert_eq!(payload_layout(b"REVIEWED ROM payload", "<raw>").unwrap(), None);
    let non_gb20x = from_bytes(b"not a rom", "<raw>");
    assert_eq!(
        layout_document(&non_gb20x).unwrap_err().code,
        "UNSUPPORTED_ARCHITECTURE"
    );

    // Hooked image: exact document, key order, bitmaps, and 2-space LF ASCII JSON bytes
    fx.install_hooks();
    let hooked_img = from_bytes(&fx.blob, "<hooked>");
    let doc = layout_document(&hooked_img).unwrap();
    let val = layout_document_value(&hooked_img).unwrap();
    let bytes_typed = layout_bytes(&doc);
    let bytes_val = layout_bytes(&val);
    assert_eq!(bytes_typed, bytes_val);
    assert!(bytes_typed.ends_with(b"\n"));
    assert!(!bytes_typed.ends_with(b"\r\n"));
    assert!(bytes_typed.is_ascii());
    assert_eq!(payload_layout(&fx.blob, "<hooked>").unwrap(), Some(bytes_typed.clone()));

    let parsed_json: Value = serde_json::from_slice(&bytes_typed).unwrap();
    let top_keys: Vec<&String> = parsed_json.as_object().unwrap().keys().collect();
    assert_eq!(
        top_keys,
        vec![
            "schema_version",
            "image_sha256",
            "reference_variable",
            "variable_bitmap_hex",
            "equation_bitmap_hex",
            "slots",
        ]
    );
    let slot_keys: Vec<&String> = parsed_json["slots"][0].as_object().unwrap().keys().collect();
    assert_eq!(
        slot_keys,
        vec!["rail", "field", "wrapper", "next", "variable", "min_uv", "max_uv"]
    );
    assert_eq!(doc.schema_version, SCHEMA);
    assert_eq!(doc.image_sha256, sha256_hex(&fx.blob));
    assert_eq!(doc.reference_variable, 4);
    assert_eq!(doc.variable_bitmap_hex.len(), MASK_BYTES.0 * 2);
    assert_eq!(doc.equation_bitmap_hex.len(), MASK_BYTES.1 * 2);
    assert_eq!(doc.slots.len(), 8);
    assert!(doc
        .slots
        .iter()
        .all(|s| (s.min_uv, s.max_uv) == (-VFE_HOOK_LIMIT_UV, VFE_HOOK_LIMIT_UV)));

    // Gap in unused VFE variables (var 254 nonzero) -> VFE_LAYOUT_REFUSED
    let mut gap_v = fx.blob.clone();
    gap_v[fx.vars_at() + 29 * 254] = 1;
    let mut gap_v_fx = SyntheticBlackwell::new(0x2B85, 2, true);
    gap_v_fx.blob = gap_v;
    gap_v_fx.rehash();
    assert_eq!(
        payload_layout(&gap_v_fx.blob, "<gap-v>").unwrap_err().code,
        "VFE_LAYOUT_REFUSED"
    );

    // Gap in unused VFE equations (eq 2047 nonzero) -> VFE_LAYOUT_REFUSED
    let mut gap_e = fx.blob.clone();
    gap_e[fx.eqs_at() + 25 * 2047] = 1;
    let mut gap_e_fx = SyntheticBlackwell::new(0x2B85, 2, true);
    gap_e_fx.blob = gap_e;
    gap_e_fx.rehash();
    assert_eq!(
        payload_layout(&gap_e_fx.blob, "<gap-e>").unwrap_err().code,
        "VFE_LAYOUT_REFUSED"
    );

    // Partial hook -> NO_RUNTIME_HOOKS from payload_layout
    let mut partial = SyntheticBlackwell::new(0x2B85, 2, true);
    partial.blob = fx.blob.clone();
    let voff = partial.parse().runtime_hooks().unwrap().slots[0]
        .variable_offset
        .unwrap();
    partial.blob[voff] = 1;
    partial.rehash();
    assert_eq!(
        payload_layout(&partial.blob, "<partial>").unwrap_err().code,
        "NO_RUNTIME_HOOKS"
    );

    // Re-verification of every document rule via document_from_hooks mutations
    type HookMutator = fn(&mut vbios_core::rom::blackwell::RuntimeHooksReport);
    let rom = fx.parse();
    let base_hooks = rom.runtime_hooks().unwrap();
    let mutations: [HookMutator; 8] = [
        |r| r.reference = r.slots[0].variable.map(|v| v as usize),
        |r| r.reference = None,
        |r| {
            let dup = r.slots.clone();
            r.slots.extend(dup);
        },
        |r| r.slots.clear(),
        |r| r.slots[1].role = r.slots[0].role.clone(),
        |r| {
            r.slots[1].variable = r.slots[0].variable;
            r.slots[1].variable_offset = r.slots[0].variable_offset;
        },
        |r| r.slots[0].target = r.slots[1].hook.unwrap(),
        |r| {
            let old = r.slots[0].hook.unwrap();
            r.slots[0].hook = Some(0x2000);
            r.slots[0].hook_offset = Some(r.slots[0].hook_offset.unwrap() + 25 * (0x2000 - old));
        },
    ];
    for (i, mutate) in mutations.iter().enumerate() {
        let mut changed = base_hooks.clone();
        mutate(&mut changed);
        let err = document_from_hooks(&fx.blob, &rom, &changed).expect_err(&format!("mutation {i} should be refused"));
        assert_eq!(err.code, "VFE_LAYOUT_REFUSED", "mutation {i}");
    }

    // Verify non-ASCII escaping in layout_bytes produces pure ASCII \uXXXX
    let non_ascii = json!({ "label": "caf\u{00e9}" });
    assert_eq!(
        String::from_utf8(layout_bytes(&non_ascii)).unwrap(),
        "{\n  \"label\": \"caf\\u00e9\"\n}\n"
    );
    // Sanity-check vfe_hook_equation matches stored hook bytes
    let first = &doc.slots[0];
    let stored = &fx.blob[fx.eqs_at() + 25 * first.wrapper..fx.eqs_at() + 25 * first.wrapper + 25];
    assert_eq!(stored, vfe_hook_equation(first.variable, first.next as u16));
}

#[test]
fn patch_overlapping_and_repair_checks() {
    let fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();

    // Overlapping patches fail closed with CONFLICTING_FIELDS
    let err = rom
        .patch(&[
            (fx.power_offset + 0x38 + 21, &[1, 2, 3, 4]),
            (fx.power_offset + 0x38 + 23, &[5, 6]),
        ])
        .unwrap_err();
    assert_eq!(err.code, "CONFLICTING_FIELDS");

    // Patch touching legacy rail table repairs both 0x21 and overlapping 0x35 + legacy directory + legacy checksum
    let (patched, outcome) = rom
        .patch(&[(fx.rail_offset + 5 + 0x19, &900_000u32.to_le_bytes())])
        .unwrap();
    let legacy_obj_ids: Vec<u32> = outcome
        .repairs
        .iter()
        .filter(|r| r.kind == "object_sha384" && r.directory.as_deref() == Some("legacy"))
        .filter_map(|r| r.object_id)
        .collect();
    assert_eq!(legacy_obj_ids, vec![0x21, 0x35]);
    assert!(outcome
        .repairs
        .iter()
        .any(|r| r.kind == "directory_sha384" && r.directory.as_deref() == Some("legacy")));
    let rebuilt = BlackwellRom::parse(patched, "<patched-rail>").unwrap();
    assert!(rebuilt.integrity_report().valid);
    assert!(rebuilt.legacy_valid());
    assert_eq!(rebuilt.rail_equations().unwrap()[0].boot_voltage_uv, 900_000);
}

#[test]
fn ocp_input_slot_connector_and_equation_index_names_checks() {
    let mut fx = SyntheticBlackwell::new(0x2B85, 2, true);
    let rom = fx.parse();

    // Unrecognized fingerprints report association_recognized = false cleanly
    let ocps = rom.output_ocp_policies().unwrap();
    assert_eq!(ocps.len(), 2);
    assert_eq!(ocps[0].logical_rail_id, "NVVDD");
    assert_eq!(ocps[1].logical_rail_id, "MSVDD");
    assert!(!ocps[0].association_recognized);
    assert_eq!(ocps[0].units, "unknown");

    let inp = rom.input_current_policy().unwrap();
    assert_eq!(inp.vbios_row_index, 9);
    assert!(!inp.association_recognized);
    assert!(!inp.linked_limit_recognized);

    let slot = rom.slot_power_policy().unwrap();
    assert_eq!(slot.vbios_row_index, 19);
    assert!(!slot.association_recognized);
    assert!(rom.connector_power_policies().unwrap().is_empty());

    // equation_index_names picks up GPC root 12 from clock programming table
    let names = rom.equation_index_names().unwrap();
    assert!(names.get(&12).is_some_and(|v| v.contains(&"clock programming")));

    // Invalid P+0x104 entry type fails equation_index_names closed
    fx.blob[fx.p104_offset + 5] = 9;
    fx.rehash();
    assert_eq!(
        fx.parse().equation_index_names().unwrap_err().message,
        "the table at P+0x104 has an unreviewed entry type"
    );
}
