//! Integration tests for Ada (`ada-relocated-v1`, `ada-relocated-v2`), Ampere (`ampere-relocated-v1`),
//! and Turing (`turing-e0-end-v1`) loader relocation and normalization modules.

use serde_json::json;
use vbios_core::families::Family;
use vbios_core::rom::ada_relocation::{
    self, derive_pins, host_parser, plan_for, recognize_payload, relocate_address, relocate_v1, relocate_v2,
    relocate_v2_with_margin, render, reviewed_pins, strip_offsets, unexpected_signatures, verify_payload, walk_chain,
    Regions, RelocationError, ARCHIVE_SIZE, BANK_SIZE, DEST_ALIGN, DEST_GAP, FALCON_V3_FIXED, FWSEC_APP, FWSEC_DBG,
    FWSEC_PROD, GSP_BYTES, HOST_SKIP, LAPTOP_TABLE, PAYLOAD_SIZE, RECEIVER_LIMIT, V1_REPRESENTATION, V2_REPRESENTATION,
    VFE_ENTRY_SIZE,
};
use vbios_core::rom::ampere_relocated;
use vbios_core::rom::tables::{TableRom, ADA_VFE_PREFIX, AMPERE_VFE_PREFIX, TURING_VFE_PREFIX};
use vbios_core::rom::turing;

