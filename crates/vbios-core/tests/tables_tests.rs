//! Comprehensive unit tests for `vbios_core::rom::tables` covering Ada, Ampere, and Turing.

use vbios_core::families::Family;
use vbios_core::rom::structure::{vfe_free_slot, VFE_UNCLAMPED};
use vbios_core::rom::tables::{
    checksum_tail, TableRom, ADA_CLOCK_HEADER, ADA_CLOCK_ROWS, ADA_FAN_TABLES, ADA_RAIL_HEADER, ADA_SELECTION_HEADERS,
    ADA_VFE_PREFIX, AMPERE_RAIL_HEADERS, AMPERE_VFE_PREFIX, CHANNEL_12V, CHECKSUM_PADDING, CONNECTOR_16PIN_PARAMETERS,
    EMPTY_TABLE_TAIL, INPUT_12V_CHANNEL, NVVDD_CURRENT_CHANNEL, NVVDD_POWER_CHANNEL, PROFILE_HEADER, SELECTION_UNUSED,
    SLOT_CHANNEL, TOP_SENSE_CODE, TURING_CLOCK_HEADER, TURING_CLOCK_ROWS, TURING_FAN_TABLES, TURING_POLICY_BYTES,
    TURING_RAIL_HEADER, TURING_VFE_PREFIX, UNIT_WEIGHT,
};

fn fix_checksum(slice: &mut [u8]) {
    let last = slice.len() - 1;
    let sum = slice[..last].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    slice[last] = 0u8.wrapping_sub(sum);
}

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

fn build_pcir_image(size: usize, device: u16, image_type: u8, last: bool) -> Vec<u8> {
    assert_eq!(size % 512, 0);
    let mut img = vec![0u8; size];
    img[0] = 0x55;
    img[1] = 0xAA;
    put_u16(&mut img, 0x18, 0x40);
    let h = 0x40;
    img[h..h + 4].copy_from_slice(b"PCIR");
    put_u16(&mut img, h + 4, 0x10DE);
    put_u16(&mut img, h + 6, device);
    put_u16(&mut img, h + 10, 0x18);
    put_u16(&mut img, h + 0x10, (size / 512) as u16);
    img[h + 0x14] = image_type;
    img[h + 0x15] = if last { 0x80 } else { 0x00 };
    // Standard 15-byte 0xff tail before checksum byte
    let tail_start = size - 16;
    img[tail_start..size - 1].fill(0xFF);
    img
}

fn build_npds_image(size: usize, device: u16, image_type: u8, last: bool) -> Vec<u8> {
    assert_eq!(size % 512, 0);
    let mut img = vec![0u8; size];
    img[0] = b'V';
    img[1] = b'N';
    put_u16(&mut img, 0x18, 0x40);
    let h = 0x40;
    img[h..h + 4].copy_from_slice(b"NPDS");
    put_u16(&mut img, h + 4, 0x10DE);
    put_u16(&mut img, h + 6, device);
    put_u16(&mut img, h + 10, 0x18);
    put_u16(&mut img, h + 0x10, (size / 512) as u16);
    img[h + 0x14] = image_type;
    img[h + 0x15] = if last { 0x80 } else { 0x00 };
    let tail_start = size - 16;
    img[tail_start..size - 1].fill(0xFF);
    img
}