fn put_u16(buf: &mut [u8], at: usize, val: u16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, val: u32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

fn fix_checksum(slice: &mut [u8]) {
    let last = slice.len() - 1;
    slice[last] = 0;
    let sum = slice.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    slice[last] = 0u8.wrapping_sub(sum);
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
    img[size - 16..size - 1].fill(0xFF);
    img
}

fn build_npds_image(size: usize, device: u16, image_type: u8, last: bool, with_npde: bool) -> Vec<u8> {
    assert_eq!(size % 512, 0);
    let mut img = vec![0u8; size];
    img[0] = b'V';
    img[1] = b'N';
    put_u16(&mut img, 0x18, 0x20);
    let h = 0x20;
    img[h..h + 4].copy_from_slice(b"NPDS");
    put_u16(&mut img, h + 4, 0x10DE);
    put_u16(&mut img, h + 6, device);
    put_u16(&mut img, h + 10, 0x18);
    put_u16(&mut img, h + 0x10, (size / 512) as u16);
    img[h + 0x14] = image_type;
    img[h + 0x15] = if last { 0x80 } else { 0x00 };
    if with_npde {
        let npde = 0x40;
        img[npde..npde + 4].copy_from_slice(b"NPDE");
        put_u16(&mut img, npde + 4, 0x0100);
        put_u16(&mut img, npde + 6, 0x0010);
        put_u16(&mut img, npde + 8, (size / 512) as u16);
        img[npde + 0x0A] = if last { 0x80 } else { 0x00 };
    }
    img[size - 16..size - 1].fill(0xFF);
    img
}

fn install_bit(legacy: &mut [u8], bit_at: usize, tokens: &[(u8, u8, u16, u16)]) {
    legacy[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
    legacy[bit_at + 6] = 0;
    legacy[bit_at + 7] = 1;
    legacy[bit_at + 8] = 12;
    legacy[bit_at + 9] = 6;
    legacy[bit_at + 10] = tokens.len() as u8;
    let sum = legacy[bit_at..bit_at + 11]
        .iter()
        .fold(0u8, |acc, &b| acc.wrapping_add(b));
    legacy[bit_at + 11] = 0u8.wrapping_sub(sum);
    for (i, &(tid, version, size, ptr)) in tokens.iter().enumerate() {
        let e = bit_at + 12 + i * 6;
        legacy[e] = tid;
        legacy[e + 1] = version;
        put_u16(legacy, e + 2, size);
        put_u16(legacy, e + 4, ptr);
    }
}

struct SyntheticAdaRelocOpts {
    with_efi: bool,
    laptop: bool,
    include_fwsec_app: bool,
    rename_fwsec_prod: bool,
    mismatch_fwsec_size: bool,
    extra_tail_bytes: usize,
    preexisting_55aa: bool,
}

impl Default for SyntheticAdaRelocOpts {
    fn default() -> Self {
        Self {
            with_efi: true,
            laptop: false,
            include_fwsec_app: false,
            rename_fwsec_prod: false,
            mismatch_fwsec_size: false,
            extra_tail_bytes: 0,
            preexisting_55aa: false,
        }
    }
}

/// Builds a self-contained synthetic Ada primary bank that satisfies every check of
/// `derive_pins`, `plan_for`, `render`, `verify_payload`, and `relocate_v2` (both desktop
/// zero-area and laptop `FWSEC_DBG` slot paths).
fn build_synthetic_ada_bank(opts: &SyntheticAdaRelocOpts) -> Vec<u8> {
    let prefix_size = 0x400usize;
    let legacy_size = 0x8000usize;
    let efi_size = if opts.with_efi { 0x1000usize } else { 0usize };
    let npds1_size = 0x1000usize;
    let npds2_size = 0x10000usize;
    let device = if opts.laptop { 0x28A0u16 } else { 0x2684u16 };

    // Legacy image: mark non-last if EFI follows, else last=true when EFI-less (host loader
    // still walks E0 after legacy? Wait: walk_chain stops when last=true! On EFI-less Ada
    // laptop, legacy PCIR has last=false? Let's verify: in walk_chain, `last` is checked at
    // the end of each image, so legacy MUST have last=false when E0 follows in walk_chain,
    // wait: how does EFI-less AD103_4090_laptop work in TableRom vs walk_chain?
    // In `structure::image_chains`, PCIR legacy has `last = true` AND NPDE has `last = false`!
    // Look at `walk_chain`: NPDE overrides `last` when NPDE is present! On EFI-less 4090 Laptop,
    // legacy PCIR has `last=true` (so `scan_images` sets `legacy.last=true` for `image_chains`)
    // AND legacy has an NPDE header with `last=false` so `walk_chain` continues into E0!)
    let mut legacy = build_pcir_image(legacy_size, device, 0, !opts.with_efi);
    if !opts.with_efi {
        // Add NPDE after PCIR (at 0x40 + 0x18 rounded to 0x10 -> 0x60) with last=false
        let npde = 0x60;
        legacy[npde..npde + 4].copy_from_slice(b"NPDE");
        put_u16(&mut legacy, npde + 4, 0x0100);
        put_u16(&mut legacy, npde + 6, 0x0010);
        put_u16(&mut legacy, npde + 8, (legacy_size / 512) as u16);
        legacy[npde + 0x0A] = 0x00; // not last for host loader
    }

    // Fill legacy outside headers & zero area with non-zero code sentinel bytes (0x90 NOP)
    // Zero area lives at [0x3000, 0x6000) (size 0x3000 = 12 KiB).
    let zero_start = 0x3000usize;
    let zero_end = 0x6000usize;
    legacy[0x100..zero_start].fill(0x90);
    legacy[zero_start..zero_end].fill(0x00);
    legacy[zero_end..legacy_size - 16].fill(0x90);

    // Optional preexisting headerless 55AA inside legacy code area (at 0x6400)
    if opts.preexisting_55aa {
        legacy[0x6400] = 0x55;
        legacy[0x6401] = 0xAA;
        put_u16(&mut legacy, 0x6418, 0x20);
        legacy[0x6420..0x6424].copy_from_slice(b"NONE");
    }

    // BIT tokens inside legacy [0x0100..0x0600)
    let p_tok = 0x0200usize; // size 252
    let c_tok = 0x0340usize; // size 44
    let m_tok = 0x0380usize; // size 41
    let fp_tok = 0x03C0usize; // size 4 ('p')
    let i_tok = 0x0400usize; // size 110 ('i')
    legacy[p_tok..p_tok + 252].fill(0);
    legacy[c_tok..c_tok + 44].fill(0);
    legacy[m_tok..m_tok + 41].fill(0);
    legacy[fp_tok..fp_tok + 4].fill(0);
    legacy[i_tok..i_tok + 110].fill(0);

    install_bit(
        &mut legacy,
        0x0100,
        &[
            (b'P', 2, 252, p_tok as u16),
            (b'C', 2, 44, c_tok as u16),
            (b'M', 2, 41, m_tok as u16),
            (b'p', 2, 4, fp_tok as u16),
            (b'i', 2, 110, i_tok as u16),
        ],
    );

    // BIT M zero tables anchor the zero area at zero_start and zero_start + 0x0C
    put_u32(&mut legacy, m_tok + 5, zero_start as u32);
    put_u32(&mut legacy, m_tok + 9, (zero_start + 0x0C) as u32);

    // EFI image (not marked last so walk_chain continues into NPDS1)
    let efi = if opts.with_efi {
        let mut e = build_pcir_image(efi_size, device, 3, false);
        fix_checksum(&mut e);
        Some(e)
    } else {
        None
    };

    // NPDS1 (expansion directory): logical offset = legacy_size = 0x8000
    let mut npds1 = build_npds_image(npds1_size, device, 0xE0, false, true);

    // NPDS2 (main tables + ucodes): logical offset = legacy_size + npds1_size = 0x9000
    let npds2_log = legacy_size + npds1_size;
    let mut npds2 = build_npds_image(npds2_size, device, 0xE0, true, true);
    npds2[0x100..npds2_size - 1].fill(0xFF);

    // Falcon ucode descriptors & bodies inside NPDS2 (below R_LOW)
    // Put FWSEC_DBG (0x45) at npds2 + 0x1400 and FWSEC_PROD (0x85) at npds2 + 0x5400.
    // Descriptor v3: hdr = (desc_size << 16) | (3 << 8) | 1, stored = 0x3000 (12 KiB)
    let desc_size = FALCON_V3_FIXED + 0x14; // 0x40
    let stored_size = 0x3000usize;
    let dbg_rel = 0x1400usize;
    let prod_rel = 0x5400usize;
    let dbg_log = npds2_log + dbg_rel;
    let prod_log = npds2_log + prod_rel;

    let write_v3_ucode = |buf: &mut [u8], rel: usize, dsz: usize, st: usize, fill: u8| {
        let hdr = ((dsz as u32) << 16) | (3u32 << 8) | 1u32;
        put_u32(buf, rel, hdr);
        put_u32(buf, rel + 4, st as u32);
        put_u32(buf, rel + 0x08, 0x200); // pkc offset in dmem
        put_u32(buf, rel + 0x0C, 0x100); // interface offset in dmem
        put_u32(buf, rel + 0x14, 0x1000); // IMEMLoadSize
        buf[rel + dsz..rel + dsz + st].fill(fill);
    };
    write_v3_ucode(&mut npds2, dbg_rel, desc_size, stored_size, 0xA5);
    let prod_stored = if opts.mismatch_fwsec_size {
        stored_size + 0x100
    } else {
        stored_size
    };
    write_v3_ucode(&mut npds2, prod_rel, desc_size, prod_stored, 0x5A);

    // Table chain inside NPDS2 starting at npds2 + 0x9000 (above all ucodes):
    // 1. rammap (P+0x04) at +0x9000: version 0x11, hdr 6, len 8, ssz 2, snr 1, cnt 28 -> size 286 (>= 0x100)
    let rammap_rel = 0x9000usize;
    let rammap_size = 6 + 28 * (8 + 2);
    npds2[rammap_rel] = 0x11;
    npds2[rammap_rel + 1] = 6;
    npds2[rammap_rel + 2] = 8;
    npds2[rammap_rel + 3] = 2;
    npds2[rammap_rel + 4] = 1;
    npds2[rammap_rel + 5] = 28;
    npds2[rammap_rel + 6..rammap_rel + rammap_size].fill(0x11);

    // 2. tweak (P+0x08) = start of R_LOW at rammap_rel + rammap_size
    let tweak_rel = rammap_rel + rammap_size;
    let before_vfe_rel = tweak_rel + 0x200; // R_LOW has tweak + before_vfe
    npds2[tweak_rel..before_vfe_rel].fill(0x22);

    // 3. before_vfe (P+0xE8): hs 4, es 8, cnt 4 -> size 36 -> ends right at VFE
    let before_vfe_size = 4 + 8 * 4;
    npds2[before_vfe_rel] = 0x10;
    npds2[before_vfe_rel + 1] = 4;
    npds2[before_vfe_rel + 2] = 8;
    npds2[before_vfe_rel + 3] = 4;
    npds2[before_vfe_rel + 4..before_vfe_rel + before_vfe_size].fill(0x33);

    // 4. VFE (P+0x20): 0x30 header (size 0x0B), 50 vars (25B each) + 10 eqs (25B each) = 1511 bytes
    let vfe_rel = before_vfe_rel + before_vfe_size;
    let vfe_size = 0x0B + (50 + 10) * VFE_ENTRY_SIZE;
    npds2[vfe_rel..vfe_rel + 5].copy_from_slice(&ADA_VFE_PREFIX);
    npds2[vfe_rel + 5] = 10;
    npds2[vfe_rel + 0x0B..vfe_rel + vfe_size].fill(0x00);

    // 5. after_vfe (P+0x28) = start of R_TAIL
    let after_vfe_rel = vfe_rel + vfe_size;
    // Power channel table (P+0x3C) inside R_TAIL so power_rows() parses cleanly (32 entries x 26B)
    let ch_rel = after_vfe_rel + 0x40;
    npds2[after_vfe_rel..ch_rel].fill(0x44);
    let ch_size = 6 + 32 * 26;
    npds2[ch_rel] = 0x20;
    npds2[ch_rel + 1] = 6;
    npds2[ch_rel + 2] = 0x1A;
    npds2[ch_rel + 3] = 0x20;
    npds2[ch_rel + 4] = 6;
    npds2[ch_rel + 5] = 0;
    npds2[ch_rel + 6..ch_rel + ch_size].fill(0);
    npds2[ch_rel + 6] = 0x02;
    npds2[ch_rel + 7] = 0xF5;

    // Power policy table (P+0x2C) inside R_TAIL: v0x30, hs 0x32, es 0x53, 2 rows
    let pwr_rel = ch_rel + ch_size + 0x10;
    npds2[ch_rel + ch_size..pwr_rel].fill(0x44);
    let pwr_hs = 0x32usize;
    let pwr_es = 0x53usize;
    let pwr_size = pwr_hs + 2 * pwr_es;
    npds2[pwr_rel] = 0x30;
    npds2[pwr_rel + 1] = pwr_hs as u8;
    npds2[pwr_rel + 2] = pwr_es as u8;
    npds2[pwr_rel + 3] = 2;
    npds2[pwr_rel + 10] = 0; // TGP row 0
    npds2[pwr_rel + 11..pwr_rel + pwr_hs].fill(0);
    let r0 = pwr_rel + pwr_hs;
    npds2[r0..r0 + 2 * pwr_es].fill(0);
    npds2[r0] = 0x01; // mW class 1
    npds2[r0 + 1] = 0;
    put_u32(&mut npds2, r0 + 2, 100_000);
    put_u32(&mut npds2, r0 + 6, 200_000);
    put_u32(&mut npds2, r0 + 10, 250_000);

    // Falcon ucode table (BIT 'p') inside R_TAIL right after power table
    let falcon_rel = pwr_rel + pwr_size + 0x20;
    npds2[pwr_rel + pwr_size..falcon_rel].fill(0x44);
    let falcon_count = 4usize;
    let falcon_size = 6 + 6 * falcon_count;
    npds2[falcon_rel] = 1; // version
    npds2[falcon_rel + 1] = 6; // hs
    npds2[falcon_rel + 2] = 6; // es
    npds2[falcon_rel + 3] = falcon_count as u8;
    npds2[falcon_rel + 4] = 0;
    npds2[falcon_rel + 5] = 0;
    npds2[falcon_rel + 6..falcon_rel + falcon_size].fill(0);
    // Entry 0: FWSEC_DBG (0x45)
    let e0 = falcon_rel + 6;
    npds2[e0] = FWSEC_DBG;
    npds2[e0 + 1] = 1;
    put_u32(&mut npds2, e0 + 2, dbg_log as u32);
    // Entry 1: FWSEC_PROD (0x85) (or renamed 0x86 for refusal test)
    let e1 = falcon_rel + 6 + 6;
    npds2[e1] = if opts.rename_fwsec_prod { 0x86 } else { FWSEC_PROD };
    npds2[e1 + 1] = 1;
    put_u32(&mut npds2, e1 + 2, prod_log as u32);
    // Entry 2: optional FWSEC_APP (0x05)
    if opts.include_fwsec_app {
        let e2 = falcon_rel + 6 + 12;
        npds2[e2] = FWSEC_APP;
        npds2[e2 + 1] = 1;
        put_u32(&mut npds2, e2 + 2, prod_log as u32);
    }

    // Laptop table inside R_TAIL + optional bulk so R_TAIL exceeds legacy zero area
    let tail_extra_start = falcon_rel + falcon_size;
    let tail_extra_len = if opts.laptop {
        0x2200 + opts.extra_tail_bytes
    } else {
        0x100 + opts.extra_tail_bytes
    };
    npds2[tail_extra_start..tail_extra_start + tail_extra_len].fill(0x77);
    // End of content inside NPDS2 (everything after this up to checksum byte is 0xFF)
    let content_end_rel = tail_extra_start + tail_extra_len;
    assert!(content_end_rel + 0x50 < npds2_size);

    // Wire BIT pointers in legacy
    put_u32(&mut legacy, p_tok + 0x04, (npds2_log + rammap_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x08, (npds2_log + tweak_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x20, (npds2_log + vfe_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x28, (npds2_log + after_vfe_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x2C, (npds2_log + pwr_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x3C, (npds2_log + ch_rel) as u32);
    put_u32(&mut legacy, p_tok + 0xE8, (npds2_log + before_vfe_rel) as u32);
    if opts.laptop {
        put_u32(&mut legacy, p_tok + LAPTOP_TABLE, (npds2_log + tail_extra_start) as u32);
    }
    put_u32(&mut legacy, fp_tok, (npds2_log + falcon_rel) as u32);

    // Add one expansion-relative directory entry in NPDS1 referencing power table
    put_u32(&mut npds1, 0x100, (npds2_log + pwr_rel - legacy_size) as u32);

    fix_checksum(&mut legacy);
    fix_checksum(&mut npds1);
    fix_checksum(&mut npds2);

    let mut bank = vec![0xFFu8; prefix_size];
    bank.extend_from_slice(&legacy);
    if let Some(e) = efi {
        bank.extend_from_slice(&e);
    }
    bank.extend_from_slice(&npds1);
    bank.extend_from_slice(&npds2);
    bank
}

fn build_synthetic_ampere_bank(device: u16, with_efi: bool, efi_marked_last: bool) -> Vec<u8> {
    let prefix = 0x200usize;
    let legacy_size = 0x800usize;
    let efi_size = if with_efi { 0x200usize } else { 0usize };
    let npds1_size = 0x200usize;
    let npds2_size = 0x2000usize;

    // On real EFI-less Ampere laptops, legacy PCIR has last=true AND NPDE has last=false
    let mut legacy = build_pcir_image(legacy_size, device, 0, !with_efi);
    if !with_efi {
        let npde = 0x60;
        legacy[npde..npde + 4].copy_from_slice(b"NPDE");
        put_u16(&mut legacy, npde + 4, 0x0100);
        put_u16(&mut legacy, npde + 6, 0x0010);
        put_u16(&mut legacy, npde + 8, (legacy_size / 512) as u16);
        legacy[npde + 0x0A] = 0x00;
    }

    let p_tok = 0x0200usize;
    let u_tok = 0x0320usize;
    let i_tok = 0x0340usize;
    let b_tok = 0x03C0usize;
    install_bit(
        &mut legacy,
        0x0100,
        &[
            (b'P', 2, 0x100, p_tok as u16),
            (b'u', 1, 0x14, u_tok as u16),
            (b'i', 2, 0x70, i_tok as u16),
            (b'B', 2, 0x30, b_tok as u16),
        ],
    );

    let efi = if with_efi {
        let mut e = build_pcir_image(efi_size, device, 3, efi_marked_last);
        fix_checksum(&mut e);
        Some(e)
    } else {
        None
    };

    let mut npds1 = build_npds_image(npds1_size, device, 0xE0, false, true);
    let mut npds2 = build_npds_image(npds2_size, device, 0xE0, true, true);

    let npds2_log = legacy_size + npds1_size;
    // Power channel table (P+0x3C) so power_rows() parses cleanly (32 entries x 26B = 838B)
    let ch_rel = 0x100usize;
    npds2[ch_rel] = 0x20;
    npds2[ch_rel + 1] = 6;
    npds2[ch_rel + 2] = 0x1A;
    npds2[ch_rel + 3] = 0x20;
    npds2[ch_rel + 4] = 6;
    npds2[ch_rel + 5] = 0;
    npds2[ch_rel + 6] = 0x02;
    npds2[ch_rel + 7] = 0xF5;

    // Power policy table (P+0x2C): Ampere v0x30, hs 0x32, es 0x47, 2 rows
    let pwr_rel = 0x500usize;
    let pwr_hs = 0x32usize;
    let pwr_es = 0x47usize;
    npds2[pwr_rel] = 0x30;
    npds2[pwr_rel + 1] = pwr_hs as u8;
    npds2[pwr_rel + 2] = pwr_es as u8;
    npds2[pwr_rel + 3] = 2;
    npds2[pwr_rel + 10] = 0;
    let r0 = pwr_rel + pwr_hs;
    npds2[r0] = 0x01;
    put_u32(&mut npds2, r0 + 2, 100_000);
    put_u32(&mut npds2, r0 + 6, 320_000);
    put_u32(&mut npds2, r0 + 10, 350_000);

    // VFE table (P+0x20)
    let vfe_rel = 0x800usize;
    npds2[vfe_rel..vfe_rel + 5].copy_from_slice(&AMPERE_VFE_PREFIX);
    npds2[vfe_rel + 5] = 4;

    put_u32(&mut legacy, p_tok + 0x20, (npds2_log + vfe_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x2C, (npds2_log + pwr_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x3C, (npds2_log + ch_rel) as u32);
    // Valid extra pointers inside logical view
    put_u32(&mut legacy, u_tok + 0x0D, (npds2_log + 0x100) as u32);
    put_u32(&mut legacy, i_tok + 0x58, (npds2_log + 0x120) as u32);
    put_u32(&mut legacy, b_tok + 0x21, (npds2_log + 0x140) as u32);

    fix_checksum(&mut legacy);
    fix_checksum(&mut npds1);
    fix_checksum(&mut npds2);

    let mut bank = vec![0xFFu8; prefix];
    bank.extend_from_slice(&legacy);
    if let Some(e) = efi {
        bank.extend_from_slice(&e);
    }
    bank.extend_from_slice(&npds1);
    bank.extend_from_slice(&npds2);
    bank.extend_from_slice(&[0xFFu8; 0x600]); // trailing bank bytes dropped by ampere-relocated-v1
    bank
}

fn build_synthetic_turing_bank(with_efi: bool, with_type70: bool, with_npde: bool) -> Vec<u8> {
    let prefix = 0x200usize;
    let legacy_size = 0x800usize;
    let efi_size = if with_efi { 0x200usize } else { 0usize };
    let npds1_size = 0x200usize;
    let npds2_size = 0x1000usize;
    let type70_size = 0x400usize;
    let device = 0x1E07u16; // RTX 2080 Ti

    let mut legacy = build_pcir_image(legacy_size, device, 0, !with_efi);
    let p_tok = 0x0200usize;
    install_bit(&mut legacy, 0x0100, &[(b'P', 2, 0x100, p_tok as u16)]);

    let efi = if with_efi {
        let mut e = build_pcir_image(efi_size, device, 3, true);
        fix_checksum(&mut e);
        Some(e)
    } else {
        None
    };

    let mut npds1 = build_npds_image(npds1_size, device, 0xE0, false, true);
    let mut npds2 = build_npds_image(npds2_size, device, 0xE0, !with_type70, with_npde);
    let npds2_log = legacy_size + npds1_size;

    // Power channel table (P+0x3C) so power_rows() parses cleanly (20 entries x 22B = 446B)
    let ch_rel = 0x100usize;
    npds2[ch_rel] = 0x20;
    npds2[ch_rel + 1] = 6;
    npds2[ch_rel + 2] = 0x16;
    npds2[ch_rel + 3] = 0x14;
    npds2[ch_rel + 4] = 6;
    npds2[ch_rel + 5] = 0;
    npds2[ch_rel + 6] = 0x02;
    npds2[ch_rel + 7] = 0xF5;

    // Power policy table (P+0x2C): Turing v0x30, hs 0x2C, es 0x42, 1 row
    let pwr_rel = 0x400usize;
    npds2[pwr_rel] = 0x30;
    npds2[pwr_rel + 1] = 0x2C;
    npds2[pwr_rel + 2] = 0x42;
    npds2[pwr_rel + 3] = 1;
    npds2[pwr_rel + 10] = 0;
    let r0 = pwr_rel + 0x2C;
    npds2[r0] = 0x01;
    put_u32(&mut npds2, r0 + 2, 100_000);
    put_u32(&mut npds2, r0 + 6, 250_000);
    put_u32(&mut npds2, r0 + 10, 300_000);

    let vfe_rel = 0x600usize;
    npds2[vfe_rel..vfe_rel + 5].copy_from_slice(&TURING_VFE_PREFIX);
    npds2[vfe_rel + 5] = 4;

    put_u32(&mut legacy, p_tok + 0x20, (npds2_log + vfe_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x2C, (npds2_log + pwr_rel) as u32);
    put_u32(&mut legacy, p_tok + 0x3C, (npds2_log + ch_rel) as u32);

    fix_checksum(&mut legacy);
    fix_checksum(&mut npds1);
    fix_checksum(&mut npds2);

    let mut bank = vec![0xFFu8; prefix];
    bank.extend_from_slice(&legacy);
    if let Some(e) = efi {
        bank.extend_from_slice(&e);
    }
    bank.extend_from_slice(&npds1);
    bank.extend_from_slice(&npds2);
    if with_type70 {
        let mut t70 = build_npds_image(type70_size, device, 0x70, true, false);
        fix_checksum(&mut t70);
        bank.extend_from_slice(&t70);
    }
    bank.extend_from_slice(&[0xFFu8; 0x400]);
    bank
}

#[test]
fn ada_v1_constants_and_closed_pin_refusals() {
    assert_eq!(V1_REPRESENTATION, "ada-relocated-v1");
    assert_eq!(V2_REPRESENTATION, "ada-relocated-v2");
    assert_eq!(PAYLOAD_SIZE - HOST_SKIP, GSP_BYTES);
    const {
        assert!(GSP_BYTES <= RECEIVER_LIMIT);
        assert!(PAYLOAD_SIZE > RECEIVER_LIMIT);
    }
    assert_eq!(BANK_SIZE, 0xE0000);
    assert_eq!(ARCHIVE_SIZE, 2_048_000);

    // Impostor payload with exact size is not recognized
    let impostor = vec![0u8; PAYLOAD_SIZE];
    assert_eq!(recognize_payload(&impostor).unwrap(), None);
    assert_eq!(recognize_payload(&[0u8; 64]).unwrap(), None);

    // Unreviewed archive and bank inputs fail closed
    let bank = vec![0u8; BANK_SIZE];
    let err = relocate_v1(&bank, &bank).unwrap_err();
    assert_eq!(err.code, "UNREVIEWED_RELOCATION_SOURCE");

    let rev_err = reviewed_pins(&bank).unwrap_err();
    assert!(rev_err.message().contains("not a reviewed input"));
    let short_err = reviewed_pins(&[0u8; 1024]).unwrap_err();
    assert!(short_err.message().contains("917,504-byte"));
}

#[test]
fn unexpected_signatures_rule_matches_reference_matrix() {
    let mut view = vec![0u8; 0x1000];
    view[0x400] = 0x55;
    view[0x401] = 0xAA;
    let mut new = view.clone();
    assert_eq!(unexpected_signatures(&view, &new, &[], true), (vec![], vec![0x400]));
    assert_eq!(unexpected_signatures(&view, &new, &[], false), (vec![0x400], vec![]));

    new[0x600] = 0x55;
    new[0x601] = 0xAA;
    assert_eq!(
        unexpected_signatures(&view, &new, &[], true),
        (vec![0x600], vec![0x400])
    );

    // A PCI header behind 55AA is never tolerated on either side
    for side in ["source", "relocated"] {
        let mut source = view.clone();
        let mut relocated = view.clone();
        let target = if side == "source" { &mut source } else { &mut relocated };
        target[0x418] = 0x20;
        target[0x420..0x424].copy_from_slice(b"PCIR");
        assert_eq!(
            unexpected_signatures(&source, &relocated, &[], true),
            (vec![0x400], vec![])
        );
    }

    // VN is tolerated only inside the legacy image (before min(image_starts)) and without PCIR/NPDS
    let mut vn = view.clone();
    vn[0x400..0x402].copy_from_slice(b"VN");
    assert_eq!(unexpected_signatures(&vn, &vn, &[], true), (vec![0x400], vec![]));
    assert_eq!(unexpected_signatures(&vn, &vn, &[0x400], true), (vec![], vec![]));
    assert_eq!(unexpected_signatures(&vn, &vn, &[0x800], true), (vec![], vec![0x400]));
    assert_eq!(unexpected_signatures(&vn, &vn, &[0x800], false), (vec![0x400], vec![]));
    assert_eq!(unexpected_signatures(&vn, &vn, &[0x200], true), (vec![0x400], vec![]));
    assert_eq!(unexpected_signatures(&view, &vn, &[0x800], true), (vec![0x400], vec![]));

    for header in [b"NPDS", b"PCIR"] {
        for side in ["source", "relocated"] {
            let mut source = vn.clone();
            let mut relocated = vn.clone();
            let target = if side == "source" { &mut source } else { &mut relocated };
            target[0x418] = 0x20;
            target[0x420..0x424].copy_from_slice(header);
            assert_eq!(
                unexpected_signatures(&source, &relocated, &[0x800], true),
                (vec![0x400], vec![])
            );
        }
    }
}

#[test]
fn relocate_address_and_host_parser_and_strip_offsets() {
    let regions = Regions {
        r_low: (0x78B8F, 0x7A40C),
        vfe: (0x7A40C, 0x81258),
        r_tail: (0x81258, 0x8505B),
    };
    assert_eq!(relocate_address(0x1000, &regions, 0x9980, 0xB200), 0x1000);
    assert_eq!(relocate_address(0x78B8F, &regions, 0x9980, 0xB200), 0x9980);
    assert_eq!(relocate_address(0x7A40C, &regions, 0x9980, 0xB200), 0x78B8F);
    assert_eq!(relocate_address(0x81258, &regions, 0x9980, 0xB200), 0xB200);
    assert_eq!(relocate_address(0x90000, &regions, 0x9980, 0xB200), 0x90000);

    let mut legacy = build_pcir_image(0x800, 0x28B0, 0, true);
    fix_checksum(&mut legacy);
    let mut img = vec![0xFFu8; 0x200];
    img.extend_from_slice(&legacy);
    assert_eq!(host_parser(&img, 0x28B0_10DE), Some(0x200));
    assert_eq!(host_parser(&img, 0x2684_10DE), None);

    // Corrupted checksum rejected
    let mut bad = img.clone();
    bad[0x200 + 0x100] ^= 1;
    assert_eq!(host_parser(&bad, 0x28B0_10DE), None);

    // Duplicate legacy image rejected
    let mut dup = img.clone();
    dup.extend_from_slice(&legacy);
    assert_eq!(host_parser(&dup, 0x28B0_10DE), None);

    // strip_offsets removes *offset, *offsets, rail_entry recursively
    let val = json!({
        "offset": 100,
        "maximum_offset": 200,
        "policy_copy_offsets": [1, 2],
        "rail_entry": 300,
        "value_raw": 42,
        "nested": [{"input_offset": 5, "mhz": 1500}]
    });
    assert_eq!(strip_offsets(val), json!({"value_raw": 42, "nested": [{"mhz": 1500}]}));
}

#[test]
fn ada_v2_desktop_relocates_verifies_and_rejects_mutants() {
    let bank = build_synthetic_ada_bank(&SyntheticAdaRelocOpts {
        preexisting_55aa: true,
        ..Default::default()
    });
    let parser = TableRom::parse(bank.clone(), "<synthetic ada desktop>", Family::Ada).unwrap();
    assert!(parser.integrity_report().valid);

    let (payload, proof) = relocate_v2(&parser).unwrap();
    assert_eq!(proof.tail_destination, "legacy-zero-area");
    assert!(proof.fwsec_dbg_slot.is_none());
    assert!(proof.checksums_zero);
    assert!(proof.bit_unique);
    assert_eq!(proof.host_parser_skip, 0x400);
    assert!(proof.gsp_bytes <= RECEIVER_LIMIT);
    assert_eq!(proof.preexisting_signatures_tolerated, vec![0x6400]);
    assert_eq!(proof.general.as_ref().unwrap().expansion_relative_directory_entries, 1);
    let probes = proof.semantic_probes.as_ref().unwrap();
    assert_eq!(probes["power_rows"], json!("equal"));

    let pins = derive_pins(&bank, 0x400).unwrap();
    assert_eq!(pins.dest_low, 0x300C + DEST_GAP);
    assert_eq!(pins.dest_tail % DEST_ALIGN, 0);
    assert!(pins.tail_area.is_none());
    let plan = plan_for(&bank, Some(&pins)).unwrap();
    assert_eq!(render(&plan, &bank).unwrap(), payload);

    // Checksum-correct mutants must be rejected by verify_payload
    let start = pins.legacy_start;
    let mutate_legacy = |logical: usize, data: &[u8]| -> Vec<u8> {
        let mut b = payload.clone();
        b[start + logical..start + logical + data.len()].copy_from_slice(data);
        fix_checksum(&mut b[start..start + plan.legacy_length]);
        b
    };

    // 1. Mutated BIT pointer
    let p2c_site = *plan
        .labels
        .iter()
        .find(|(_, label)| label.as_str() == "P+0x2c")
        .unwrap()
        .0;
    let bad_ptr = (plan.updates[&p2c_site] as u32 + 1).to_le_bytes();
    assert!(verify_payload(&bank, &mutate_legacy(p2c_site, &bad_ptr), Some(&pins)).is_err());

    // 2. Foreign 55AA signature in zero gap
    let gap = pins.dest_low & !0x1FF;
    let foreign = mutate_legacy(gap, &[0x55, 0xAA]);
    let images = walk_chain(&foreign, start).unwrap();
    assert!(images.iter().all(|i| {
        foreign[i.start..i.start + i.length]
            .iter()
            .fold(0u8, |a, &b| a.wrapping_add(b))
            == 0
    }));
    assert!(verify_payload(&bank, &foreign, Some(&pins)).is_err());

    // 3. Relocated table byte mutation
    assert!(verify_payload(&bank, &mutate_legacy(pins.dest_tail + 0x10, &[0x5A]), Some(&pins)).is_err());

    // 4. Truncated payload
    assert!(verify_payload(&bank, &payload[..payload.len() - 512], Some(&pins)).is_err());

    // 5. Modified IFR prefix
    let mut bad_prefix = payload.clone();
    bad_prefix[0x10] ^= 1;
    assert!(verify_payload(&bank, &bad_prefix, Some(&pins)).is_err());

    // Desktop DoesNotFit message (no laptop mention)
    let fit_err = relocate_v2_with_margin(&parser, 0x2000).unwrap_err();
    assert_eq!(fit_err.code, "RELOCATION_DOES_NOT_FIT");
    assert!(fit_err.message.contains("524288-byte GSP limit"));
    assert!(!fit_err.message.contains("laptop"));

    // Non-Ada family refused with UNREVIEWED_RELOCATION_SOURCE
    let amp_bank = build_synthetic_ampere_bank(0x2204, true, false);
    let amp_parser = TableRom::parse(amp_bank, "<amp>", Family::Ampere).unwrap();
    let fam_err = relocate_v2(&amp_parser).unwrap_err();
    assert_eq!(fam_err.code, "UNREVIEWED_RELOCATION_SOURCE");
}

#[test]
fn ada_v2_laptop_fwsec_dbg_slot_with_and_without_efi_and_mutants() {
    for with_efi in [true, false] {
        let bank = build_synthetic_ada_bank(&SyntheticAdaRelocOpts {
            with_efi,
            laptop: true,
            ..Default::default()
        });
        let parser = TableRom::parse(bank.clone(), "<synthetic ada laptop>", Family::Ada).unwrap();
        assert!(parser.integrity_report().valid);

        let (payload, proof) = relocate_v2(&parser).unwrap();
        assert_eq!(proof.tail_destination, "fwsec-dbg-slot");
        let slot_proof = proof.fwsec_dbg_slot.as_ref().unwrap();
        assert_eq!(slot_proof.zeroed_entry_index, 0);
        assert_eq!(slot_proof.kept_ucodes, 1);
        assert_eq!(slot_proof.references_inside_ucode_area, 0);
        assert!(slot_proof.spare_bytes > 0);
        assert_eq!(proof.semantic_probes.as_ref().unwrap()["power_rows"], json!("equal"));

        let pins = derive_pins(&bank, 0x400).unwrap();
        assert_eq!(pins.tail_area.as_ref().unwrap().kind, "fwsec-dbg-slot");
        let plan = plan_for(&bank, Some(&pins)).unwrap();
        let fwsec = plan.fwsec.as_ref().unwrap();

        // Read through relocated BIT 'p': entry 0 is zeroed, FWSEC_PROD is byte-identical
        let new_view = &payload[pins.legacy_start..];
        let relocated_table = ada_relocation::falcon_ucodes(new_view, &plan.tokens).unwrap();
        assert_eq!(relocated_table.entries[0].app, 0);
        assert_eq!(relocated_table.entries[0].target, 0);
        assert_eq!(relocated_table.entries[0].desc, 0);
        let prod_entry = relocated_table.entries.iter().find(|e| e.app == FWSEC_PROD).unwrap();
        let (p0, p1) = prod_entry.footprint.unwrap();
        assert_eq!(&new_view[p0..p1], &plan.view[p0..p1]);

        // Re-ingesting the relocated payload must fail!
        let reparse_err = TableRom::parse(payload.clone(), "<relocated>", Family::Ada).unwrap_err();
        if with_efi {
            assert!(reparse_err.message.contains("lacks a contiguous EFI image"));
        } else {
            assert!(reparse_err.message.contains("relocated Ada loader payload"));
            let pin_err = derive_pins(&payload, pins.legacy_start).unwrap_err();
            assert!(pin_err.message().contains("not a source ROM"));
        }

        // Mutants inside the final NPDS image (checksum kept valid) must fail verify_payload
        let start = pins.legacy_start;
        let mutate_last = |logical: usize, data: &[u8]| -> Vec<u8> {
            let mut b = payload.clone();
            b[start + logical..start + logical + data.len()].copy_from_slice(data);
            fix_checksum(&mut b[start + plan.last_logical..start + plan.new_end]);
            b
        };
        let tail_end = pins.dest_tail + (plan.tail_copy.1 - plan.tail_copy.0);
        let prod_byte = fwsec.prod.0 + 0x40;
        let entry_orig = &plan.view[fwsec.entry.0..fwsec.entry.1];
        for mutant in [
            mutate_last(pins.dest_tail + 0x10, &[0x5A]),
            mutate_last(fwsec.entry_out.unwrap().0, entry_orig),
            mutate_last(tail_end + 4, &[0x00]),
            mutate_last(prod_byte, &[plan.view[prod_byte] ^ 1]),
            payload[..payload.len() - 512].to_vec(),
        ] {
            assert!(verify_payload(&bank, &mutant, Some(&pins)).is_err());
        }
    }
}

#[test]
fn ada_v2_laptop_fwsec_refusal_paths() {
    // 1. Missing/renamed FWSEC_PROD -> derive_pins records fwsec_refusal -> LaptopDoesNotFit
    let bank_no_prod = build_synthetic_ada_bank(&SyntheticAdaRelocOpts {
        laptop: true,
        rename_fwsec_prod: true,
        ..Default::default()
    });
    let pins = derive_pins(&bank_no_prod, 0x400).unwrap();
    assert!(pins.tail_area.is_none());
    assert!(pins
        .fwsec_refusal
        .as_deref()
        .unwrap()
        .contains("exactly one FWSEC_DBG and one FWSEC_PROD"));
    let plan_err = plan_for(&bank_no_prod, Some(&pins)).unwrap_err();
    assert!(matches!(plan_err, RelocationError::LaptopDoesNotFit(_)));
    let parser = TableRom::parse(bank_no_prod, "<lap no prod>", Family::Ada).unwrap();
    let v_err = relocate_v2(&parser).unwrap_err();
    assert_eq!(v_err.code, "RELOCATION_DOES_NOT_FIT");
    assert!(v_err.message.contains("FWSEC_DBG firmware slot"));

    // 2. FWSEC_APP (0x05) present -> refused
    let bank_app = build_synthetic_ada_bank(&SyntheticAdaRelocOpts {
        laptop: true,
        include_fwsec_app: true,
        ..Default::default()
    });
    let pins_app = derive_pins(&bank_app, 0x400).unwrap();
    assert!(pins_app.fwsec_refusal.as_deref().unwrap().contains("FIRMWARE_SEC_LIC"));
    let parser_app = TableRom::parse(bank_app, "<lap app>", Family::Ada).unwrap();
    let app_err = relocate_v2(&parser_app).unwrap_err();
    assert_eq!(app_err.code, "RELOCATION_DOES_NOT_FIT");
    assert!(app_err.message.contains("FIRMWARE_SEC_LIC"));

    // 3. Mismatched FWSEC_DBG / FWSEC_PROD sizes -> refused
    let bank_mismatch = build_synthetic_ada_bank(&SyntheticAdaRelocOpts {
        laptop: true,
        mismatch_fwsec_size: true,
        ..Default::default()
    });
    let pins_mm = derive_pins(&bank_mismatch, 0x400).unwrap();
    assert!(pins_mm.fwsec_refusal.as_deref().unwrap().contains("same-size v3 twin"));

    // 4. R_TAIL exceeds FWSEC_DBG slot capacity -> LaptopDoesNotFit
    let bank_huge = build_synthetic_ada_bank(&SyntheticAdaRelocOpts {
        laptop: true,
        extra_tail_bytes: 0x2000,
        ..Default::default()
    });
    let parser_huge = TableRom::parse(bank_huge, "<lap huge>", Family::Ada).unwrap();
    let huge_err = relocate_v2(&parser_huge).unwrap_err();
    assert_eq!(huge_err.code, "RELOCATION_DOES_NOT_FIT");
    assert!(huge_err.message.contains("R_TAIL does not fit the FWSEC_DBG slot"));
}

#[test]
fn ampere_relocated_v1_desktop_laptop_and_refusals() {
    // 1. Desktop (with EFI not marked last)
    let bank = build_synthetic_ampere_bank(0x2204, true, false);
    let parser = TableRom::parse(bank.clone(), "<amp desktop>", Family::Ampere).unwrap();
    let (payload, proof) = ampere_relocated::relocate(&parser).unwrap();
    let expected = [&bank[..0x200 + 0x800], &bank[0x200 + 0xA00..0x200 + 0x2C00]].concat();
    assert_eq!(payload, expected);
    assert_eq!(proof.gsp_bytes, 0x2A00);
    assert_eq!(proof.dropped.efi_bytes, 0x200);
    assert_eq!(proof.dropped.after_chain_bytes, 0x600);
    assert_eq!(proof.semantic_probes.as_ref().unwrap()["power_rows"], json!("equal"));

    // 2. EFI-less laptop
    let lap_bank = build_synthetic_ampere_bank(0x249D, false, false);
    let lap_parser = TableRom::parse(lap_bank.clone(), "<amp laptop>", Family::Ampere).unwrap();
    let (lap_payload, lap_proof) = ampere_relocated::relocate(&lap_parser).unwrap();
    assert_eq!(lap_payload, lap_bank[..0x200 + 0x2A00]);
    assert_eq!(lap_proof.dropped.efi_bytes, 0);
    assert_eq!(lap_proof.dropped.after_chain_bytes, 0x600);

    // 3. Chain where EFI is marked last stops host loader early -> RELOCATION_VERIFICATION_FAILED
    let early = build_synthetic_ampere_bank(0x2204, true, true);
    let early_parser = TableRom::parse(early, "<amp early>", Family::Ampere).unwrap();
    let err = ampere_relocated::relocate(&early_parser).unwrap_err();
    assert_eq!(err.code, "RELOCATION_VERIFICATION_FAILED");
    assert!(err.message.contains("chain is not legacy [+ EFI] + NPDS images"));

    // 4. Pointer reaching past logical view (including EXTRA_POINTER_FIELDS) -> refused
    for (tok_off, field_name) in [
        (0x0200 + 0x40, "P+0x40"),
        (0x0320 + 0x0D, "u+0xd"),
        (0x0340 + 0x58, "i+0x58"),
        (0x03C0 + 0x21, "B+0x21"),
    ] {
        let mut mutated = bank.clone();
        put_u32(&mut mutated, 0x200 + tok_off, 0x2A00);
        fix_checksum(&mut mutated[0x200..0x200 + 0x800]);
        let mp = TableRom::parse(mutated, "<amp ptr past>", Family::Ampere).unwrap();
        let perr = ampere_relocated::relocate(&mp).unwrap_err();
        assert_eq!(perr.code, "RELOCATION_VERIFICATION_FAILED");
        assert!(perr.message.contains(field_name), "{}", perr.message);
    }

    // 5. Receiver limit exceeded -> RELOCATION_DOES_NOT_FIT
    let limit_err = ampere_relocated::relocate_with_limit(&parser, 0x2800).unwrap_err();
    assert_eq!(limit_err.code, "RELOCATION_DOES_NOT_FIT");

    // 6. GA100 and non-Ampere families -> UNREVIEWED_RELOCATION_SOURCE
    let ga100 = build_synthetic_ampere_bank(0x20B0, true, false);
    let ga100_parser = TableRom::parse(ga100, "<ga100>", Family::Ampere).unwrap();
    assert_eq!(
        ampere_relocated::relocate(&ga100_parser).unwrap_err().code,
        "UNREVIEWED_RELOCATION_SOURCE"
    );
    let ada_bank = build_synthetic_ada_bank(&SyntheticAdaRelocOpts::default());
    let ada_parser = TableRom::parse(ada_bank, "<ada>", Family::Ada).unwrap();
    assert_eq!(
        ampere_relocated::relocate(&ada_parser).unwrap_err().code,
        "UNREVIEWED_RELOCATION_SOURCE"
    );
}

#[test]
fn turing_e0_end_v1_converts_idempotent_and_refuses_invalid() {
    assert_eq!(turing::REPRESENTATION, "turing-e0-end-v1");

    for with_efi in [true, false] {
        let bank = build_synthetic_turing_bank(with_efi, true, true);
        let parser = TableRom::parse(bank.clone(), "<turing>", Family::Turing).unwrap();
        assert_eq!(parser.chains()[0].last().unwrap().image_type, 0x70);

        let payload = turing::e0_end(&parser).unwrap();
        let last_e0 = &parser.chains()[0][parser.chains()[0].len() - 2];
        assert_eq!(payload.len(), last_e0.end);

        let reparsed = TableRom::parse(payload.clone(), "<turing e0>", Family::Turing).unwrap();
        assert!(reparsed.integrity_report().valid);
        assert_eq!(reparsed.chains().len(), 1);
        assert_eq!(reparsed.chains()[0].last().unwrap().image_type, 0xE0);
        assert!(reparsed.chains()[0].last().unwrap().last);
        assert_eq!(reparsed.power_rows().unwrap()[0].maximum_raw, 300_000);

        // Exactly the two last-image flag bytes changed (0x80 + 0x80 == 0 mod 256)
        let diffs: Vec<usize> = payload
            .iter()
            .enumerate()
            .filter_map(|(i, &b)| (b != bank[i]).then_some(i))
            .collect();
        assert_eq!(diffs, vec![last_e0.npds.unwrap() + 0x15, last_e0.start + 0x4A]);
        assert_eq!(payload[diffs[0]], 0x80);
        assert_eq!(payload[diffs[1]], 0x80);

        // Idempotent on a bank that already ends at E0
        assert_eq!(turing::e0_end(&reparsed).unwrap(), payload);
    }

    // Bank already ending at E0 with trailing bytes truncates cleanly at E0 end
    let no70 = build_synthetic_turing_bank(true, false, true);
    let no70_parser = TableRom::parse(no70.clone(), "<turing no70>", Family::Turing).unwrap();
    let e0_end_pos = no70_parser.chains()[0].last().unwrap().end;
    assert_eq!(turing::e0_end(&no70_parser).unwrap(), no70[..e0_end_pos]);

    // Refuses non-Turing family
    let amp = TableRom::parse(
        build_synthetic_ampere_bank(0x2204, true, false),
        "<amp>",
        Family::Ampere,
    )
    .unwrap();
    assert_eq!(turing::e0_end(&amp).unwrap_err().code, "UNREVIEWED_RELOCATION_SOURCE");

    // Refuses multi-chain Turing archive
    let single = build_synthetic_turing_bank(true, true, true);
    let mut dual = single.clone();
    dual.extend_from_slice(&single);
    let dual_parser = TableRom::parse(dual, "<turing dual>", Family::Turing).unwrap();
    assert_eq!(dual_parser.chains().len(), 2);
    assert_eq!(
        turing::e0_end(&dual_parser).unwrap_err().code,
        "UNREVIEWED_RELOCATION_SOURCE"
    );

    // Refuses missing NPDE, NPDE rev 0x200, NPDE len 0x0A, and unpadded tail
    let base = build_synthetic_turing_bank(true, true, true);
    let base_parser = TableRom::parse(base.clone(), "<turing base>", Family::Turing).unwrap();
    let last_e0 = base_parser.chains()[0][base_parser.chains()[0].len() - 2].clone();
    type TuringMutator = fn(&mut [u8], usize, usize);
    let cases: [(&str, TuringMutator); 4] = [
        ("no npde", |b, start, _| {
            b[start + 0x40..start + 0x44].copy_from_slice(b"XXXX")
        }),
        ("npde rev 0x200", |b, start, _| put_u16(b, start + 0x44, 0x0200)),
        ("npde len 0x0a", |b, start, _| put_u16(b, start + 0x46, 0x000A)),
        ("no padding", |b, _, end| b[end - 2] = 0x00),
    ];
    for (label, mutate) in cases {
        let mut m = base.clone();
        mutate(&mut m, last_e0.start, last_e0.end);
        fix_checksum(&mut m[last_e0.start..last_e0.end]);
        let mp = TableRom::parse(m, label, Family::Turing).unwrap();
        let err = turing::e0_end(&mp).unwrap_err();
        assert_eq!(err.code, "RELOCATION_VERIFICATION_FAILED", "{label}");
    }
}