fn install_bit(legacy: &mut [u8], tokens: &[(u8, u8, u16, u16)]) {
    let at = 0x100usize;
    legacy[at..at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
    legacy[at + 6] = 0;
    legacy[at + 7] = 1;
    legacy[at + 8] = 12;
    legacy[at + 9] = 6;
    legacy[at + 10] = tokens.len() as u8;
    let sum = legacy[at..at + 11].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    legacy[at + 11] = 0u8.wrapping_sub(sum);
    for (i, &(tid, version, size, ptr)) in tokens.iter().enumerate() {
        let e = at + 12 + i * 6;
        legacy[e] = tid;
        legacy[e + 1] = version;
        put_u16(legacy, e + 2, size);
        put_u16(legacy, e + 4, ptr);
    }
}

fn write_vfe_quad(buf: &mut [u8], at: usize, size: usize, var: u8, next: u16, floats: [f32; 5], out_byte: u8) {
    buf[at] = 1;
    buf[at + 1] = var;
    buf[at + 2] = (next & 0xFF) as u8;
    for (i, &v) in floats.iter().enumerate() {
        put_f32(buf, at + 3 + 4 * i, v);
    }
    buf[at + 23] = out_byte;
    if size == 25 {
        buf[at + 24] = (next >> 8) as u8;
    }
}

/// Builds a rich synthetic Ada ROM with power, channels, connector, profiles, clocks, DRAM, GPC curve,
/// rails, VFE, fans (including extra curves & policy copy), thermal, factory clocks, PERF_CF, and LPWR.
struct SyntheticAdaOptions {
    with_efi: bool,
    copies: usize,
    nvgi: bool,
    notebook: bool,
    with_profiles: bool,
    with_direct_profile: bool,
    with_vmin_clone: bool,
    with_per_chip_vmin: bool,
    with_policy_copy: bool,
    relocated_tweak_in_legacy: bool,
}

impl Default for SyntheticAdaOptions {
    fn default() -> Self {
        Self {
            with_efi: true,
            copies: 1,
            nvgi: false,
            notebook: false,
            with_profiles: false,
            with_direct_profile: false,
            with_vmin_clone: false,
            with_per_chip_vmin: false,
            with_policy_copy: false,
            relocated_tweak_in_legacy: false,
        }
    }
}

fn build_synthetic_ada(opts: &SyntheticAdaOptions) -> Vec<u8> {
    let legacy_size = 0x4000usize;
    let efi_size = if opts.with_efi { 0x1000usize } else { 0usize };
    let data_size = 0x8000usize;
    let device = 0x2684u16; // RTX 4090

    let mut legacy = build_pcir_image(legacy_size, device, 0, !opts.with_efi);
    let mut efi = if opts.with_efi {
        let mut e = build_pcir_image(efi_size, device, 3, true);
        fix_checksum(&mut e);
        Some(e)
    } else {
        None
    };
    let mut data = build_npds_image(data_size, device, 0xE0, true);

    // Logical offsets: < legacy_size live in legacy; >= legacy_size live in data at (ptr - legacy_size).
    let p_token_data = 0x0200u16;
    let c_token_data = 0x0380u16;
    install_bit(
        &mut legacy,
        &[(b'P', 2, 0x100, p_token_data), (b'C', 2, 0x30, c_token_data)],
    );

    // Relocated payload marker (P+0x08 inside legacy)
    if opts.relocated_tweak_in_legacy {
        put_u32(&mut legacy, p_token_data as usize + 0x08, 0x0800);
    }

    // Rail table at legacy + 0x0500 (P+0x68)
    let rail_log = 0x0500usize;
    put_u32(&mut legacy, p_token_data as usize + 0x68, rail_log as u32);
    legacy[rail_log..rail_log + 5].copy_from_slice(&ADA_RAIL_HEADER);
    let rail_row = rail_log + 5;
    legacy[rail_row..rail_row + 0x1F].fill(0xFF);
    put_u32(&mut legacy, rail_row, 800_000); // boot voltage
    legacy[rail_row + 4] = 2; // REL
    legacy[rail_row + 5] = 3; // ALT
    legacy[rail_row + 6] = 5; // OV
    legacy[rail_row + 7] = 6; // evaluated VMIN
    legacy[rail_row + 11] = 4; // VMIN slot = OV - 1

    // Helper: set P-token or C-token pointer to data-image offset `d`
    let set_p = |leg: &mut [u8], off: usize, d: usize| {
        put_u32(leg, p_token_data as usize + off, (legacy_size + d) as u32);
    };
    let set_c = |leg: &mut [u8], off: usize, d: usize| {
        put_u32(leg, c_token_data as usize + off, (legacy_size + d) as u32);
    };

    // --- Power channel table at data + 0x0100 (P+0x3C) ---
    let ch_at = 0x0100usize;
    set_p(&mut legacy, 0x3C, ch_at);
    data[ch_at] = 0x20;
    data[ch_at + 1] = 6; // hs
    data[ch_at + 2] = 0x1A; // 26 bytes
    data[ch_at + 3] = 0x20; // 32 entries
    data[ch_at + 4] = 6; // relationship entry size
    data[ch_at + 5] = 4; // relationship count
    let ch0 = ch_at + 6;
    data[ch0] = 0x02;
    data[ch0 + 1] = 0xF5;
    data[ch0 + 14] = 0; // rel first
    data[ch0 + 15] = 1; // rel last
                        // ch 1 = slot channel
    data[ch0 + 26..ch0 + 52].copy_from_slice(&SLOT_CHANNEL);
    // ch 2 = 12V input channel
    data[ch0 + 2 * 26..ch0 + 3 * 26].copy_from_slice(&INPUT_12V_CHANNEL);
    // ch 3 = NVVDD power
    data[ch0 + 3 * 26..ch0 + 4 * 26].copy_from_slice(&NVVDD_POWER_CHANNEL);
    // ch 4 = NVVDD current
    data[ch0 + 4 * 26..ch0 + 5 * 26].copy_from_slice(&NVVDD_CURRENT_CHANNEL);
    // ch 5 = 16-pin connector channel (rail 0xDA, provider 0, 16-pin params)
    let ch5 = ch0 + 5 * 26;
    data[ch5] = 5;
    data[ch5 + 1] = 0xDA;
    data[ch5 + 2..ch5 + 8].copy_from_slice(&CHANNEL_12V);
    data[ch5 + 8..ch5 + 15].copy_from_slice(&CONNECTOR_16PIN_PARAMETERS);
    data[ch5 + 15] = 0;
    // ch 6 = 8-pin connector channel (rail 0xFA, provider 1, zero params)
    let ch6 = ch0 + 6 * 26;
    data[ch6] = 5;
    data[ch6 + 1] = 0xFA;
    data[ch6 + 2..ch6 + 8].copy_from_slice(&CHANNEL_12V);
    data[ch6 + 15] = 1;
    // Relationships for ch 0: adds ch 5 and ch 6 with weight 1.0
    let rel_base = ch_at + 6 + 32 * 26;
    data[rel_base] = 1;
    data[rel_base + 1] = 5;
    data[rel_base + 2..rel_base + 6].copy_from_slice(&UNIT_WEIGHT);
    data[rel_base + 6] = 1;
    data[rel_base + 7] = 6;
    data[rel_base + 8..rel_base + 12].copy_from_slice(&UNIT_WEIGHT);

    // --- Power policy table at data + 0x0600 (P+0x2C) ---
    let pwr_at = 0x0600usize;
    set_p(&mut legacy, 0x2C, pwr_at);
    let (pwr_hs, pwr_es) = if opts.notebook {
        (0x34usize, 0x5Busize)
    } else {
        (0x32usize, 0x53usize)
    };
    let pwr_count = 8usize;
    data[pwr_at] = 0x30;
    data[pwr_at + 1] = pwr_hs as u8;
    data[pwr_at + 2] = pwr_es as u8;
    data[pwr_at + 3] = pwr_count as u8;
    if opts.notebook {
        data[pwr_at + 10] = 0xFF;
        data[pwr_at + 11] = 0xFF;
        data[pwr_at + 12] = 0xFF;
        data[pwr_at + 13] = 2;
        data[pwr_at + 38] = 2;
    } else {
        data[pwr_at + 10] = 0; // desktop TGP row 0
    }
    // TGP row (row 2 for notebook, row 0 for desktop)
    let tgp_row_idx = if opts.notebook { 2 } else { 0 };
    let tgp_off = pwr_at + pwr_hs + tgp_row_idx * pwr_es;
    data[tgp_off] = 0x01; // class 1, mW
    data[tgp_off + 1] = 0; // channel 0
    put_u32(&mut data, tgp_off + 2, 100_000);
    put_u32(&mut data, tgp_off + 6, 450_000);
    put_u32(&mut data, tgp_off + 10, 500_000);
    if opts.notebook {
        data[tgp_off + 34..tgp_off + 42].copy_from_slice(&[0x02, 0x2B, 0x07, 0x85, 0x0F, 0x80, 0x10, 0x01]);
        put_u32(&mut data, tgp_off + 87, 475_000);
    }
    // Row 1: slot_power (Ada shape: byte 0 = 4, byte 1 = 1 (ch 1), byte 41 = 1; matches ADA_CONNECTOR_SHAPE)
    // Note: let's also add row 3 as Ada connector on ch 5 (class 4 mW, byte 41 = 1)
    let conn_off = pwr_at + pwr_hs + 3 * pwr_es;
    data[conn_off] = 0x04;
    data[conn_off + 1] = 5;
    put_u32(&mut data, conn_off + 2, 1_000);
    put_u32(&mut data, conn_off + 6, 600_000);
    put_u32(&mut data, conn_off + 10, 600_000);
    data[conn_off + 41] = 1;
    // Row 4: hardware current threshold (class 5 mA) on ch 5
    let thr_off = pwr_at + pwr_hs + 4 * pwr_es;
    data[thr_off] = 0x15; // class 5, mA
    data[thr_off + 1] = 5;
    put_u32(&mut data, thr_off + 2, 1_000);
    put_u32(&mut data, thr_off + 6, 55_000);
    put_u32(&mut data, thr_off + 10, 55_000);
    // Row 5: current limit (class 0 mA) on ch 5
    let cur_off = pwr_at + pwr_hs + 5 * pwr_es;
    data[cur_off] = 0x10; // class 0, mA
    data[cur_off + 1] = 5;
    put_u32(&mut data, cur_off + 2, 1_000);
    put_u32(&mut data, cur_off + 6, 50_000);
    put_u32(&mut data, cur_off + 10, 50_000);
    // Row 6: unrecognized class 4 mW on ch 6 (different byte 41 -> doesn't match ADA_CONNECTOR_SHAPE)
    let loose_off = pwr_at + pwr_hs + 6 * pwr_es;
    data[loose_off] = 0x04;
    data[loose_off + 1] = 6;
    put_u32(&mut data, loose_off + 2, 1_000);
    put_u32(&mut data, loose_off + 6, 150_000);
    put_u32(&mut data, loose_off + 10, 150_000);
    data[loose_off + 41] = 9;

    // --- Power profile table at data + 0x0B00 (P+0xF4) ---
    let prof_at = 0x0B00usize;
    set_p(&mut legacy, 0xF4, prof_at);
    data[prof_at..prof_at + 10].copy_from_slice(&PROFILE_HEADER);
    if opts.with_profiles {
        let s0 = prof_at + 0x0A;
        let s1 = s0 + 0x3D;
        let s2 = s1 + 0x3D;
        let s3 = s2 + 0x3D;
        data[s0..s0 + 5].copy_from_slice(&ADA_SELECTION_HEADERS[0]);
        data[s1..s1 + 5].copy_from_slice(&ADA_SELECTION_HEADERS[1]);
        for s in [s0, s1, s2, s3] {
            for j in 0..8 {
                data[s + 5 + 7 * j..s + 12 + 7 * j].copy_from_slice(&SELECTION_UNUSED);
            }
        }
        // Sense entries for codes 0, 1, 2, 3
        let sense_defs: [(u8, u32, u8); 4] = [
            (0xFF, 0, 0),
            (0xFF, 300_000, 1),
            (if opts.with_direct_profile { 2 } else { 0xFF }, 450_000, 2),
            (if opts.with_direct_profile { 3 } else { 0xFF }, 600_000, 3),
        ];
        for (j, &(direct, vote, code)) in sense_defs.iter().enumerate() {
            let e = s0 + 5 + 7 * j;
            data[e] = 1;
            data[e + 1] = direct;
            put_u32(&mut data, e + 2, vote);
            data[e + 6] = code;
        }
        // Threshold entries: profile 5 at 300W, profile 6 at 450W, profile 7 at 600W
        for (j, &(prof_idx, thr)) in [(5u8, 300_000u32), (6u8, 450_000u32), (7u8, 600_000u32)]
            .iter()
            .enumerate()
        {
            let e = s1 + 5 + 7 * j;
            data[e] = 1;
            data[e + 1] = prof_idx;
            put_u32(&mut data, e + 2, thr);
            data[e + 6] = 0xFF;
        }
        let write_prof = |buf: &mut [u8], idx: usize, items: &[(u32, u32)]| {
            let row = prof_at + 0xFE + idx * 0x49;
            buf[row] = 1;
            for (j, &(sel, val)) in items.iter().enumerate() {
                let e = row + 1 + j * 9;
                buf[e] = 1;
                put_u32(buf, e + 1, sel);
                put_u32(buf, e + 5, val);
            }
        };
        // Profile 5 (300W): TGP max = 300W, TGP default = 280W
        write_prof(
            &mut data,
            5,
            &[(tgp_row_idx as u32, 300_000), ((1 << 8) | tgp_row_idx as u32, 280_000)],
        );
        // Profile 6 (450W): TGP max = 450W
        write_prof(&mut data, 6, &[(tgp_row_idx as u32, 450_000)]);
        // Profile 7 (600W, top): matches base TGP max = 500W
        write_prof(&mut data, 7, &[(tgp_row_idx as u32, 500_000)]);
        // Profile 9 (unreached): TGP max = 400W
        write_prof(&mut data, 9, &[(tgp_row_idx as u32, 400_000)]);
        if opts.with_direct_profile {
            // Direct profiles 2 and 3 set TGP default (field 1) = 450W (disjoint from profile 6/7's field 0!)
            write_prof(&mut data, 2, &[((1 << 8) | tgp_row_idx as u32, 450_000)]);
            write_prof(&mut data, 3, &[((1 << 8) | tgp_row_idx as u32, 450_000)]);
        }
    }

    // --- VFE table at data + 0x1200 (P+0x20) ---
    let vfe_at = 0x1200usize;
    set_p(&mut legacy, 0x20, vfe_at);
    data[vfe_at..vfe_at + 5].copy_from_slice(&ADA_VFE_PREFIX);
    let eq_count = 16usize;
    data[vfe_at + 5] = eq_count as u8;
    data[vfe_at + 10] = 0;
    let var_base = vfe_at + 0x0B;
    // var 0 = temperature sensor (type 3, thermal channel 0)
    data[var_base] = 3;
    data[var_base + 9] = 0;
    // var 1 = fused variable (type 4, range 100.0..200.0)
    let var1 = var_base + 25;
    data[var1] = 4;
    put_f32(&mut data, var1 + 1, 100.0);
    put_f32(&mut data, var1 + 5, 200.0);

    let eq_base = var_base + 50 * 25;
    for i in 0..eq_count {
        data[eq_base + i * 25..eq_base + (i + 1) * 25].copy_from_slice(&vfe_free_slot(25));
    }
    // eq 2 (REL): temperature-derated quadratic on var 0
    write_vfe_quad(
        &mut data,
        eq_base + 2 * 25,
        25,
        0,
        0xFFFF,
        [800_000.0, 1_070_000.0, 1_100_000.0, -1000.0, 0.0],
        2,
    );
    // eq 3 (ALT): constant voltage equation
    write_vfe_quad(
        &mut data,
        eq_base + 3 * 25,
        25,
        0,
        0xFFFF,
        [1_050_000.0, 1_050_000.0, 1_050_000.0, 0.0, 0.0],
        2,
    );
    // eq 4 (VMIN slot): fixed-point (type 4)
    data[eq_base + 4 * 25] = 4;
    // eq 5 (OV): constant voltage equation (1_100_000 uV)
    write_vfe_quad(
        &mut data,
        eq_base + 5 * 25,
        25,
        0,
        0xFFFF,
        [1_100_000.0, 1_100_000.0, 1_100_000.0, 0.0, 0.0],
        2,
    );
    // eq 6 (evaluated VMIN)
    if opts.with_per_chip_vmin {
        // quadratic on fused var 1 (range 100..200): 600_000 + 1000*x => [700_000, 800_000]
        write_vfe_quad(
            &mut data,
            eq_base + 6 * 25,
            25,
            1,
            0xFFFF,
            [700_000.0, 800_000.0, 600_000.0, 1000.0, 0.0],
            2,
        );
    } else {
        write_vfe_quad(
            &mut data,
            eq_base + 6 * 25,
            25,
            0,
            0xFFFF,
            [750_000.0, 750_000.0, 750_000.0, 0.0, 0.0],
            2,
        );
    }
    if opts.with_vmin_clone {
        // eq 7: constant +15mV whose next link is eq 6 (coupled)
        write_vfe_quad(
            &mut data,
            eq_base + 7 * 25,
            25,
            0,
            6,
            [15_000.0, 15_000.0, 15_000.0, 0.0, 0.0],
            2,
        );
    }
    // eq 10: GPC VF compare root (type 3, unit 1 = MHz, next = 0xFFFF)
    let eq10 = eq_base + 10 * 25;
    data[eq10] = 3;
    data[eq10 + 1] = 0;
    data[eq10 + 2] = 0xFF;
    data[eq10 + 24] = 0xFF;
    data[eq10 + 15] = 0xFF;
    data[eq10 + 16] = 0xFF;
    data[eq10 + 19] = 0xFF;
    data[eq10 + 20] = 0xFF;
    data[eq10 + 23] = 1;

    // --- Clocks table at data + 0x2000 (C+8) and next C-token table at C+0x20 ---
    let clk_at = 0x2000usize;
    set_c(&mut legacy, 8, clk_at);
    data[clk_at..clk_at + 9].copy_from_slice(&ADA_CLOCK_HEADER);
    let clk_hs = 0x0Dusize;
    let clk_es = 0x0Fusize;
    let clk_stride = clk_es + 3;
    for (i, &(name, usage, ordering, rail)) in ADA_CLOCK_ROWS.iter().enumerate() {
        let row = clk_at + clk_hs + i * clk_stride;
        data[row] = usage;
        let (first, last) = match name {
            "GPC" => (0u8, 0u8),
            "DRAM" => (1u8, 4u8),
            _ => (0xFFu8, 0xFFu8),
        };
        data[row + 1] = first;
        data[row + 2] = last;
        put_i16(&mut data, row + 3, -500);
        put_i16(&mut data, row + 5, 1000);
        data[row + 7] = ordering;
        data[row + 8] = 0;
        data[row + 9] = 0xFF;
        data[row + 10] = 0xFF;
        data[row + clk_es] = rail;
        if usage == 1 && rail == 1 {
            data[row + clk_es + 1] = first;
            data[row + clk_es + 2] = last;
        }
    }
    let next_c = clk_at + clk_hs + 10 * clk_stride;
    set_c(&mut legacy, 0x20, next_c);

    // --- Clock programming table at data + 0x2200 (C+0x0C) ---
    let cprog_at = 0x2200usize;
    set_c(&mut legacy, 0x0C, cprog_at);
    data[cprog_at] = 0x40;
    data[cprog_at + 1] = 8;
    data[cprog_at + 2] = 15;
    data[cprog_at + 3] = 5; // 5 entries: 0 = GPC, 1..4 = DRAM
    data[cprog_at + 4] = 0;
    data[cprog_at + 5] = 0;
    data[cprog_at + 6] = 0;
    data[cprog_at + 7] = 0;
    // Entry 0 (GPC): flag 1, root eq 10
    let cp0 = cprog_at + 8;
    data[cp0] = 0x01;
    data[cp0 + 3] = 10;
    data[cp0 + 13] = 0;
    // Entries 1..4 (DRAM): 405, 810, 5001, 10501 MHz
    let dram_defs: [(u8, u16, u16); 4] = [
        (0x03, 405, 0xFFFF),
        (0x03, 810, if opts.with_vmin_clone { 7 } else { 0xFFFF }),
        (0x13, 5001, if opts.with_vmin_clone { 7 } else { 0xFFFF }),
        (0x13, 10501, if opts.with_vmin_clone { 7 } else { 0xFFFF }),
    ];
    for (k, &(flag, mhz, vfe_idx)) in dram_defs.iter().enumerate() {
        let e = cprog_at + 8 + (k + 1) * 15;
        data[e] = flag;
        put_u16(&mut data, e + 1, mhz);
        data[e + 3] = (vfe_idx & 0xFF) as u8;
        data[e + 13] = (vfe_idx >> 8) as u8;
    }

    // --- Fan tables at data + 0x2400.. ---
    let mut fpos = 0x2400usize;
    let mut fstarts = [0usize; 5];
    for (idx, spec) in ADA_FAN_TABLES.iter().enumerate() {
        fstarts[idx] = fpos;
        set_p(&mut legacy, spec.pointer, fpos);
        data[fpos..fpos + 4].copy_from_slice(&spec.header);
        fpos += spec.header_size + spec.entry_size * spec.entries + 16;
    }
    // Cooler: channel 0 active (channel 1 disabled; if with_policy_copy, ch 1 has identical policy)
    data[fstarts[0] + 4] = 0;
    data[fstarts[0] + 5] = 0xFF;
    let c0 = fstarts[0] + 6;
    data[c0] = 1;
    data[c0 + 2] = 30;
    data[c0 + 3] = 100;
    data[c0 + 11..c0 + 14].copy_from_slice(&[0xA0, 0x86, 0x01]); // 100_000 Hz
    put_u16(&mut data, c0 + 14, 1000);
    put_u16(&mut data, c0 + 16, 3000);
    // Policy entry 0
    let p0 = fstarts[1] + 4;
    data[p0] = 1;
    data[p0 + 1] = 0;
    data[p0 + 14..p0 + 17].copy_from_slice(&[30, 60, 100]);
    for k in 0..3 {
        put_u16(&mut data, p0 + 18 + 4 * k, (40 + 15 * k as u16) * 32);
        put_u16(&mut data, p0 + 20 + 4 * k, 1000 + 800 * k as u16);
    }
    if opts.with_policy_copy {
        let pol_bytes = data[p0..p0 + 0x33].to_vec();
        data[p0 + 0x33..p0 + 2 * 0x33].copy_from_slice(&pol_bytes);
    }
    // Extra curve at policy entry 2
    let p2 = fstarts[1] + 4 + 2 * 0x33;
    data[p2] = 1;
    data[p2 + 14..p2 + 17].copy_from_slice(&[0, 50, 100]);
    // Mapping entry 0
    let m0 = fstarts[2] + 4;
    data[m0] = 1;
    data[m0 + 1] = 0;
    // Control entry 0: cooler 0, policy mask 0x05 (entries 0 and 2)
    let ct0 = fstarts[3] + 4;
    data[ct0] = 1;
    data[ct0 + 2] = 0;
    put_u32(&mut data, ct0 + 5, 0x05);
    // Speed entry 0
    let sp0 = fstarts[4] + 4;
    data[sp0] = 1;
    data[sp0 + 1] = 0;
    put_u16(&mut data, sp0 + 2, 1200);

    // --- Thermal policy table at data + 0x2A00 (P+0x50) ---
    let th_at = 0x2A00usize;
    set_p(&mut legacy, 0x50, th_at);
    data[th_at] = 0x10;
    data[th_at + 1] = 0x0B;
    data[th_at + 2] = 0x28;
    data[th_at + 3] = 2;
    data[th_at + 4] = 0xFF;
    data[th_at + 5] = 0xFF;
    data[th_at + 6] = 0;
    data[th_at + 9] = 1; // max temp policy = entry 1
    let te1 = th_at + 0x0B + 0x28;
    data[te1] = 1;
    data[te1 + 1] = 0;
    put_i16(&mut data, te1 + 2, 83 * 32);
    put_i16(&mut data, te1 + 4, 88 * 32);
    put_i16(&mut data, te1 + 6, 90 * 32);

    // --- Factory clocks at data + 0x2B00 (P+0x98) ---
    let fc_at = 0x2B00usize;
    set_p(&mut legacy, 0x98, fc_at);
    data[fc_at..fc_at + 7].copy_from_slice(&[0x10, 0x07, 0x05, 0x02, 0x05, 0x02, 0x00]);
    data[fc_at + 7] = 1;
    put_i32(&mut data, fc_at + 8, -15_000);
    data[fc_at + 12] = 0;
    put_i32(&mut data, fc_at + 13, 0);
    data[fc_at + 17] = 0;
    put_u32(&mut data, fc_at + 18, 2_235_000);
    data[fc_at + 22] = 1;
    put_u32(&mut data, fc_at + 23, 2_520_000);

    // --- PERF_CF controllers (P+0xA8) & policies (P+0xAC) ---
    let pcf_c = 0x2C00usize;
    set_p(&mut legacy, 0xA8, pcf_c);
    data[pcf_c] = 0x10;
    data[pcf_c + 1] = 6;
    data[pcf_c + 2] = 49;
    data[pcf_c + 3] = 3;
    for i in 0..3 {
        let e = pcf_c + 6 + 49 * i;
        data[e] = 1;
        put_u32(&mut data, e + 3, 0x0800);
        put_u32(&mut data, e + 7, 0x0C00);
        data[e + 19] = [0u8, 2, 5][i];
        data[e + 20] = 2;
        data[e + 21] = 4;
    }
    let pcf_p = 0x2D00usize;
    set_p(&mut legacy, 0xAC, pcf_p);
    data[pcf_p] = 0x10;
    data[pcf_p + 1] = 5;
    data[pcf_p + 2] = 10;
    data[pcf_p + 3] = 2;
    data[pcf_p + 4] = 0;
    data[pcf_p + 5] = 0x81; // active, kind 1
    put_u32(&mut data, pcf_p + 7, 0);
    put_u32(&mut data, pcf_p + 11, 0b111);

    // --- LPWR tables ---
    let gr_pg = 0x2E00usize;
    set_p(&mut legacy, 0x80, gr_pg);
    data[gr_pg..gr_pg + 4].copy_from_slice(&[0x10, 10, 5, 2]);
    put_u32(&mut data, gr_pg + 10, 1);
    put_u32(&mut data, gr_pg + 15, 0);

    let ms = 0x2E40usize;
    set_p(&mut legacy, 0x84, ms);
    data[ms..ms + 4].copy_from_slice(&[0x10, 7, 15, 1]);
    put_u32(&mut data, ms + 7, 1);

    let gr_rg = 0x2E80usize;
    set_p(&mut legacy, 0xD4, gr_rg);
    data[gr_rg..gr_rg + 4].copy_from_slice(&[0x10, 9, 1, 2]);
    data[gr_rg + 9] = 1;
    data[gr_rg + 10] = 0;

    let difr = 0x2EC0usize;
    set_p(&mut legacy, 0xE8, difr);
    data[difr..difr + 4].copy_from_slice(&[0x10, 11, 17, 1]);
    put_u32(&mut data, difr + 11, 1);

    fix_checksum(&mut legacy);
    fix_checksum(&mut data);

    let mut chain = Vec::new();
    chain.extend_from_slice(&legacy);
    if let Some(e) = efi.take() {
        chain.extend_from_slice(&e);
    }
    chain.extend_from_slice(&data);

    if opts.nvgi {
        let bank_size = 0x10000usize;
        let mut out = Vec::new();
        for _ in 0..opts.copies {
            let mut bank = vec![0xFFu8; bank_size];
            bank[0..4].copy_from_slice(b"NVGI");
            let offset = 0x1000usize;
            bank[offset..offset + chain.len()].copy_from_slice(&chain);
            out.extend_from_slice(&bank);
        }
        out
    } else {
        let mut out = Vec::new();
        for _ in 0..opts.copies {
            out.extend_from_slice(&chain);
        }
        out
    }
}

/// Builds a synthetic Ampere ROM (1 or 2 rails, desktop or EFI-less notebook, connector sum).
fn build_synthetic_ampere(rails_count: usize, notebook: bool, runtime_on: bool) -> Vec<u8> {
    let legacy_size = 0x4000usize;
    let data_size = 0x6000usize;
    let device = 0x2206u16; // RTX 3080

    let mut legacy = build_pcir_image(legacy_size, device, 0, true); // EFI-less
    let mut data = build_npds_image(data_size, device, 0xE0, true);

    let p_token_data = 0x0200u16;
    let c_token_data = 0x0380u16;
    install_bit(
        &mut legacy,
        &[(b'P', 2, 0xFC, p_token_data), (b'C', 2, 0x30, c_token_data)],
    );
    // P+0xF4 stays 0 -> Ampere null profile pointer -> profile_table() returns Ok(None)

    let set_p = |leg: &mut [u8], off: usize, d: usize| {
        put_u32(leg, p_token_data as usize + off, (legacy_size + d) as u32);
    };
    let set_c = |leg: &mut [u8], off: usize, d: usize| {
        put_u32(leg, c_token_data as usize + off, (legacy_size + d) as u32);
    };

    // Rail table at legacy + 0x0500 (P+0x68)
    let rail_log = 0x0500usize;
    put_u32(&mut legacy, p_token_data as usize + 0x68, rail_log as u32);
    let hdr = AMPERE_RAIL_HEADERS
        .iter()
        .find_map(|&(h, c)| (c == rails_count).then_some(h))
        .unwrap();
    legacy[rail_log..rail_log + 5].copy_from_slice(&hdr);
    for r in 0..rails_count {
        let row = rail_log + 5 + r * 0x11;
        legacy[row..row + 0x11].fill(0xFF);
        put_u32(&mut legacy, row, 750_000 + 50_000 * r as u32);
        let base_idx = (2 + r * 6) as u8;
        legacy[row + 4] = base_idx; // REL
        legacy[row + 5] = base_idx + 1; // ALT
        legacy[row + 6] = base_idx + 3; // OV
        legacy[row + 7] = base_idx + 4; // evaluated VMIN
        legacy[row + 11] = base_idx + 2; // VMIN slot = OV - 1
    }

    // Power channels at data + 0x0100 (P+0x3C), 22-byte entries
    let ch_at = 0x0100usize;
    set_p(&mut legacy, 0x3C, ch_at);
    data[ch_at..ch_at + 6].copy_from_slice(&[0x20, 6, 0x16, 0x20, 6, 4]);
    let ch0 = ch_at + 6;
    data[ch0] = 0x02;
    data[ch0 + 1] = 0xF5;
    // ch 1 = slot
    data[ch0 + 22..ch0 + 44].copy_from_slice(&SLOT_CHANNEL[..22]);
    // ch 2 = connector 0xFA
    let ch2 = ch0 + 2 * 22;
    data[ch2] = 5;
    data[ch2 + 1] = 0xFA;
    data[ch2 + 2..ch2 + 8].copy_from_slice(&CHANNEL_12V);
    // ch 3 = connector 0xFB
    let ch3 = ch0 + 3 * 22;
    data[ch3] = 5;
    data[ch3 + 1] = 0xFB;
    data[ch3 + 2..ch3 + 8].copy_from_slice(&CHANNEL_12V);
    // ch 4 = connector sum (class 2, 12V, adds ch 2 & ch 3)
    let ch4 = ch0 + 4 * 22;
    data[ch4] = 2;
    data[ch4 + 1] = 0xE0;
    data[ch4 + 2..ch4 + 8].copy_from_slice(&CHANNEL_12V);
    data[ch4 + 14] = 0;
    data[ch4 + 15] = 1;
    // ch 5 = NVVDD power
    data[ch0 + 5 * 22..ch0 + 6 * 22].copy_from_slice(&NVVDD_POWER_CHANNEL[..22]);
    // ch 6 = NVVDD current
    data[ch0 + 6 * 22..ch0 + 7 * 22].copy_from_slice(&NVVDD_CURRENT_CHANNEL[..22]);
    let rel_base = ch_at + 6 + 32 * 22;
    data[rel_base] = 1;
    data[rel_base + 1] = 2;
    data[rel_base + 2..rel_base + 6].copy_from_slice(&UNIT_WEIGHT);
    data[rel_base + 6] = 1;
    data[rel_base + 7] = 3;
    data[rel_base + 8..rel_base + 12].copy_from_slice(&UNIT_WEIGHT);

    // Power policy table at data + 0x0600 (P+0x2C), 30/2c/47
    let pwr_at = 0x0600usize;
    set_p(&mut legacy, 0x2C, pwr_at);
    data[pwr_at..pwr_at + 4].copy_from_slice(&[0x30, 0x2C, 0x47, 8]);
    let tgp_idx = if notebook { 2 } else { 0 };
    if notebook {
        data[pwr_at + 10] = if runtime_on { 2 } else { 0xFF };
        data[pwr_at + 11..pwr_at + 14].copy_from_slice(&[0xFF, 0xFF, 2]);
        // Row 0 is class 17 (byte 0 low nibble 1, byte 66 low nibble 1) -> runtime_limit_slot ignores it!
        let r0 = pwr_at + 0x2C;
        data[r0] = 0x01;
        data[r0 + 66] = 0x01;
    } else {
        data[pwr_at + 10] = 0;
    }
    let tgp_off = pwr_at + 0x2C + tgp_idx * 0x47;
    data[tgp_off] = 0x01;
    data[tgp_off + 1] = 0;
    put_u32(&mut data, tgp_off + 2, 100_000);
    put_u32(&mut data, tgp_off + 6, 320_000);
    put_u32(&mut data, tgp_off + 10, 350_000);
    // Row 3: slot_power (class 4 mW, ch 1)
    let r3 = pwr_at + 0x2C + 3 * 0x47;
    data[r3] = 0x04;
    data[r3 + 1] = 1;
    put_u32(&mut data, r3 + 2, 1_000);
    put_u32(&mut data, r3 + 6, 75_000);
    put_u32(&mut data, r3 + 10, 75_000);
    // Row 4: connector_power on ch 2
    let r4 = pwr_at + 0x2C + 4 * 0x47;
    data[r4] = 0x04;
    data[r4 + 1] = 2;
    put_u32(&mut data, r4 + 2, 1_000);
    put_u32(&mut data, r4 + 6, 150_000);
    put_u32(&mut data, r4 + 10, 150_000);
    // Row 5: connector_sum on ch 4
    let r5 = pwr_at + 0x2C + 5 * 0x47;
    data[r5] = 0x04;
    data[r5 + 1] = 4;
    put_u32(&mut data, r5 + 2, 1_000);
    put_u32(&mut data, r5 + 6, 300_000);
    put_u32(&mut data, r5 + 10, 300_000);
    // Row 6: nvvdd_power (class 5 mW, ch 5)
    let r6 = pwr_at + 0x2C + 6 * 0x47;
    data[r6] = 0x05;
    data[r6 + 1] = 5;
    put_u32(&mut data, r6 + 2, 1_000);
    put_u32(&mut data, r6 + 6, 300_000);
    put_u32(&mut data, r6 + 10, 320_000);
    // Row 7: nvvdd_current (class 0 mA, ch 6)
    let r7 = pwr_at + 0x2C + 7 * 0x47;
    data[r7] = 0x10;
    data[r7 + 1] = 6;
    put_u32(&mut data, r7 + 2, 1_000);
    put_u32(&mut data, r7 + 6, 350_000);
    put_u32(&mut data, r7 + 10, 400_000);

    // VFE table at data + 0x1000 (P+0x20), 24-byte equations
    let vfe_at = 0x1000usize;
    set_p(&mut legacy, 0x20, vfe_at);
    data[vfe_at..vfe_at + 5].copy_from_slice(&AMPERE_VFE_PREFIX);
    let eq_count = 20usize;
    data[vfe_at + 5] = eq_count as u8;
    let var_base = vfe_at + 9;
    data[var_base] = 3; // temp var 0
    let eq_base = var_base + 50 * 25;
    for i in 0..eq_count {
        data[eq_base + i * 24..eq_base + (i + 1) * 24].copy_from_slice(&vfe_free_slot(24));
    }
    for r in 0..rails_count {
        let base_idx = 2 + r * 6;
        // REL = constant
        write_vfe_quad(
            &mut data,
            eq_base + base_idx * 24,
            24,
            0,
            0xFF,
            [1_050_000.0, 1_050_000.0, 1_050_000.0, 0.0, 0.0],
            2,
        );
        // ALT = constant
        write_vfe_quad(
            &mut data,
            eq_base + (base_idx + 1) * 24,
            24,
            0,
            0xFF,
            [1_025_000.0, 1_025_000.0, 1_025_000.0, 0.0, 0.0],
            2,
        );
        // VMIN slot
        data[eq_base + (base_idx + 2) * 24] = 4;
        // OV = constant
        write_vfe_quad(
            &mut data,
            eq_base + (base_idx + 3) * 24,
            24,
            0,
            0xFF,
            [1_100_000.0, 1_100_000.0, 1_100_000.0, 0.0, 0.0],
            2,
        );
        // Evaluated VMIN: compare tree (type 3, unclamped, children base_idx+5 and base_idx+5)
        let vm = eq_base + (base_idx + 4) * 24;
        data[vm] = 3;
        data[vm + 1] = 0;
        data[vm + 2] = 0xFF;
        data[vm + 3..vm + 11].copy_from_slice(&VFE_UNCLAMPED);
        data[vm + 15] = (base_idx + 5) as u8;
        data[vm + 16] = (base_idx + 5) as u8;
        data[vm + 23] = 2;
        write_vfe_quad(
            &mut data,
            eq_base + (base_idx + 5) * 24,
            24,
            0,
            0xFF,
            [700_000.0, 700_000.0, 700_000.0, 0.0, 0.0],
            2,
        );
    }

    // Clocks table at data + 0x2000 (C+8)
    let clk_at = 0x2000usize;
    set_c(&mut legacy, 8, clk_at);
    data[clk_at..clk_at + 9].copy_from_slice(&[0x40, 0x0C, 0x0D, 0x0A, 3, rails_count as u8, 0x03, 0xE8, 0x03]);
    let stride = 0x0D + 3 * rails_count;
    for (i, &(name, usage, ordering, mut rail)) in ADA_CLOCK_ROWS.iter().enumerate() {
        if name == "VID" {
            rail = 2;
        }
        let row = clk_at + 0x0C + i * stride;
        // Exercise HUB usage 0 allowed on Ampere!
        data[row] = if name == "HUB" { 0 } else { usage };
        data[row + 1] = if name == "DRAM" { 1 } else { 0 };
        data[row + 2] = if name == "DRAM" { 3 } else { 0 };
        put_i16(&mut data, row + 3, -500);
        put_i16(&mut data, row + 5, 1000);
        data[row + 7] = ordering;
        data[row + 8] = 0;
        data[row + 9] = 0xFF;
        data[row + 10] = 0xFF;
        if rail != 0 {
            data[row + 0x0D] = rail;
            if data[row] == 1 && rail == 1 {
                data[row + 0x0D + 1] = data[row + 1];
                data[row + 0x0D + 2] = data[row + 2];
            }
        }
    }
    set_c(&mut legacy, 0x20, clk_at + 0x0C + 10 * stride);

    // Fans with speed table disabled (speed_used = false on Ampere)
    let mut fpos = 0x2400usize;
    let mut fstarts = [0usize; 5];
    for (idx, spec) in ADA_FAN_TABLES.iter().enumerate() {
        fstarts[idx] = fpos;
        set_p(&mut legacy, spec.pointer, fpos);
        data[fpos..fpos + 4].copy_from_slice(&spec.header);
        fpos += spec.header_size + spec.entry_size * spec.entries + 16;
    }
    data[fstarts[0] + 4] = 0;
    data[fstarts[0] + 5] = 0xFF;
    data[fstarts[0] + 6] = 1; // cooler 0 enabled
    data[fstarts[1] + 4] = 1; // policy 0 enabled
    data[fstarts[2] + 4] = 1; // mapping 0 enabled, row 0
    data[fstarts[3] + 4] = 1; // control 0 enabled, cooler 0, mask 0x01
    put_u32(&mut data, fstarts[3] + 4 + 5, 0x01);
    // speed table left all zeros (disabled)

    fix_checksum(&mut legacy);
    fix_checksum(&mut data);

    let mut out = Vec::new();
    out.extend_from_slice(&legacy);
    out.extend_from_slice(&data);
    out
}

/// Builds a synthetic Turing ROM with trailing type-0x70 image, v0x35 clocks, 1x rail, and v0x10 fan policy.
fn build_synthetic_turing(notebook: bool, follow_ov: bool, with_type70: bool) -> Vec<u8> {
    let legacy_size = 0x4000usize;
    let efi_size = 0x1000usize;
    let data_size = 0x6000usize;
    let tail70_size = 0x0800usize;
    let device = 0x1E07u16; // RTX 2080 Ti

    let mut legacy = build_pcir_image(legacy_size, device, 0, false);
    let mut efi = build_pcir_image(efi_size, device, 3, true);
    let mut data = build_npds_image(data_size, device, 0xE0, !with_type70);
    let mut tail70 = build_npds_image(tail70_size, device, 0x70, true);

    let p_token_data = 0x0200u16;
    let c_token_data = 0x0380u16;
    install_bit(
        &mut legacy,
        &[(b'P', 2, 0xB0, p_token_data), (b'C', 2, 0x20, c_token_data)],
    );

    let set_p = |leg: &mut [u8], off: usize, d: usize| {
        put_u32(leg, p_token_data as usize + off, (legacy_size + d) as u32);
    };

    // Turing clocks table in legacy at 0x0500 (C+8)
    let clk_log = 0x0500usize;
    put_u32(&mut legacy, c_token_data as usize + 8, clk_log as u32);
    legacy[clk_log..clk_log + 9].copy_from_slice(&TURING_CLOCK_HEADER);
    for (i, &(_name, usage, ordering)) in TURING_CLOCK_ROWS.iter().enumerate() {
        let row = clk_log + 9 + i * 0x0B;
        legacy[row] = usage;
        put_i16(&mut legacy, row + 3, -500);
        put_i16(&mut legacy, row + 5, 1000);
        legacy[row + 7] = ordering;
        legacy[row + 8] = 0;
        legacy[row + 9] = 0xFF;
        legacy[row + 10] = 0xFF;
    }

    // Turing 1x rail table at data + 0x0100 (P+0x68)
    let rail_at = 0x0100usize;
    set_p(&mut legacy, 0x68, rail_at);
    data[rail_at..rail_at + 5].copy_from_slice(&TURING_RAIL_HEADER);
    let rrow = rail_at + 5;
    data[rrow..rrow + 0x0E].fill(0xFF);
    put_u32(&mut data, rrow, 700_000);
    if follow_ov {
        data[rrow + 4] = 5; // REL = OV
        data[rrow + 5] = 5; // ALT = OV
    } else {
        data[rrow + 4] = 2; // REL
        data[rrow + 5] = 3; // ALT
    }
    data[rrow + 6] = 5; // OV
    data[rrow + 8] = 4; // BOOT = OV - 1
    data[rrow + 9] = 6; // VMIN = OV + 1
    data[rrow + 10] = 0xFF; // margin absent

    // VFE table at data + 0x0200 (P+0x20), 20 variables, 24-byte equations
    let vfe_at = 0x0200usize;
    set_p(&mut legacy, 0x20, vfe_at);
    data[vfe_at..vfe_at + 5].copy_from_slice(&TURING_VFE_PREFIX);
    let eq_count = 12usize;
    data[vfe_at + 5] = eq_count as u8;
    let var_base = vfe_at + 9;
    data[var_base] = 3; // temp
    let eq_base = var_base + 20 * 25;
    for i in 0..eq_count {
        data[eq_base + i * 24..eq_base + (i + 1) * 24].copy_from_slice(&vfe_free_slot(24));
    }
    write_vfe_quad(
        &mut data,
        eq_base + 2 * 24,
        24,
        0,
        0xFF,
        [1_050_000.0, 1_050_000.0, 1_050_000.0, 0.0, 0.0],
        2,
    );
    write_vfe_quad(
        &mut data,
        eq_base + 3 * 24,
        24,
        0,
        0xFF,
        [1_025_000.0, 1_025_000.0, 1_025_000.0, 0.0, 0.0],
        2,
    );
    write_vfe_quad(
        &mut data,
        eq_base + 4 * 24,
        24,
        0,
        0xFF,
        [700_000.0, 700_000.0, 700_000.0, 0.0, 0.0],
        2,
    );
    write_vfe_quad(
        &mut data,
        eq_base + 5 * 24,
        24,
        0,
        0xFF,
        [1_093_750.0, 1_093_750.0, 1_093_750.0, 0.0, 0.0],
        2,
    );
    write_vfe_quad(
        &mut data,
        eq_base + 6 * 24,
        24,
        0,
        0xFF,
        [650_000.0, 650_000.0, 650_000.0, 0.0, 0.0],
        2,
    );

    // Power channels at data + 0x0A00 (P+0x3C): 20 entries of 22 bytes; total channel at index 9!
    let ch_at = 0x0A00usize;
    set_p(&mut legacy, 0x3C, ch_at);
    data[ch_at..ch_at + 6].copy_from_slice(&[0x20, 6, 0x16, 0x14, 0, 0]);
    let ch0 = ch_at + 6;
    // ch 9 = board total (class 2, rail 0xF5)
    data[ch0 + 9 * 22] = 0x02;
    data[ch0 + 9 * 22 + 1] = 0xF5;
    // ch 1 = slot
    data[ch0 + 22..ch0 + 44].copy_from_slice(&SLOT_CHANNEL[..22]);
    // ch 2 = connector 0xFA with Turing curr_corr_offset = 200 in bytes 10..13
    let ch2 = ch0 + 2 * 22;
    data[ch2] = 5;
    data[ch2 + 1] = 0xFA;
    data[ch2 + 2..ch2 + 8].copy_from_slice(&CHANNEL_12V);
    put_u32(&mut data, ch2 + 10, 200);
    // ch 3 = NVVDD current sensor (22-byte prefix of NVVDD_CURRENT_CHANNEL)
    data[ch0 + 3 * 22..ch0 + 4 * 22].copy_from_slice(&NVVDD_CURRENT_CHANNEL[..22]);
    // ch 4 = NVVDD power sensor (sensor byte 14 = 5)
    data[ch0 + 4 * 22..ch0 + 5 * 22].copy_from_slice(&NVVDD_POWER_CHANNEL[..22]);

    // Power policy table at data + 0x0D00 (P+0x2C): 30/2c/42
    let pwr_at = 0x0D00usize;
    set_p(&mut legacy, 0x2C, pwr_at);
    data[pwr_at..pwr_at + 4].copy_from_slice(&[0x30, 0x2C, 0x42, 7]);
    let tgp_idx = if notebook { 2 } else { 0 };
    if notebook {
        data[pwr_at + 10] = 0xFF;
        data[pwr_at + 11..pwr_at + 14].copy_from_slice(&[0xFF, 0xFF, 2]);
    } else {
        data[pwr_at + 10] = 0;
    }
    let tgp_off = pwr_at + 0x2C + tgp_idx * 0x42;
    data[tgp_off] = 0x01;
    data[tgp_off + 1] = 9; // ch 9
    put_u32(&mut data, tgp_off + 2, 80_000);
    put_u32(&mut data, tgp_off + 6, 250_000);
    put_u32(&mut data, tgp_off + 10, 280_000);
    // Row 3: slot_power class 1 mW (GTX 1650 style!) on ch 1
    let r3 = pwr_at + 0x2C + 3 * 0x42;
    data[r3] = 0x01;
    data[r3 + 1] = 1;
    put_u32(&mut data, r3 + 2, 1_000);
    put_u32(&mut data, r3 + 6, 75_000);
    put_u32(&mut data, r3 + 10, 75_000);
    // Row 4: connector_power on ch 2
    let r4 = pwr_at + 0x2C + 4 * 0x42;
    data[r4] = 0x04;
    data[r4 + 1] = 2;
    put_u32(&mut data, r4 + 2, 1_000);
    put_u32(&mut data, r4 + 6, 150_000);
    put_u32(&mut data, r4 + 10, 150_000);
    // Row 5: nvvdd_current_limit (class 10 mA) on ch 3
    let r5 = pwr_at + 0x2C + 5 * 0x42;
    data[r5] = 0x1A;
    data[r5 + 1] = 3;
    put_u32(&mut data, r5 + 2, 1_000);
    put_u32(&mut data, r5 + 6, 250_000);
    put_u32(&mut data, r5 + 10, 300_000);
    // Row 6: nvvdd_threshold (class 5 mA) on ch 4
    let r6 = pwr_at + 0x2C + 6 * 0x42;
    data[r6] = 0x15;
    data[r6 + 1] = 4;
    put_u32(&mut data, r6 + 2, 1_000);
    put_u32(&mut data, r6 + 6, 260_000);
    put_u32(&mut data, r6 + 10, 280_000);

    // Turing fan tables at data + 0x1200..
    let mut fpos = 0x1200usize;
    let mut fstarts = [0usize; 3];
    for (idx, spec) in TURING_FAN_TABLES.iter().enumerate() {
        fstarts[idx] = fpos;
        set_p(&mut legacy, spec.pointer, fpos);
        data[fpos..fpos + 4].copy_from_slice(&spec.header);
        fpos += spec.header_size + spec.entry_size * spec.entries + 16;
    }
    if notebook {
        // Laptop: no GPU-driven fan
        data[fstarts[0] + 4..fstarts[0] + 6].copy_from_slice(&[0xFF, 0xFF]);
        data[fstarts[1] + 4..fstarts[1] + 6].copy_from_slice(&[0xFF, 0xFF]);
    } else {
        data[fstarts[0] + 4..fstarts[0] + 6].copy_from_slice(&[0, 0xFF]);
        data[fstarts[1] + 4..fstarts[1] + 6].copy_from_slice(&[0, 0xFF]);
        data[fstarts[0] + 6] = 1; // cooler 0
        let pol0 = fstarts[1] + 6;
        data[pol0] = 1;
        data[pol0 + 2] = 0;
        data[pol0 + 9..pol0 + 17].copy_from_slice(&TURING_POLICY_BYTES);
        data[pol0 + 3 + 14..pol0 + 3 + 17].copy_from_slice(&[25, 55, 100]);
        data[fstarts[2] + 4] = 1; // mapping 0
        data[fstarts[2] + 5] = 0;
    }

    fix_checksum(&mut legacy);
    fix_checksum(&mut efi);
    fix_checksum(&mut data);
    fix_checksum(&mut tail70);

    let mut out = Vec::new();
    out.extend_from_slice(&legacy);
    out.extend_from_slice(&efi);
    out.extend_from_slice(&data);
    if with_type70 {
        out.extend_from_slice(&tail70);
    }
    out
}

#[test]
fn checksum_tail_accepts_reviewed_and_rejects_unreviewed() {
    let body: Vec<u8> = (1u8..=32u8).collect();
    for family in [Family::Ampere, Family::Ada, Family::Turing] {
        let mut standard = body.clone();
        standard.extend_from_slice(&CHECKSUM_PADDING);
        standard.push(0x42);
        assert_eq!(checksum_tail(&standard, standard.len(), family), Some(15));

        let mut long_fill = body.clone();
        long_fill.extend_from_slice(&EMPTY_TABLE_TAIL);
        long_fill.extend_from_slice(&[0xFF; 20]);
        long_fill.push(0x42);
        assert_eq!(checksum_tail(&long_fill, long_fill.len(), family), Some(15));
    }

    for family in [Family::Ampere, Family::Ada] {
        for fill in 0..15 {
            let mut blob = body.clone();
            blob.extend_from_slice(&EMPTY_TABLE_TAIL);
            blob.extend(std::iter::repeat_n(0xFFu8, fill));
            blob.push(0x42);
            assert_eq!(checksum_tail(&blob, blob.len(), family), Some(8 + fill));
        }
    }

    for fill in [0usize, 2, 3, 14] {
        let mut blob = body.clone();
        blob.extend_from_slice(&EMPTY_TABLE_TAIL);
        blob.extend(std::iter::repeat_n(0xFFu8, fill));
        blob.push(0x42);
        assert_eq!(checksum_tail(&blob, blob.len(), Family::Turing), None);
    }

    // Unreviewed tails & degenerate bounds
    let bad_tails: &[&[u8]] = &[
        &[0x10, 0x08, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0xFF, 0xFF],
        &[0x20, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF],
        &[0x10, 0x08, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00],
        &[0x10, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFE, 0xFF],
        &[0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02, 0x03, 0x04, 0xFF, 0xFF, 0xFF],
    ];
    for tail in bad_tails {
        let mut blob = body.clone();
        blob.extend_from_slice(tail);
        blob.push(0x42);
        for family in [Family::Ampere, Family::Ada, Family::Turing] {
            assert_eq!(checksum_tail(&blob, blob.len(), family), None);
        }
    }
    assert_eq!(checksum_tail(&[0xFF], 1, Family::Ada), None);
    assert_eq!(checksum_tail(&[0xFF; 16], 17, Family::Ada), None);
}

#[test]
fn ada_full_table_suite_and_policy_copy() {
    let blob = build_synthetic_ada(&SyntheticAdaOptions {
        with_policy_copy: true,
        ..Default::default()
    });
    let rom = TableRom::parse(blob.clone(), "synthetic_ada.rom", Family::Ada).unwrap();
    assert_eq!(rom.family(), Family::Ada);
    assert_eq!(rom.name(), "synthetic_ada.rom");
    assert!(rom.efi().is_some());
    assert_eq!(rom.primary_chain_bounds(), (0, blob.len()));
    assert!(rom.integrity_report().valid);
    assert_eq!(rom.integrity()["valid"], true);
    assert!(rom.checksum_padding_reviewed());
    assert_eq!(rom.override_blob().unwrap(), blob.as_slice());

    let pwr = rom.power_table().unwrap();
    assert_eq!(pwr.tgp_index, 0);
    assert!(!pwr.notebook_power);
    assert_eq!(pwr.entry_size, 0x53);
    assert_eq!(pwr.rows[0].maximum_raw, 500_000);

    let conns = rom.ada_connector_policies().unwrap();
    assert_eq!(conns.len(), 1);
    assert_eq!(conns[0].channel_index, 5);
    assert_eq!(conns[0].channel_rail, 0xDA);
    assert_eq!(conns[0].threshold_rows.len(), 1);
    assert_eq!(conns[0].current_limit_rows.len(), 1);
    assert_eq!(conns[0].unrecognized_rows.len(), 1);
    assert_eq!(conns[0].unrecognized_rows[0].channel_rail, 0xFA);

    let clocks = rom.clock_ranges().unwrap();
    assert_eq!(clocks.len(), 10);
    assert_eq!(clocks[0].domain, "GPC");
    assert_eq!(clocks[0].range_stored, None);

    let dram = rom.dram_points().unwrap();
    assert_eq!(dram.points.len(), 4);
    assert_eq!(dram.points[3].mhz, 10501);

    let gpc = rom.gpc_curve().unwrap();
    assert_eq!(gpc.root, 10);
    assert_eq!(gpc.current, 0);

    let cprog_vfe = rom.clock_programming_vfe().unwrap();
    assert_eq!(cprog_vfe[&0], 10);

    let limits = rom.rail_limits().unwrap();
    assert_eq!(limits.len(), 1);
    assert_eq!(limits[0].equation_kind, "temperature-derated");
    assert!(limits[0].editable_ceiling);

    let eqs = rom.rail_equations().unwrap();
    assert_eq!(eqs.len(), 4);
    assert_eq!(eqs[0].role, "REL");
    assert_eq!(eqs[0].editable_ceiling, Some(true));

    let vmin = rom.rail_vmin().unwrap();
    assert_eq!(vmin.len(), 1);
    assert!(vmin[0].pinned);
    assert_eq!(vmin[0].value_uv, Some(750_000.0));

    let ov = rom.follow_ov_equation().unwrap();
    assert_eq!(ov.as_equation().unwrap().value_uv, 1_100_000.0);

    let fixed = rom.rail_fixed(0).unwrap().unwrap();
    assert_eq!(fixed.ov_uv, Some(1_100_000.0));
    assert!(!fixed.roles["REL"].as_ref().unwrap().fixed);
    assert!(fixed.roles["ALT"].as_ref().unwrap().fixed);

    let fans = rom.fan_coolers().unwrap().unwrap();
    assert_eq!(fans.channels, vec![0]);
    assert_eq!(fans.extra_curves.len(), 1);
    assert_eq!(fans.extra_curves[0].index, 2);
    assert_eq!(fans.rows[1].policy_copy_of, Some(0));
    assert_eq!(fans.rows[0].policy_copy_offsets, vec![fans.rows[1].policy_offset]);

    let th = rom.thermal_policies().unwrap().unwrap();
    assert_eq!(th.max_temp_index, 1);
    assert_eq!(th.entries[1].temperatures_raw, [83 * 32, 88 * 32, 90 * 32]);

    let fc = rom.factory_clocks().unwrap().unwrap();
    assert!(fc.reviewed);
    assert_eq!(fc.offsets[0].khz, -15_000);
    assert_eq!(fc.clocks[1].khz, 2_520_000);

    let pcf = rom.perf_cf().unwrap().unwrap();
    assert_eq!(pcf.controllers.entries.len(), 3);
    assert_eq!(pcf.policies.entries.len(), 2);
    assert!(pcf.policies.entries[0].active);

    for name in ["gr_pg", "ms", "gr_rg", "difr"] {
        assert!(rom.lpwr_table(name).unwrap().is_some());
    }
    assert!(rom.lpwr_table("unknown").unwrap().is_none());
}

#[test]
fn ada_profiles_direct_and_threshold_and_binding() {
    let blob = build_synthetic_ada(&SyntheticAdaOptions {
        with_profiles: true,
        with_direct_profile: true,
        copies: 2,
        nvgi: true,
        ..Default::default()
    });
    let rom = TableRom::parse(blob.clone(), "profiles_nvgi.rom", Family::Ada).unwrap();
    assert_eq!(rom.chains().len(), 2);
    assert!(rom.integrity_report().valid);
    // NVGI normalization keeps first 64 KiB bank
    assert_eq!(rom.override_blob().unwrap().len(), 0x10000);

    let profiles = rom.power_profiles().unwrap();
    assert_eq!(profiles.len(), 6); // 2, 3, 5, 6, 7, 9
    let levels = rom.profile_levels().unwrap();
    assert_eq!(levels[&0], Vec::<usize>::new());
    assert_eq!(levels[&1], vec![5]);
    assert_eq!(levels[&2], vec![2, 6]);
    assert_eq!(levels[&3], vec![3, 7]);

    let top = rom.top_power_profiles().unwrap();
    assert_eq!(top.len(), 2);
    assert_eq!((top[0].index, top[0].selected_by.as_str()), (3, "direct"));
    assert_eq!((top[1].index, top[1].selected_by.as_str()), (7, "threshold"));
    assert_eq!(top[0].selection_code, TOP_SENSE_CODE);

    let top_single = rom.top_power_profile().unwrap().unwrap();
    assert_eq!(top_single.index, 7);

    let matching = rom.matching_power_profiles().unwrap();
    assert_eq!(matching.len(), 2);

    let binding = rom.profile_binding(&[0]).unwrap().unwrap();
    assert_eq!(binding.top, 7);
    assert_eq!(binding.top_direct, Some(3));
    assert_eq!(binding.unreached, vec![9]);
    // Both chains covered in tied offsets
    assert_eq!(binding.tied["maximum"].len(), 2);
    assert_eq!(binding.tied["default"].len(), 2);
}

#[test]
fn ada_notebook_base_tgp_and_relocated_payload_gate() {
    let nb_blob = build_synthetic_ada(&SyntheticAdaOptions {
        with_efi: false,
        notebook: true,
        ..Default::default()
    });
    let rom = TableRom::parse(nb_blob, "ada_notebook.rom", Family::Ada).unwrap();
    assert!(rom.efi().is_none());
    let base = rom.notebook_base_tgp().unwrap().unwrap();
    assert_eq!(base.row, 2);
    assert_eq!(base.value_raw, 475_000);
    assert_eq!(base.rated_raw, 450_000);
    assert_eq!(base.maximum_raw, 500_000);
    // Ada does not expose runtime_limit_slot
    assert!(rom.runtime_limit_slot().unwrap().is_none());

    // Relocated EFI-less Ada payload: refused by parse(), allowed by parse_with_options(..., true)
    let reloc_blob = build_synthetic_ada(&SyntheticAdaOptions {
        with_efi: false,
        relocated_tweak_in_legacy: true,
        ..Default::default()
    });
    let err = TableRom::parse(reloc_blob.clone(), "reloc.bin", Family::Ada).unwrap_err();
    assert!(err.message.contains("relocated Ada loader payload"));
    let allowed = TableRom::parse_with_options(reloc_blob, "reloc.bin", Family::Ada, true).unwrap();
    assert_eq!(allowed.family(), Family::Ada);
}

#[test]
fn ada_vmin_clone_and_per_chip_tree() {
    let clone_blob = build_synthetic_ada(&SyntheticAdaOptions {
        with_vmin_clone: true,
        ..Default::default()
    });
    let rom = TableRom::parse(clone_blob, "clone.rom", Family::Ada).unwrap();
    let vmin = rom.rail_vmin().unwrap();
    let clone = vmin[0].clone.as_ref().expect("expected coupled VMIN clone");
    assert_eq!(clone.state, "coupled");
    assert_eq!(clone.referrer, 7);
    assert_eq!(clone.constant_uv, 15_000.0);
    assert_eq!(clone.stock_uv, 750_000.0);
    assert_eq!(clone.idle_memory_mhz, 405);
    assert_eq!(clone.memory_mhz, vec![810, 5001, 10501]);

    let chip_blob = build_synthetic_ada(&SyntheticAdaOptions {
        with_per_chip_vmin: true,
        ..Default::default()
    });
    let rom2 = TableRom::parse(chip_blob, "perchip.rom", Family::Ada).unwrap();
    let vmin2 = rom2.rail_vmin().unwrap();
    let tree = vmin2[0].tree.as_ref().expect("expected per-chip VMIN tree");
    assert_eq!(tree.kind, "per-chip");
    assert_eq!(tree.state, "stock");
    assert_eq!(tree.nodes, 1);
    assert_eq!(vmin2[0].highest_uv, Some(800_000.0));
}

#[test]
fn ampere_two_rail_efi_less_notebook_and_empty_table_tail() {
    let mut blob = build_synthetic_ampere(2, true, false);
    // Replace power-image tail with EMPTY_TABLE_TAIL + 3 0xff bytes + repaired checksum
    let end = blob.len();
    blob[end - 16..end - 1].fill(0x00);
    blob[end - 12..end - 4].copy_from_slice(&EMPTY_TABLE_TAIL);
    blob[end - 4..end - 1].fill(0xFF);
    fix_checksum(&mut blob[0x4000..end]);

    let rom = TableRom::parse(blob, "ampere_2rail.rom", Family::Ampere).unwrap();
    assert!(rom.efi().is_none());
    assert!(rom.integrity_report().valid);
    assert!(rom.checksum_padding_reviewed());
    assert_eq!(rom.profile_table().unwrap(), None);

    let slot = rom.runtime_limit_slot().unwrap().unwrap();
    assert_eq!((slot.row, slot.state), (2, 0));

    let clocks = rom.clock_ranges().unwrap();
    assert_eq!(clocks.len(), 10);

    let conn = rom.ampere_policies("connector_power").unwrap();
    assert_eq!(conn.len(), 1);
    assert_eq!(conn[0].summed_cap_rows.len(), 1);
    assert_eq!(conn[0].summed_cap_rows[0].channel_index, 4);

    let csum = rom.ampere_policies("connector_sum").unwrap();
    assert_eq!(csum.len(), 1);
    assert_eq!(csum[0].channel_index, 4);

    let nvvdd = rom.ampere_nvvdd_rows().unwrap();
    assert_eq!(nvvdd.len(), 2);

    let rails = rom.rail_equations().unwrap();
    assert_eq!(rails.len(), 8); // 2 rails * 4 roles
    assert_eq!(rails[4].logical_rail_id, "MSVDD");

    let vmins = rom.rail_vmin().unwrap();
    assert_eq!(vmins.len(), 2);
    assert_eq!(vmins[0].tree.as_ref().unwrap().kind, "compare");
    assert_eq!(vmins[1].tree.as_ref().unwrap().kind, "compare");

    let fans = rom.fan_coolers().unwrap().unwrap();
    assert_eq!(fans.channels, vec![0]);

    // Runtime limit slot state = 1 when header byte 10 == 2
    let rom_on = TableRom::parse(build_synthetic_ampere(1, true, true), "ampere_on.rom", Family::Ampere).unwrap();
    assert_eq!(rom_on.runtime_limit_slot().unwrap().unwrap().state, 1);
}

#[test]
fn turing_type70_follow_ov_fans_and_tail_refusal() {
    let blob = build_synthetic_turing(false, true, true);
    let rom = TableRom::parse(blob.clone(), "turing.rom", Family::Turing).unwrap();
    assert!(rom.integrity_report().valid);
    assert!(rom.checksum_padding_reviewed());
    assert_eq!(rom.chains()[0].len(), 4); // legacy, efi, E0, 0x70
                                          // Trailing 0x70 image is never an owner
    let tail70_start = rom.chains()[0][3].start;
    assert!(rom.owner(tail70_start, 16).is_err());

    let pwr = rom.power_table().unwrap();
    assert_eq!(pwr.tgp_index, 0);
    assert!(!pwr.notebook_power);

    let slot = rom.ampere_policies("slot_power").unwrap();
    assert_eq!(slot.len(), 1);
    assert_eq!(slot[0].policy_type, 1);
    let conn = rom.ampere_policies("connector_power").unwrap();
    assert_eq!(conn.len(), 1);
    assert_eq!(rom.ampere_policies("nvvdd_current_limit").unwrap().len(), 1);
    assert_eq!(rom.ampere_policies("nvvdd_threshold").unwrap().len(), 1);
    assert!(rom.ampere_policies("connector_sum").unwrap().is_empty());

    let clocks = rom.clock_ranges().unwrap();
    assert_eq!(clocks.len(), 10);
    assert_eq!(clocks[0].range_stored, Some(true));
    assert_eq!(clocks[1].range_stored, Some(false));
    assert!(rom.dram_points().is_err());
    assert!(rom.gpc_curve().is_err());
    assert!(rom.clock_programming_vfe().is_err());

    let boot = rom.rail_boot_equations().unwrap();
    assert_eq!(boot.len(), 1);
    assert_eq!(boot[0].selector_raw, 4);

    let ov = rom.follow_ov_equation().unwrap();
    assert_eq!(ov.as_equation().unwrap().value_uv, 1_093_750.0);

    let fans = rom.fan_coolers().unwrap().unwrap();
    assert_eq!(fans.channels, vec![0]);
    assert!(fans.control_offset.is_none());
    assert_eq!(fans.rows[0].curve_levels, [25, 55, 100]);

    // Turing notebook: runtime_limit_slot present, fan_coolers returns None
    let nb = TableRom::parse(
        build_synthetic_turing(true, false, false),
        "turing_nb.rom",
        Family::Turing,
    )
    .unwrap();
    assert_eq!(nb.runtime_limit_slot().unwrap().unwrap().row, 2);
    assert!(nb.fan_coolers().unwrap().is_none());

    // EMPTY_TABLE_TAIL is NOT accepted on Turing
    let mut bad_tail = build_synthetic_turing(false, false, false);
    let end = bad_tail.len();
    bad_tail[end - 16..end - 1].fill(0x00);
    bad_tail[end - 10..end - 2].copy_from_slice(&EMPTY_TABLE_TAIL);
    bad_tail[end - 2] = 0xFF;
    fix_checksum(&mut bad_tail[0x5000..end]);
    let rom_bad = TableRom::parse(bad_tail, "turing_empty_tail.rom", Family::Turing).unwrap();
    assert!(rom_bad.integrity_report().valid);
    assert!(!rom_bad.checksum_padding_reviewed());
}

#[test]
fn error_cases_rejected_cleanly() {
    // Empty blob
    assert!(TableRom::parse(Vec::new(), "empty.rom", Family::Ada).is_err());

    // Invalid checksum causes override_blob to fail
    let mut bad_sum = build_synthetic_ada(&SyntheticAdaOptions::default());
    let last = bad_sum.len() - 1;
    bad_sum[last] ^= 0x01;
    let rom = TableRom::parse(bad_sum, "bad_sum.rom", Family::Ada).unwrap();
    assert!(!rom.integrity_report().valid);
    assert!(rom.override_blob().is_err());

    // Non-0xff padding in NVGI bank fails override_blob normalization
    let mut bad_nvgi = build_synthetic_ada(&SyntheticAdaOptions {
        copies: 2,
        nvgi: true,
        ..Default::default()
    });
    let pad_pos = TableRom::parse(bad_nvgi.clone(), "nvgi.rom", Family::Ada)
        .unwrap()
        .chain_end();
    bad_nvgi[pad_pos] = 0x00;
    let rom_nvgi = TableRom::parse(bad_nvgi, "bad_nvgi.rom", Family::Ada).unwrap();
    assert!(rom_nvgi.integrity_report().valid);
    assert!(rom_nvgi.override_blob().is_err());

    // Wrapperless duplicate chains normalize to primary chain bounds
    let dup = build_synthetic_ada(&SyntheticAdaOptions {
        copies: 2,
        nvgi: false,
        ..Default::default()
    });
    let rom_dup = TableRom::parse(dup.clone(), "dup.rom", Family::Ada).unwrap();
    assert_eq!(rom_dup.override_blob().unwrap().len(), dup.len() / 2);
}

#[test]
fn ada_profiles_errors_and_overlapping_direct_refused() {
    // Direct profile 3 sets the same (policy, field) = (0, maximum) as threshold profile 7 -> refused
    let mut blob = build_synthetic_ada(&SyntheticAdaOptions {
        with_profiles: true,
        with_direct_profile: true,
        ..Default::default()
    });
    let rom0 = TableRom::parse(blob.clone(), "prof.rom", Family::Ada).unwrap();
    let prof_tbl = rom0.profile_table().unwrap().unwrap();
    let prof3_entry = prof_tbl + 0xFE + 3 * 0x49 + 1;
    // Change selector from (1<<8)|0 (default) to (0<<8)|0 (maximum), colliding with profile 7
    put_u32(&mut blob, prof3_entry + 1, 0);
    let rom_collide = TableRom::parse(blob, "collide.rom", Family::Ada).unwrap();
    let err = rom_collide.power_profiles().unwrap_err();
    assert!(err.message.contains("both set a limit at code 3"));

    // Non-ascending thresholds refused
    let mut blob2 = build_synthetic_ada(&SyntheticAdaOptions {
        with_profiles: true,
        ..Default::default()
    });
    let s1 = prof_tbl + 0x0A + 0x3D;
    // Set threshold 1 equal to threshold 0 (300_000)
    put_u32(&mut blob2, s1 + 5 + 7 + 2, 300_000);
    let rom_bad_thr = TableRom::parse(blob2, "bad_thr.rom", Family::Ada).unwrap();
    let err2 = rom_bad_thr.power_profiles().unwrap_err();
    assert!(err2.message.contains("thresholds are not ascending"));
}

#[test]
fn ada_low_extra_fan_curve_and_factory_clocks_unreviewed() {
    let mut blob = build_synthetic_ada(&SyntheticAdaOptions::default());
    let rom0 = TableRom::parse(blob.clone(), "ada.rom", Family::Ada).unwrap();
    let fans0 = rom0.fan_coolers().unwrap().unwrap();
    // Enable unlisted channel 1 policy entry as a low extra curve: set bit 1 in control 0 mask (0x05 -> 0x07)
    let pol1 = fans0.rows[1].policy_offset;
    let ctrl0 = fans0.rows[0].control_offset.unwrap();
    blob[pol1] = 1;
    blob[pol1 + 14..pol1 + 17].copy_from_slice(&[20, 50, 90]);
    put_u32(&mut blob, ctrl0 + 5, 0x07);
    let data_img = rom0.owner(pol1, 1).unwrap();
    fix_checksum(&mut blob[data_img.start..data_img.end]);

    let rom1 = TableRom::parse(blob.clone(), "low_extra.rom", Family::Ada).unwrap();
    let fans1 = rom1.fan_coolers().unwrap().unwrap();
    assert_eq!(fans1.extra_curves.len(), 2);
    assert_eq!(fans1.extra_curves[0].index, 1);
    assert_eq!(fans1.extra_curves[1].index, 2);

    // Bad factory clock header -> reviewed = false, empty entries
    let fc_at = rom1.factory_clocks().unwrap().unwrap().offset;
    blob[fc_at + 6] = 0x09;
    let rom2 = TableRom::parse(blob, "bad_fc.rom", Family::Ada).unwrap();
    let fc2 = rom2.factory_clocks().unwrap().unwrap();
    assert!(!fc2.reviewed);
    assert_eq!(fc2.size, None);
    assert!(fc2.offsets.is_empty());
    assert!(fc2.clocks.is_empty());
}
