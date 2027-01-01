//! Integration tests for all 7 voltage field resolvers in `vbios_core::editor::registry::voltage`
//! and full `editor::api::edit()` round-trips across GB20x, Ada, Ampere, and Turing synthetic ROMs.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use vbios_core::editor::api::{edit, plan};
use vbios_core::editor::registry::common::{
    FIXED_SEMANTICS, FOLLOW_OV_SEMANTICS, FOLLOW_OV_VOLTAGE_SEMANTICS, REL_FLOOR_SEMANTICS, RUNTIME_OFFSETS_SEMANTICS,
    VMIN_FIXED_SEMANTICS, VMIN_SEMANTICS,
};
use vbios_core::editor::registry::{default_registry, voltage};
use vbios_core::editor::types::{Encoding, FieldBinding, FieldChanges};
use vbios_core::rom::blackwell::{
    HOOK_PARTIAL_BLOCKED, HOOK_PARTIAL_DIAGNOSTIC, HOOK_REMOVE_WAITS, HOOK_VFE_HEADER, RAIL_SELECTORS, VMIN_SELECTOR,
};
use vbios_core::rom::image::{backend, from_bytes, sha384_bytes, BiosImage};
use vbios_core::rom::structure::{vfe_free_slot, VFE_FREE_VARIABLE, VFE_HOOK_VARIABLE, VFE_UNCLAMPED};
use vbios_core::rom::tables::{
    ADA_CLOCK_HEADER, ADA_CLOCK_ROWS, ADA_RAIL_HEADER, ADA_VFE_PREFIX, AMPERE_RAIL_HEADERS, AMPERE_VFE_PREFIX,
    TURING_RAIL_HEADER, TURING_VFE_PREFIX, VFE_FUSE_VARIABLE,
};
use vbios_core::rom::vfe_layout;

fn put_u16(buf: &mut [u8], at: usize, val: u16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, val: u32) {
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

fn changes(v: Value) -> FieldChanges {
    v.as_object().expect("JSON object changes").clone()
}

const VOLTAGE_RESOLVERS: &[&str] = &[
    "voltage",
    "equation_roles",
    "rel_clamps",
    "evaluated_vmin",
    "rail_follow_ov",
    "runtime_voltage_offsets",
    "fixed_voltage",
];

fn resolve_all_voltage(image: &BiosImage) -> BTreeMap<String, FieldBinding> {
    let parser = backend(image, true).expect("parse backend");
    let out = default_registry().resolve(image, &parser).expect("resolve ok");
    let voltage_diags: Vec<&Value> = out
        .diagnostics
        .iter()
        .filter(|d| d["resolver"].as_str().is_some_and(|r| VOLTAGE_RESOLVERS.contains(&r)))
        .collect();
    assert!(
        voltage_diags.is_empty(),
        "unexpected voltage resolver diagnostics: {:?}",
        voltage_diags
    );
    out.bindings
}

fn resolve_all_voltage_with_diags(image: &BiosImage) -> (BTreeMap<String, FieldBinding>, Vec<Value>) {
    let parser = backend(image, true).expect("parse backend");
    let out = default_registry().resolve(image, &parser).expect("resolve ok");
    (out.bindings, out.diagnostics)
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

fn write_const_uv(buf: &mut [u8], at: usize, size: usize, var: u8, uv: f32) {
    write_vfe_quad(buf, at, size, var, 0xFFFF, [uv, uv, uv, 0.0, 0.0], 2);
}

// ---------------------------------------------------------------------------
// Synthetic GB20x builder supporting split/single rail, VMIN const/tree,
// dedicated/shared OV, clean/dirty free VFE tail, and full directory repair.
// ---------------------------------------------------------------------------

struct Gb20xOpts {
    device: u16,
    two_rails: bool,
    with_alt: bool,
    vmin_tree: bool,
    shared_ov: bool,
    dirty_tail: bool,
}

impl Default for Gb20xOpts {
    fn default() -> Self {
        Self {
            device: 0x2C02, // RTX 5080 (reviewed GB20x ID)
            two_rails: true,
            with_alt: true,
            vmin_tree: false,
            shared_ov: false,
            dirty_tail: false,
        }
    }
}

struct BuiltGb20x {
    blob: Vec<u8>,
    legacy_start: usize,
    legacy_size: usize,
    meta_start: usize,
    meta_size: usize,
    npds_start: usize,
    npds_size: usize,
    rail_offset: usize,
    eq_base: usize,
    eq_count: usize,
    main_dir_at: usize,
    main_objs: Vec<(u32, usize, usize)>,
    leg_dir_at: usize,
    leg_objs: Vec<(u32, usize, usize)>,
}

impl BuiltGb20x {
    fn new(opts: &Gb20xOpts) -> Self {
        let legacy_start = 0usize;
        let legacy_size = 0x2000usize;
        let efi_start = legacy_start + legacy_size;
        let efi_size = 0x0400usize;
        let meta_start = efi_start + efi_size;
        let meta_size = 0x1000usize;
        let npds_start = meta_start + meta_size;
        let npds_size = 0x14000usize;
        let total = npds_start + npds_size;
        let mut blob = vec![0u8; total];

        // Legacy PCIR
        let legacy_pcir = 0x0600usize;
        blob[legacy_start] = 0x55;
        blob[legacy_start + 1] = 0xAA;
        put_u16(&mut blob, legacy_start + 0x18, legacy_pcir as u16);
        blob[legacy_pcir..legacy_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, legacy_pcir + 4, 0x10DE);
        put_u16(&mut blob, legacy_pcir + 6, opts.device);
        put_u16(&mut blob, legacy_pcir + 10, 0x18);
        put_u16(&mut blob, legacy_pcir + 0x10, (legacy_size / 512) as u16);
        blob[legacy_pcir + 0x14] = 0x00;
        blob[legacy_pcir + 0x15] = 0x00;
        blob[0x0640..0x064E].copy_from_slice(b"98.02.2E.00.01");

        // BIT header ('P' size 0x138 for hook layout acceptance)
        let bit_at = 0x0700usize;
        let bit_p_data = 0x0800usize;
        let bit_p_size = 0x0138usize;
        blob[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
        blob[bit_at + 6] = 0x00;
        blob[bit_at + 7] = 0x01;
        blob[bit_at + 8] = 12;
        blob[bit_at + 9] = 6;
        blob[bit_at + 10] = 1;
        let bsum = blob[bit_at..bit_at + 11]
            .iter()
            .fold(0u8, |acc, &x| acc.wrapping_add(x));
        blob[bit_at + 11] = 0u8.wrapping_sub(bsum);
        blob[bit_at + 12] = b'P';
        blob[bit_at + 13] = 2;
        put_u16(&mut blob, bit_at + 14, bit_p_size as u16);
        put_u16(&mut blob, bit_at + 16, bit_p_data as u16);

        // Rail table at legacy + 0x0B00 (object 0x21 spans it exactly)
        let rail_count = if opts.two_rails { 2usize } else { 1usize };
        let rail_offset = 0x0B00usize;
        let rail_len = 5 + 65 * rail_count;
        blob[rail_offset..rail_offset + 5].copy_from_slice(&[0x30, 5, 0x41, rail_count as u8, 0]);
        put_u32(&mut blob, bit_p_data + 0x68, rail_offset as u32);

        for i in 0..rail_count {
            let r = rail_offset + 5 + 65 * i;
            blob[r] = 1;
            blob[r + 1] = (i + 1) as u8;
            put_u32(&mut blob, r + 0x19, if i == 0 { 800_000 } else { 780_000 });
            for &sel_off in &RAIL_SELECTORS {
                put_u16(&mut blob, r + sel_off, 0xFFFF);
            }
        }
        let r0 = rail_offset + 5;
        put_u16(&mut blob, r0 + 0x0D, 0); // NVVDD REL = eq 0
        if opts.with_alt {
            put_u16(&mut blob, r0 + 0x0F, 1); // NVVDD ALT = eq 1
        }
        put_u16(&mut blob, r0 + 0x11, 2); // NVVDD OV = eq 2
        put_u16(&mut blob, r0 + VMIN_SELECTOR, 3); // NVVDD VMIN = eq 3
        put_u16(&mut blob, r0 + 0x21, 4); // NVVDD INFO VMIN = eq 4

        if opts.two_rails {
            let r1 = rail_offset + 5 + 65;
            put_u16(&mut blob, r1 + 0x0D, 5); // MSVDD REL = eq 5
            if opts.with_alt {
                put_u16(&mut blob, r1 + 0x0F, 6); // MSVDD ALT = eq 6
            }
            put_u16(&mut blob, r1 + 0x11, 7); // MSVDD OV = eq 7
            put_u16(&mut blob, r1 + VMIN_SELECTOR, 8); // MSVDD VMIN = eq 8
            put_u16(&mut blob, r1 + 0x21, 9); // MSVDD INFO VMIN = eq 9
            if opts.shared_ov {
                put_u16(&mut blob, r1 + 0x15, 2); // share NVVDD OV eq 2 on MSVDD +0x15
            }
        }

        // EFI image
        blob[efi_start] = 0x55;
        blob[efi_start + 1] = 0xAA;
        put_u16(&mut blob, efi_start + 0x18, 0x40);
        let efi_pcir = efi_start + 0x40;
        blob[efi_pcir..efi_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, efi_pcir + 4, 0x10DE);
        put_u16(&mut blob, efi_pcir + 6, opts.device);
        put_u16(&mut blob, efi_pcir + 10, 0x18);
        put_u16(&mut blob, efi_pcir + 0x10, (efi_size / 512) as u16);
        blob[efi_pcir + 0x14] = 0x03;
        blob[efi_pcir + 0x15] = 0x00;
        fix_checksum(&mut blob[efi_start..efi_start + efi_size]);

        // Signed metadata image (0xE0)
        blob[meta_start] = 0x55;
        blob[meta_start + 1] = 0xAA;
        let meta_pcir_rel = 0x0800usize;
        put_u16(&mut blob, meta_start + 0x18, meta_pcir_rel as u16);
        let meta_pcir = meta_start + meta_pcir_rel;
        blob[meta_pcir..meta_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, meta_pcir + 4, 0x10DE);
        put_u16(&mut blob, meta_pcir + 6, opts.device);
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
        put_u16(&mut blob, npds_pcir + 6, opts.device);
        put_u16(&mut blob, npds_pcir + 10, 0x18);
        put_u16(&mut blob, npds_pcir + 0x10, (npds_size / 512) as u16);
        blob[npds_pcir + 0x14] = 0xE0;
        blob[npds_pcir + 0x15] = 0x80;

        let virt = |abs: usize| -> u32 { (abs - legacy_start - efi_size) as u32 };

        // Object 0x14: VFE table at npds + 0x0400 (255 vars * 29 + 2048 eqs * 25 = 58609 bytes -> size 0xF000)
        let vfe_offset = npds_start + 0x0400;
        put_u32(&mut blob, bit_p_data + 0x20, virt(vfe_offset));
        blob[vfe_offset..vfe_offset + 6].copy_from_slice(&HOOK_VFE_HEADER.0);
        blob[vfe_offset + 6] = 0;
        blob[vfe_offset + 7..vfe_offset + 14].copy_from_slice(&HOOK_VFE_HEADER.1);
        let eq_count = (blob[vfe_offset + 5] as usize) | ((blob[vfe_offset + 10] as usize) << 8);

        let var_base = vfe_offset + 14;
        // Variables 0..10 used (0 = type 3 temp, 4 = stock hook template, others non-zero type 1)
        for i in 0..10usize {
            let v = var_base + 29 * i;
            if i == 4 {
                blob[v..v + 29].copy_from_slice(&VFE_HOOK_VARIABLE);
            } else {
                blob[v] = if i == 0 { 3 } else { 1 };
            }
        }
        // Variables 10..255 unused tail
        for i in 10..255usize {
            let v = var_base + 29 * i;
            blob[v..v + 29].copy_from_slice(&VFE_FREE_VARIABLE);
        }
        if opts.dirty_tail {
            // Leftover non-zero tail bytes in first unused variable (type stays 0)
            blob[var_base + 29 * 10 + 12] = 0xAA;
        }

        let eq_base = var_base + 29 * 255;
        let free_eq = vfe_free_slot(25);
        for i in 0..eq_count {
            blob[eq_base + 25 * i..eq_base + 25 * i + 25].copy_from_slice(&free_eq);
        }

        // Equation 0: NVVDD REL (type 1, clamp 900..1100 mV, const 1050 mV)
        write_vfe_quad(
            &mut blob,
            eq_base,
            25,
            0,
            0xFFFF,
            [900_000.0, 1_100_000.0, 1_050_000.0, 0.0, 0.0],
            2,
        );
        // Equation 1: NVVDD ALT (1120 mV)
        write_const_uv(&mut blob, eq_base + 25, 25, 0, 1_120_000.0);
        // Equation 2: NVVDD OV (1200 mV)
        write_const_uv(&mut blob, eq_base + 25 * 2, 25, 0, 1_200_000.0);
        // Equation 4: NVVDD INFO VMIN (900 mV)
        write_const_uv(&mut blob, eq_base + 25 * 4, 25, 0, 900_000.0);
        // Equation 5: MSVDD REL (900..1100 mV)
        write_vfe_quad(
            &mut blob,
            eq_base + 25 * 5,
            25,
            0,
            0xFFFF,
            [900_000.0, 1_100_000.0, 1_050_000.0, 0.0, 0.0],
            2,
        );
        // Equation 6: MSVDD ALT (1120 mV)
        write_const_uv(&mut blob, eq_base + 25 * 6, 25, 0, 1_120_000.0);
        // Equation 7: MSVDD OV (1200 mV)
        write_const_uv(&mut blob, eq_base + 25 * 7, 25, 0, 1_200_000.0);
        // Equation 8: MSVDD VMIN (800 mV constant)
        write_const_uv(&mut blob, eq_base + 25 * 8, 25, 0, 800_000.0);
        // Equation 9: MSVDD INFO VMIN (900 mV)
        write_const_uv(&mut blob, eq_base + 25 * 9, 25, 0, 900_000.0);

        if opts.vmin_tree {
            // Equation 3: min/max tree root linking leaf eq 10 (630 mV) & eq 11 (680 mV)
            let at = eq_base + 25 * 3;
            blob[at] = 2; // min/max
            blob[at + 1] = 0xFF;
            blob[at + 2] = 0xFF;
            blob[at + 3..at + 11].copy_from_slice(&VFE_UNCLAMPED);
            blob[at + 11] = 10;
            blob[at + 12] = 11;
            blob[at + 13] = 1; // max
            blob[at + 15] = 0;
            blob[at + 16] = 0;
            blob[at + 23] = 2;
            blob[at + 24] = 0xFF;
            write_const_uv(&mut blob, eq_base + 25 * 10, 25, 0, 630_000.0);
            write_const_uv(&mut blob, eq_base + 25 * 11, 25, 0, 680_000.0);
        } else {
            // Equation 3: NVVDD VMIN constant 800 mV
            write_const_uv(&mut blob, eq_base + 25 * 3, 25, 0, 800_000.0);
        }

        // Main object directory at meta + 0x0300
        let main_dir_at = meta_start + 0x0300;
        let main_objs = vec![
            (0xFB, meta_start + 0x0780, 0x80),
            (0xBE, meta_pcir, 0x80),
            (0x14, vfe_offset, 0xF000),
        ];
        let main_data_base = main_dir_at + 16 + main_objs.len() * 60;
        put_u32(&mut blob, main_dir_at, 3);
        put_u32(&mut blob, main_dir_at + 4, 16);
        put_u32(&mut blob, main_dir_at + 8, main_objs.len() as u32);
        put_u32(&mut blob, main_dir_at + 12, u32::from(opts.device));
        for (i, &(oid, data, size)) in main_objs.iter().enumerate() {
            let h = main_dir_at + 16 + i * 60;
            put_u32(&mut blob, h, oid);
            put_u32(&mut blob, h + 4, (data - main_data_base) as u32);
            put_u32(&mut blob, h + 8, size as u32);
        }

        // Legacy object directory at legacy + 0x0300 (objects 0xFA, 0xBD, 0x21 exact rail table, 0x35 enclosing)
        let leg_dir_at = legacy_start + 0x0300;
        let leg_objs = vec![
            (0xFA, legacy_start + 0x0580, 0x80),
            (0xBD, legacy_pcir, 0x80),
            (0x21, rail_offset, rail_len),
            (0x35, rail_offset, 0x200),
        ];
        let leg_data_base = leg_dir_at + 16 + leg_objs.len() * 60;
        put_u32(&mut blob, leg_dir_at, 3);
        put_u32(&mut blob, leg_dir_at + 4, 16);
        put_u32(&mut blob, leg_dir_at + 8, leg_objs.len() as u32);
        put_u32(&mut blob, leg_dir_at + 12, u32::from(opts.device));
        for (i, &(oid, data, size)) in leg_objs.iter().enumerate() {
            let h = leg_dir_at + 16 + i * 60;
            put_u32(&mut blob, h, oid);
            put_u32(&mut blob, h + 4, (data - leg_data_base) as u32);
            put_u32(&mut blob, h + 8, size as u32);
        }

        let mut built = Self {
            blob,
            legacy_start,
            legacy_size,
            meta_start,
            meta_size,
            npds_start,
            npds_size,
            rail_offset,
            eq_base,
            eq_count,
            main_dir_at,
            main_objs,
            leg_dir_at,
            leg_objs,
        };
        built.repair();
        built
    }

    fn repair(&mut self) {
        let main_base = self.main_dir_at + 16 + self.main_objs.len() * 60;
        for (i, &(_, data, size)) in self.main_objs.iter().enumerate() {
            let h = sha384_bytes(&self.blob[data..data + size]);
            let hash_off = self.main_dir_at + 16 + i * 60 + 12;
            self.blob[hash_off..hash_off + 48].copy_from_slice(&h);
        }
        let main_dir_hash = sha384_bytes(&self.blob[self.main_dir_at..main_base]);
        self.blob[self.meta_start + 0x209..self.meta_start + 0x209 + 48].copy_from_slice(&main_dir_hash);

        let leg_base = self.leg_dir_at + 16 + self.leg_objs.len() * 60;
        for (i, &(_, data, size)) in self.leg_objs.iter().enumerate() {
            let h = sha384_bytes(&self.blob[data..data + size]);
            let hash_off = self.leg_dir_at + 16 + i * 60 + 12;
            self.blob[hash_off..hash_off + 48].copy_from_slice(&h);
        }
        let leg_dir_hash = sha384_bytes(&self.blob[self.leg_dir_at..leg_base]);
        self.blob[self.legacy_start + 0x209..self.legacy_start + 0x209 + 48].copy_from_slice(&leg_dir_hash);

        let ls = self.legacy_start;
        let le = ls + self.legacy_size;
        fix_checksum(&mut self.blob[ls..le]);
        let ms = self.meta_start;
        let me = ms + self.meta_size;
        fix_checksum(&mut self.blob[ms..me]);
        let ns = self.npds_start;
        let ne = ns + self.npds_size;
        fix_checksum(&mut self.blob[ns..ne]);
    }

    fn image(&self) -> BiosImage {
        from_bytes(&self.blob, "synthetic-gb20x.bin")
    }
}

// ---------------------------------------------------------------------------
// Synthetic Ada / Ampere / Turing multi-chain table ROM builders
// ---------------------------------------------------------------------------

fn build_pcir_image(size: usize, device: u16, image_type: u8, last: bool) -> Vec<u8> {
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

fn build_npds_image(size: usize, device: u16, image_type: u8, last: bool) -> Vec<u8> {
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
    img[size - 16..size - 1].fill(0xFF);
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

enum AdaVminMode {
    Pinned,
    PerChip,
    Clone,
}

fn build_synthetic_ada(temp_derated_rel: bool, vmin_mode: AdaVminMode, copies: usize) -> BiosImage {
    let legacy_size = 0x2000usize;
    let efi_size = 0x0800usize;
    let data_size = 0x4000usize;
    let device = 0x2684u16; // Ada

    let mut legacy = build_pcir_image(legacy_size, device, 0, false);
    let mut efi = build_pcir_image(efi_size, device, 3, true);
    fix_checksum(&mut efi);
    let mut data = build_npds_image(data_size, device, 0xE0, true);
    legacy[0x80..0x8E].copy_from_slice(b"95.02.3C.00.01");

    let p_data = 0x0200u16;
    let c_data = 0x0380u16;
    install_bit(&mut legacy, &[(b'P', 2, 0x100, p_data), (b'C', 2, 0x30, c_data)]);

    // Rail table at legacy + 0x0500
    let rail_log = 0x0500usize;
    put_u32(&mut legacy, p_data as usize + 0x68, rail_log as u32);
    legacy[rail_log..rail_log + 5].copy_from_slice(&ADA_RAIL_HEADER);
    let row = rail_log + 5;
    legacy[row..row + 0x1F].fill(0xFF);
    put_u32(&mut legacy, row, 800_000);
    legacy[row + 4] = 0; // REL = 0
    legacy[row + 5] = 1; // ALT = 1
    legacy[row + 6] = 3; // OV = 3
    legacy[row + 7] = 4; // evaluated VMIN = 4
    legacy[row + 11] = 2; // INFO VMIN = 2 (OV - 1)

    // VFE table in data at data + 0x0200 (logical = legacy_size + 0x0200)
    let vfe_rel = 0x0200usize;
    put_u32(&mut legacy, p_data as usize + 0x20, (legacy_size + vfe_rel) as u32);
    data[vfe_rel..vfe_rel + 5].copy_from_slice(&ADA_VFE_PREFIX);
    let eq_count = 16usize;
    data[vfe_rel + 5] = eq_count as u8;
    data[vfe_rel + 10] = 0;

    let var_base = vfe_rel + 11;
    // Var 0: type 3 sensed temperature
    data[var_base] = 3;
    data[var_base + 9] = 0;
    // Var 1: type 4 fuse variable with range 0.0..10.0 (for per-chip VMIN)
    let v1 = var_base + 25;
    data[v1] = VFE_FUSE_VARIABLE;
    put_f32(&mut data, v1 + 1, 0.0);
    put_f32(&mut data, v1 + 5, 10.0);

    let eq_base = var_base + 25 * 50;
    let free_eq = vfe_free_slot(25);
    for i in 0..eq_count {
        data[eq_base + 25 * i..eq_base + 25 * i + 25].copy_from_slice(&free_eq);
    }

    if temp_derated_rel {
        // Temperature-derated REL: 1_500_000 - 4000 * T, clamped to 1040..1100 mV
        write_vfe_quad(
            &mut data,
            eq_base,
            25,
            0,
            0xFFFF,
            [1_040_000.0, 1_100_000.0, 1_500_000.0, -4_000.0, 0.0],
            2,
        );
        // Temperature-derated ALT: 1_520_000 - 4000 * T, clamped to 1060..1120 mV
        write_vfe_quad(
            &mut data,
            eq_base + 25,
            25,
            0,
            0xFFFF,
            [1_060_000.0, 1_120_000.0, 1_520_000.0, -4_000.0, 0.0],
            2,
        );
    } else {
        // Constant REL = 1050 mV, ALT = 1080 mV
        write_const_uv(&mut data, eq_base, 25, 0, 1_050_000.0);
        write_const_uv(&mut data, eq_base + 25, 25, 0, 1_080_000.0);
    }
    // INFO VMIN = eq 2 (900 mV), OV = eq 3 (1200 mV)
    write_const_uv(&mut data, eq_base + 25 * 2, 25, 0, 900_000.0);
    write_const_uv(&mut data, eq_base + 25 * 3, 25, 0, 1_200_000.0);

    match vmin_mode {
        AdaVminMode::Pinned => {
            // Eq 4 pins 680 mV, chained to eq 5 (+50 mV constant)
            write_vfe_quad(
                &mut data,
                eq_base + 25 * 4,
                25,
                0,
                5,
                [680_000.0, 680_000.0, 680_000.0, 0.0, 0.0],
                2,
            );
            write_const_uv(&mut data, eq_base + 25 * 5, 25, 0, 50_000.0);
        }
        AdaVminMode::PerChip => {
            // Eq 4: quadratic on fuse var 1 (range 0..10): 600_000 + 10_000 * x -> span 600..700 mV, next -> eq 5 (+50 mV)
            write_vfe_quad(
                &mut data,
                eq_base + 25 * 4,
                25,
                1,
                5,
                [600_000.0, 700_000.0, 600_000.0, 10_000.0, 0.0],
                2,
            );
            write_const_uv(&mut data, eq_base + 25 * 5, 25, 0, 50_000.0);
        }
        AdaVminMode::Clone => {
            // Eq 4 pins 811 mV, chained to eq 5 (+20 mV)
            write_vfe_quad(
                &mut data,
                eq_base + 25 * 4,
                25,
                0,
                5,
                [811_000.0, 811_000.0, 811_000.0, 0.0, 0.0],
                2,
            );
            write_const_uv(&mut data, eq_base + 25 * 5, 25, 0, 20_000.0);
            // Eq 6: 15 mV constant linking eq 4 (the 95.02.3C memory-clock floor referrer!)
            write_vfe_quad(
                &mut data,
                eq_base + 25 * 6,
                25,
                0,
                4,
                [15_000.0, 15_000.0, 15_000.0, 0.0, 0.0],
                2,
            );
            // Clock domain table (C+0x08) + next-table boundary (C+0x20) + clock programming table (C+0x0C)
            let clk_dom_rel = 0x1000usize;
            put_u32(&mut legacy, c_data as usize + 0x08, (legacy_size + clk_dom_rel) as u32);
            data[clk_dom_rel..clk_dom_rel + 9].copy_from_slice(&ADA_CLOCK_HEADER);
            let clk_hs = 0x0Dusize;
            let clk_es = 0x0Fusize;
            let clk_stride = clk_es + 3;
            for (i, &(name, usage, ordering, rail)) in ADA_CLOCK_ROWS.iter().enumerate() {
                let r = clk_dom_rel + clk_hs + i * clk_stride;
                data[r] = usage;
                let (first, last) = if name == "DRAM" { (0u8, 3u8) } else { (0xFFu8, 0xFFu8) };
                data[r + 1] = first;
                data[r + 2] = last;
                put_u16(&mut data, r + 3, (-500i16) as u16);
                put_u16(&mut data, r + 5, 1000u16);
                data[r + 7] = ordering;
                data[r + 8] = 0;
                data[r + 9] = 0xFF;
                data[r + 10] = 0xFF;
                data[r + clk_es] = rail;
                if usage == 1 && rail == 1 {
                    data[r + clk_es + 1] = first;
                    data[r + clk_es + 2] = last;
                }
            }
            let next_c = clk_dom_rel + clk_hs + ADA_CLOCK_ROWS.len() * clk_stride;
            put_u32(&mut legacy, c_data as usize + 0x20, (legacy_size + next_c) as u32);

            let prog_rel = 0x1400usize;
            put_u32(&mut legacy, c_data as usize + 0x0C, (legacy_size + prog_rel) as u32);
            // v0x40, header_size=8, entry_size=15, count=4, c1=0, s1=0, c2=0, s2=0
            data[prog_rel..prog_rel + 8].copy_from_slice(&[0x40, 8, 15, 4, 0, 0, 0, 0]);
            let entries: [(u8, u16, u16); 4] = [
                (0x03, 405, 7),   // idle 405 MHz -> own eq 7
                (0x03, 810, 6),   // 810 MHz -> referrer eq 6
                (0x13, 5001, 6),  // 5001 MHz (moved bit 0x10) -> referrer eq 6
                (0x13, 10501, 6), // top 10501 MHz (moved bit 0x10) -> referrer eq 6
            ];
            for (i, &(flags, mhz, vfe_idx)) in entries.iter().enumerate() {
                let e = prog_rel + 8 + i * 15;
                data[e] = flags;
                put_u16(&mut data, e + 1, mhz);
                data[e + 3] = (vfe_idx & 0xFF) as u8;
                data[e + 13] = (vfe_idx >> 8) as u8;
            }
            // Eq 7: idle memory clock own equation (so eq 8 is the first free slot)
            write_const_uv(&mut data, eq_base + 25 * 7, 25, 0, 750_000.0);
        }
    }

    fix_checksum(&mut legacy);
    fix_checksum(&mut data);

    let mut chain = Vec::new();
    chain.extend_from_slice(&legacy);
    chain.extend_from_slice(&efi);
    chain.extend_from_slice(&data);

    let mut full = Vec::with_capacity(chain.len() * copies);
    for _ in 0..copies {
        full.extend_from_slice(&chain);
    }
    from_bytes(&full, "synthetic-ada.rom")
}

fn build_synthetic_ampere(two_rails: bool, compare_vmin_tree: bool, pad_legacy: bool) -> BiosImage {
    let legacy_size = 0x2000usize;
    let data_size = 0x4000usize;
    let device = if two_rails { 0x2206u16 } else { 0x2486u16 }; // GA102 3080 / GA104 3060 Ti

    let mut legacy = build_pcir_image(legacy_size, device, 0, true);
    if !pad_legacy {
        legacy[legacy_size - 5] = 0x42;
    }
    let mut data = build_npds_image(data_size, device, 0xE0, true);
    legacy[0x80..0x8E].copy_from_slice(b"94.02.42.00.01");

    let p_data = 0x0200u16;
    install_bit(&mut legacy, &[(b'P', 2, 0x100, p_data)]);

    let rail_log = 0x0500usize;
    put_u32(&mut legacy, p_data as usize + 0x68, rail_log as u32);
    let header = if two_rails {
        AMPERE_RAIL_HEADERS[1].0
    } else {
        AMPERE_RAIL_HEADERS[0].0
    };
    legacy[rail_log..rail_log + 5].copy_from_slice(&header);

    // Rail 0 (NVVDD)
    let r0 = rail_log + 5;
    legacy[r0..r0 + 0x11].fill(0xFF);
    put_u32(&mut legacy, r0, 750_000);
    legacy[r0 + 4] = 0; // REL = 0
    legacy[r0 + 5] = 1; // ALT = 1
    legacy[r0 + 6] = 3; // OV = 3
    legacy[r0 + 7] = 4; // evaluated VMIN = 4
    legacy[r0 + 11] = 2; // INFO VMIN = 2 (OV - 1)

    if two_rails {
        let r1 = rail_log + 5 + 0x11;
        legacy[r1..r1 + 0x11].fill(0xFF);
        put_u32(&mut legacy, r1, 750_000);
        legacy[r1 + 4] = 5; // MSVDD REL = 5
        legacy[r1 + 5] = 0xFF; // MSVDD ALT absent
        legacy[r1 + 6] = 7; // MSVDD OV = 7
        legacy[r1 + 7] = 8; // MSVDD VMIN = 8
        legacy[r1 + 11] = 6; // MSVDD INFO VMIN = 6 (OV - 1)
    }

    let vfe_rel = 0x0200usize;
    put_u32(&mut legacy, p_data as usize + 0x20, (legacy_size + vfe_rel) as u32);
    data[vfe_rel..vfe_rel + 5].copy_from_slice(&AMPERE_VFE_PREFIX);
    let eq_count = 16usize;
    data[vfe_rel + 5] = eq_count as u8;
    let var_base = vfe_rel + 9;
    data[var_base] = 3;
    let eq_base = var_base + 25 * 50;
    let free_eq = vfe_free_slot(24);
    for i in 0..eq_count {
        data[eq_base + 24 * i..eq_base + 24 * i + 24].copy_from_slice(&free_eq);
    }

    write_const_uv(&mut data, eq_base, 24, 0, 1_050_000.0); // NVVDD REL
    write_const_uv(&mut data, eq_base + 24, 24, 0, 1_080_000.0); // NVVDD ALT
    write_const_uv(&mut data, eq_base + 24 * 2, 24, 0, 850_000.0); // NVVDD INFO VMIN
    write_const_uv(&mut data, eq_base + 24 * 3, 24, 0, 1_100_000.0); // NVVDD OV

    if compare_vmin_tree {
        // Eq 4: unclamped compare root (type 3) selecting eq 9 (600 mV) or eq 10 (660 mV)
        let at = eq_base + 24 * 4;
        data[at] = 3;
        data[at + 1] = 0;
        data[at + 2] = 0xFF;
        data[at + 3..at + 11].copy_from_slice(&VFE_UNCLAMPED);
        put_f32(&mut data, at + 11, 50.0);
        data[at + 15] = 9;
        data[at + 16] = 10;
        data[at + 17] = 1;
        data[at + 23] = 2;
        write_const_uv(&mut data, eq_base + 24 * 9, 24, 0, 600_000.0);
        write_const_uv(&mut data, eq_base + 24 * 10, 24, 0, 660_000.0);
    } else {
        write_const_uv(&mut data, eq_base + 24 * 4, 24, 0, 700_000.0);
    }

    if two_rails {
        write_const_uv(&mut data, eq_base + 24 * 5, 24, 0, 1_050_000.0);
        write_const_uv(&mut data, eq_base + 24 * 6, 24, 0, 850_000.0);
        write_const_uv(&mut data, eq_base + 24 * 7, 24, 0, 1_100_000.0);
        write_const_uv(&mut data, eq_base + 24 * 8, 24, 0, 700_000.0);
    }

    fix_checksum(&mut legacy);
    fix_checksum(&mut data);

    let mut full = Vec::new();
    full.extend_from_slice(&legacy);
    full.extend_from_slice(&data);
    from_bytes(&full, "synthetic-ampere.rom")
}

fn build_synthetic_turing(follow_ov_xoc: bool) -> BiosImage {
    let legacy_size = 0x2000usize;
    let data_size = 0x4000usize;
    let device = 0x1E07u16; // TU102 RTX 2080 Ti

    let mut legacy = build_pcir_image(legacy_size, device, 0, true);
    let mut data = build_npds_image(data_size, device, 0xE0, true);
    legacy[0x80..0x8E].copy_from_slice(b"90.02.17.00.01");

    let p_data = 0x0200u16;
    install_bit(&mut legacy, &[(b'P', 2, 0x100, p_data)]);

    let rail_log = 0x0500usize;
    put_u32(&mut legacy, p_data as usize + 0x68, rail_log as u32);
    legacy[rail_log..rail_log + 5].copy_from_slice(&TURING_RAIL_HEADER);
    let row = rail_log + 5;
    legacy[row..row + 0x0E].fill(0xFF);
    put_u32(&mut legacy, row, 750_000); // boot voltage 750 mV
    legacy[row + 4] = if follow_ov_xoc { 3 } else { 0 }; // REL
    legacy[row + 5] = if follow_ov_xoc { 3 } else { 1 }; // ALT
    legacy[row + 6] = 3; // OV = 3
    legacy[row + 8] = 2; // BOOT = OV - 1 = 2
    legacy[row + 9] = 4; // VMIN = OV + 1 = 4
    legacy[row + 10] = 0xFF; // margin absent

    let vfe_rel = 0x0200usize;
    put_u32(&mut legacy, p_data as usize + 0x20, (legacy_size + vfe_rel) as u32);
    data[vfe_rel..vfe_rel + 5].copy_from_slice(&TURING_VFE_PREFIX);
    let eq_count = 12usize;
    data[vfe_rel + 5] = eq_count as u8;
    let var_base = vfe_rel + 9;
    data[var_base] = 3;
    let eq_base = var_base + 25 * 20;
    let free_eq = vfe_free_slot(24);
    for i in 0..eq_count {
        data[eq_base + 24 * i..eq_base + 24 * i + 24].copy_from_slice(&free_eq);
    }

    write_const_uv(&mut data, eq_base, 24, 0, 1_068_750.0); // REL
    write_const_uv(&mut data, eq_base + 24, 24, 0, 1_093_750.0); // ALT
                                                                 // Eq 2: boot voltage (fixed-point type 4)
    data[eq_base + 24 * 2] = 4;
    data[eq_base + 24 * 2 + 2] = 0xFF;
    write_const_uv(&mut data, eq_base + 24 * 3, 24, 0, 1_125_000.0); // OV
                                                                     // Eq 4: VMIN 680 mV chained to eq 5 (+50 mV) -> max evaluated VMIN = 730 mV (< 750 mV boot)
    write_vfe_quad(
        &mut data,
        eq_base + 24 * 4,
        24,
        0,
        5,
        [680_000.0, 680_000.0, 680_000.0, 0.0, 0.0],
        2,
    );
    write_const_uv(&mut data, eq_base + 24 * 5, 24, 0, 50_000.0);

    fix_checksum(&mut legacy);
    fix_checksum(&mut data);

    let mut full = Vec::new();
    full.extend_from_slice(&legacy);
    full.extend_from_slice(&data);
    from_bytes(&full, "synthetic-turing.rom")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn gb20x_voltage_roles_rel_clamps_and_joint_edit() {
    let built = BuiltGb20x::new(&Gb20xOpts::default());
    let img = built.image();
    let parser = backend(&img, true).unwrap();
    let fields = resolve_all_voltage(&img);

    // Aliases from `voltage`
    let alias = &fields["nvvdd_rel_max_mv"];
    assert_eq!(alias.descriptor.alias_of.as_deref(), Some("nvvdd_rel_equation_max_mv"));
    assert_eq!(alias.descriptor.extra.get("ui_visible"), Some(&json!(false)));
    assert_eq!(alias.descriptor.extra.get("equation_coefficients"), Some(&Value::Null));
    assert!(alias.descriptor.capability.runtime.offset.is_some());
    assert!(alias.descriptor.editable);
    assert_eq!(alias.descriptor.experimental, None);

    // Role ceilings, floors, selectors, boot voltages
    assert_eq!(
        fields["nvvdd_rel_equation_max_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-clamp")
    );
    assert_eq!(
        fields["nvvdd_rel_equation_min_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-clamp")
    );
    assert_eq!(
        fields["nvvdd_rel_equation_min_mv"].descriptor.value_semantics,
        REL_FLOOR_SEMANTICS
    );
    assert_eq!(fields["nvvdd_rel_equation_min_mv"].descriptor.experimental, None); // hardware-tested on GB20x
    assert_eq!(
        fields["msvdd_rel_equation_min_mv"].descriptor.ordering_group.as_deref(),
        Some("msvdd-rel-clamp")
    );
    assert!(!fields["nvvdd_vmin_equation_max_mv"].descriptor.editable);
    assert_eq!(fields["nvvdd_boot_voltage_uv"].descriptor.current, Some(json!(800_000)));
    assert_eq!(fields["msvdd_boot_voltage_uv"].descriptor.current, Some(json!(780_000)));

    // `rel_clamps` returns the 4 clamp fields only
    let clamps = voltage::rel_clamps(&img, &parser).unwrap();
    let clamp_keys: Vec<&str> = clamps.iter().map(|b| b.descriptor.key.as_str()).collect();
    assert_eq!(
        clamp_keys,
        vec![
            "nvvdd_rel_equation_max_mv",
            "nvvdd_rel_equation_min_mv",
            "msvdd_rel_equation_max_mv",
            "msvdd_rel_equation_min_mv",
        ]
    );

    // Valid joint edit of REL floor + ceiling (also raising ALT so REL <= ALT)
    let edited = edit(
        &img,
        &changes(json!({
            "nvvdd_rel_equation_min_mv": 1050,
            "nvvdd_rel_equation_max_mv": 1120,
            "msvdd_rel_equation_min_mv": 1050,
            "msvdd_rel_equation_max_mv": 1120,
        })),
        false,
    )
    .expect("joint REL clamp edit succeeds");
    let after = resolve_all_voltage(&edited.image);
    assert_eq!(
        after["nvvdd_rel_equation_min_mv"].descriptor.current,
        Some(json!(1050.0))
    );
    assert_eq!(
        after["nvvdd_rel_equation_max_mv"].descriptor.current,
        Some(json!(1120.0))
    );
    assert_eq!(after["nvvdd_rel_max_mv"].descriptor.current, Some(json!(1120.0)));

    // Invalid joint edit (min > max) refused
    let err = plan(
        &img,
        &changes(json!({
            "nvvdd_rel_equation_min_mv": 1110,
            "nvvdd_rel_equation_max_mv": 1080,
        })),
    )
    .expect_err("min > max must fail");
    assert_eq!(err.code, "OUT_OF_BOUNDS");

    // Single-rail GB20x includes SINGLE_RAIL_EVIDENCE and omits MSVDD from voltage resolvers
    // (the full registry emits only the read-only unknown_fields placeholder for msvdd_rel_max_mv).
    let single = BuiltGb20x::new(&Gb20xOpts {
        device: 0x2BB1,
        two_rails: false,
        with_alt: false,
        ..Default::default()
    });
    let single_img = single.image();
    let single_parser = backend(&single_img, true).unwrap();
    let single_voltage = voltage::voltage(&single_img, &single_parser).unwrap();
    assert!(!single_voltage.iter().any(|b| b.descriptor.key == "msvdd_rel_max_mv"));
    let sfields = resolve_all_voltage(&single_img);
    assert!(!sfields.contains_key("msvdd_rel_equation_max_mv"));
    assert_eq!(sfields["msvdd_rel_max_mv"].descriptor.current, None);
    assert!(!sfields["msvdd_rel_max_mv"].descriptor.editable);
    assert!(sfields["nvvdd_rel_max_mv"]
        .descriptor
        .evidence
        .iter()
        .any(|e| e["source"] == "reviewed single-rail Blackwell table layout"));
}

#[test]
fn gb20x_vmin_constant_and_tree_pin_restore_roundtrip() {
    // Constant VMIN on NVVDD (hardware-tested) and MSVDD (experimental)
    let const_rom = BuiltGb20x::new(&Gb20xOpts::default()).image();
    let fields = resolve_all_voltage(&const_rom);
    assert_eq!(fields["nvvdd_vmin_mv"].descriptor.value_semantics, VMIN_SEMANTICS);
    assert_eq!(fields["nvvdd_vmin_mv"].descriptor.experimental, None);
    assert_eq!(fields["msvdd_vmin_mv"].descriptor.experimental, Some(true));
    assert_eq!(fields["nvvdd_vmin_mv"].offsets.len(), 3);

    let edited = edit(&const_rom, &changes(json!({"nvvdd_vmin_mv": 825})), false).unwrap();
    let after = resolve_all_voltage(&edited.image);
    assert_eq!(after["nvvdd_vmin_mv"].descriptor.current, Some(json!(825.0)));

    // Min/max VMIN tree root -> pin -> restore to exact stock bytes via nvvdd_vmin_fixed=0
    let tree_rom = BuiltGb20x::new(&Gb20xOpts {
        vmin_tree: true,
        ..Default::default()
    })
    .image();
    let tfields = resolve_all_voltage(&tree_rom);
    assert_eq!(tfields["nvvdd_vmin_mv"].descriptor.current, None);
    assert_eq!(tfields["nvvdd_vmin_mv"].descriptor.experimental, Some(true));
    assert_eq!(
        tfields["nvvdd_vmin_mv"].descriptor.extra["vmin_tree"]["state"],
        json!("stock")
    );
    assert_eq!(
        tfields["nvvdd_vmin_mv"].descriptor.extra["vmin_tree"]["stock_clamp_mv"],
        Value::Null
    );
    assert_eq!(
        tfields["nvvdd_vmin_fixed"].descriptor.value_semantics,
        VMIN_FIXED_SEMANTICS
    );
    assert_eq!(tfields["nvvdd_vmin_fixed"].descriptor.current, Some(json!(0)));
    assert!(!tfields["nvvdd_vmin_fixed"].descriptor.editable);

    let pinned = edit(&tree_rom, &changes(json!({"nvvdd_vmin_mv": 650})), false).unwrap();
    let pfields = resolve_all_voltage(&pinned.image);
    assert_eq!(pfields["nvvdd_vmin_mv"].descriptor.current, Some(json!(650.0)));
    assert_eq!(
        pfields["nvvdd_vmin_mv"].descriptor.extra["vmin_tree"]["state"],
        json!("pinned")
    );
    assert_eq!(pfields["nvvdd_vmin_fixed"].descriptor.current, Some(json!(1)));
    assert!(pfields["nvvdd_vmin_fixed"].descriptor.editable);

    // Changing vmin_mv and vmin_fixed in the same edit is refused
    let err = plan(
        &pinned.image,
        &changes(json!({"nvvdd_vmin_mv": 660, "nvvdd_vmin_fixed": 0})),
    )
    .expect_err("vmin_mv + vmin_fixed must fail");
    assert_eq!(err.code, "SEPARATE_EDIT_REQUIRED");

    // Restoring nvvdd_vmin_fixed=0 reproduces exact stock bytes!
    let restored = edit(&pinned.image, &changes(json!({"nvvdd_vmin_fixed": 0})), false).unwrap();
    assert_eq!(restored.blob(), tree_rom.blob());
}

#[test]
fn gb20x_follow_ov_dedicated_and_copy_slot() {
    // Dedicated OV equation
    let ded_rom = BuiltGb20x::new(&Gb20xOpts::default()).image();
    let fields = resolve_all_voltage(&ded_rom);
    assert_eq!(
        fields["nvvdd_rel_alt_follow_ov"].descriptor.value_semantics,
        FOLLOW_OV_SEMANTICS
    );
    assert_eq!(fields["nvvdd_rel_alt_follow_ov"].descriptor.current, Some(json!(0)));
    assert!(fields["nvvdd_rel_alt_follow_ov"].descriptor.editable);
    assert!(!fields["nvvdd_rel_alt_follow_ov_mv"].descriptor.editable);

    // Separate-edit gate when combining switch with voltage field
    let sep = plan(
        &ded_rom,
        &changes(json!({"nvvdd_rel_alt_follow_ov": 1, "nvvdd_rel_equation_max_mv": 1120})),
    )
    .expect_err("follow_ov + voltage must be separate");
    assert_eq!(sep.code, "SEPARATE_EDIT_REQUIRED");

    let followed = edit(&ded_rom, &changes(json!({"nvvdd_rel_alt_follow_ov": 1})), false).unwrap();
    let ffields = resolve_all_voltage(&followed.image);
    assert_eq!(ffields["nvvdd_rel_alt_follow_ov"].descriptor.current, Some(json!(1)));
    assert!(!ffields["nvvdd_rel_alt_follow_ov"].descriptor.editable);
    assert!(ffields["nvvdd_rel_alt_follow_ov_mv"].descriptor.editable);
    assert_eq!(
        ffields["nvvdd_rel_alt_follow_ov_mv"].descriptor.value_semantics,
        FOLLOW_OV_VOLTAGE_SEMANTICS
    );
    assert_eq!(
        ffields["nvvdd_rel_alt_follow_ov_mv"].descriptor.extra["vfe_copy_slot"],
        Value::Null
    );
    assert!(!ffields["nvvdd_rel_equation_max_mv"].descriptor.editable);
    assert!(!ffields["nvvdd_rel_equation_min_mv"].descriptor.editable);
    assert!(!ffields["nvvdd_alt_equation_max_mv"].descriptor.editable);

    let flat = edit(
        &followed.image,
        &changes(json!({"nvvdd_rel_alt_follow_ov_mv": 1150})),
        false,
    )
    .unwrap();
    assert_eq!(
        resolve_all_voltage(&flat.image)["nvvdd_rel_alt_follow_ov_mv"]
            .descriptor
            .current,
        Some(json!(1150.0))
    );

    // Shared OV equation -> first flat edit copies into first free VFE slot (eq 10)
    let shared_rom = BuiltGb20x::new(&Gb20xOpts {
        shared_ov: true,
        ..Default::default()
    })
    .image();
    let s_followed = edit(&shared_rom, &changes(json!({"nvvdd_rel_alt_follow_ov": 1})), false).unwrap();
    let sf = resolve_all_voltage(&s_followed.image);
    let copy_slot = sf["nvvdd_rel_alt_follow_ov_mv"].descriptor.extra["vfe_copy_slot"]
        .as_u64()
        .expect("shared OV allocates free VFE copy slot");
    assert_eq!(copy_slot, 10);
    assert!(!sf["nvvdd_rel_alt_follow_ov_mv"].companion.is_empty());

    let copied = edit(
        &s_followed.image,
        &changes(json!({"nvvdd_rel_alt_follow_ov_mv": 1100})),
        false,
    )
    .unwrap();
    let cf = resolve_all_voltage(&copied.image);
    assert_eq!(cf["nvvdd_rel_alt_follow_ov_mv"].descriptor.current, Some(json!(1100.0)));
    assert_eq!(
        cf["nvvdd_rel_alt_follow_ov_mv"].descriptor.extra["vfe_copy_slot"],
        Value::Null
    );
    assert!(cf["nvvdd_rel_alt_follow_ov_mv"].companion.is_empty());
    // Second edit modifies the now-dedicated copy directly
    let copied2 = edit(
        &copied.image,
        &changes(json!({"nvvdd_rel_alt_follow_ov_mv": 1125})),
        false,
    )
    .unwrap();
    assert_eq!(
        resolve_all_voltage(&copied2.image)["nvvdd_rel_alt_follow_ov_mv"]
            .descriptor
            .current,
        Some(json!(1125.0))
    );
}

#[test]
fn gb20x_runtime_voltage_offsets_lifecycle_dirty_partial_and_blocked() {
    // Clean tail: install -> inspect layout + edit voltage through hooks -> remove (restores exact stock bytes!)
    let built = BuiltGb20x::new(&Gb20xOpts::default());
    let stock = built.image();
    let f0 = resolve_all_voltage(&stock);
    let hook_field = &f0["runtime_voltage_offsets"];
    assert_eq!(hook_field.descriptor.value_semantics, RUNTIME_OFFSETS_SEMANTICS);
    assert_eq!(hook_field.descriptor.current, Some(json!(0)));
    assert!(hook_field.descriptor.editable);
    assert_eq!(hook_field.descriptor.experimental, None); // hardware-tested on GB20x
    assert_eq!(hook_field.descriptor.opt_in, Some(true));
    assert_eq!(hook_field.descriptor.extra["runtime_hooks"]["state"], json!("off"));
    assert_eq!(hook_field.descriptor.extra["runtime_hooks"]["dirty"], json!([]));
    assert_eq!(hook_field.encoding, Encoding::U16);

    let hooked = edit(&stock, &changes(json!({"runtime_voltage_offsets": 1})), false).unwrap();
    let fh = resolve_all_voltage(&hooked.image);
    assert_eq!(fh["runtime_voltage_offsets"].descriptor.current, Some(json!(1)));
    assert_eq!(
        fh["runtime_voltage_offsets"].descriptor.extra["runtime_hooks"]["state"],
        json!("on")
    );
    assert_eq!(
        fh["runtime_voltage_offsets"].descriptor.extra["runtime_hooks"]["reference_variable"],
        json!(4)
    );
    // Selector metadata exposes `runtime_hook` and keeps `raw` pointing to the underlying target
    assert!(fh["nvvdd_rel_equation_max_mv"].descriptor.extra["selector"]
        .get("runtime_hook")
        .is_some());
    assert_eq!(
        fh["nvvdd_rel_equation_max_mv"].descriptor.extra["selector"]["raw"],
        json!(0)
    );
    assert!(fh["nvvdd_vmin_mv"].descriptor.extra["selector"]
        .get("runtime_hook")
        .is_some());
    // Follow-OV is blocked while hooks are installed
    assert!(!fh["nvvdd_rel_alt_follow_ov"].descriptor.editable);
    // Layout document validates cleanly
    let doc = vfe_layout::layout_document(&hooked.image).expect("valid vfe layout document");
    assert_eq!(doc.reference_variable, 4);
    assert_eq!(doc.slots.len(), 8);

    // Edit voltage through installed hooks (preserves hooks)
    let hooked_volt = edit(&hooked.image, &changes(json!({"nvvdd_vmin_mv": 825})), false).unwrap();
    let fhv = resolve_all_voltage(&hooked_volt.image);
    assert_eq!(fhv["nvvdd_vmin_mv"].descriptor.current, Some(json!(825.0)));
    assert_eq!(fhv["runtime_voltage_offsets"].descriptor.current, Some(json!(1)));

    // Remove hooks from `hooked` -> exact stock bytes restored!
    let unhooked = edit(&hooked.image, &changes(json!({"runtime_voltage_offsets": 0})), false).unwrap();
    assert_eq!(unhooked.blob(), stock.blob());

    // Dirty tail reports dirty entry in metadata and reason
    let dirty_rom = BuiltGb20x::new(&Gb20xOpts {
        dirty_tail: true,
        ..Default::default()
    })
    .image();
    let fd = resolve_all_voltage(&dirty_rom);
    assert_eq!(
        fd["runtime_voltage_offsets"].descriptor.extra["runtime_hooks"]["dirty"],
        json!(["variable 10"])
    );
    assert!(fd["runtime_voltage_offsets"]
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("variable 10 held leftover unused bytes"));
    let d_on = edit(&dirty_rom, &changes(json!({"runtime_voltage_offsets": 1})), false).unwrap();
    let d_off = edit(&d_on.image, &changes(json!({"runtime_voltage_offsets": 0})), false).unwrap();
    // Removal wrote clean unused bytes, so dirty list is now empty
    assert_eq!(
        resolve_all_voltage(&d_off.image)["runtime_voltage_offsets"]
            .descriptor
            .extra["runtime_hooks"]["dirty"],
        json!([])
    );

    // Partial hook diagnostic: revert NVVDD REL word back to target 0 and repair hashes
    let mut partial_built = BuiltGb20x::new(&Gb20xOpts::default());
    partial_built.blob = hooked.blob().to_vec();
    let r0 = partial_built.rail_offset + 5;
    put_u16(&mut partial_built.blob, r0 + 0x0D, 0);
    partial_built.repair();
    let (fp, diags) = resolve_all_voltage_with_diags(&partial_built.image());
    assert!(diags
        .iter()
        .any(|d| d["resolver"] == "voltage" && d["message"].as_str().unwrap_or("").contains(HOOK_PARTIAL_DIAGNOSTIC)));
    assert_eq!(fp["runtime_voltage_offsets"].descriptor.current, None);
    assert!(!fp["runtime_voltage_offsets"].descriptor.editable);
    assert_eq!(
        fp["runtime_voltage_offsets"].descriptor.extra["runtime_hooks"]["state"],
        json!("partial")
    );
    assert!(fp["runtime_voltage_offsets"]
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains(HOOK_PARTIAL_BLOCKED));
    // Hooked selector still holding a hook outside complete set reports HOOK_PARTIAL_DIAGNOSTIC
    assert!(fp["nvvdd_alt_equation_max_mv"]
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains(HOOK_PARTIAL_DIAGNOSTIC));

    // Blocked removal (HOOK_REMOVE_WAITS): occupy a free equation after the installed hooks
    let mut blocked_built = BuiltGb20x::new(&Gb20xOpts::default());
    blocked_built.blob = hooked.blob().to_vec();
    let free_after = (0..blocked_built.eq_count)
        .find(|&i| blocked_built.blob[blocked_built.eq_base + 25 * i] == 0)
        .unwrap();
    blocked_built.blob[blocked_built.eq_base + 25 * (free_after + 1)] = 1;
    blocked_built.repair();
    let fb = resolve_all_voltage(&blocked_built.image());
    assert!(!fb["runtime_voltage_offsets"].descriptor.editable);
    assert!(fb["runtime_voltage_offsets"]
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains(HOOK_REMOVE_WAITS));
}

#[test]
fn ada_rel_clamps_vmin_per_chip_clone_fixed_and_follow_ov() {
    // 1. Temperature-derated REL + pinned VMIN across 2 duplicate image chains
    let ada_temp = build_synthetic_ada(true, AdaVminMode::Pinned, 2);
    let parser = backend(&ada_temp, true).unwrap();
    let fields = resolve_all_voltage(&ada_temp);
    assert_eq!(fields["nvvdd_rel_max_mv"].descriptor.experimental, None); // hardware-tested on Ada
    assert_eq!(fields["nvvdd_rel_equation_max_mv"].descriptor.experimental, None);
    assert_eq!(fields["nvvdd_vmin_mv"].descriptor.experimental, None);
    assert_eq!(fields["nvvdd_rel_equation_min_mv"].descriptor.experimental, Some(true));
    assert_eq!(fields["nvvdd_rel_equation_min_mv"].offsets.len(), 2); // 2 chains
    assert_eq!(voltage::rel_clamps(&ada_temp, &parser).unwrap().len(), 2);

    let edited = edit(
        &ada_temp,
        &changes(json!({
            "nvvdd_rel_equation_min_mv": 1060,
            "nvvdd_rel_equation_max_mv": 1120,
            "nvvdd_alt_equation_max_mv": 1140,
            "nvvdd_vmin_mv": 650,
        })),
        false,
    )
    .expect("Ada multi-chain edit succeeds");
    let after = resolve_all_voltage(&edited.image);
    assert_eq!(
        after["nvvdd_rel_equation_min_mv"].descriptor.current,
        Some(json!(1060.0))
    );
    assert_eq!(after["nvvdd_vmin_mv"].descriptor.current, Some(json!(650.0)));

    // 2. Per-chip VMIN quadratic -> pin -> restore to exact stock bytes via nvvdd_vmin_fixed=0
    let ada_chip = build_synthetic_ada(true, AdaVminMode::PerChip, 2);
    let cfields = resolve_all_voltage(&ada_chip);
    assert_eq!(cfields["nvvdd_vmin_mv"].descriptor.current, None);
    assert_eq!(
        cfields["nvvdd_vmin_mv"].descriptor.extra["vmin_tree"]["kind"],
        json!("per-chip")
    );
    assert_eq!(
        cfields["nvvdd_vmin_mv"].descriptor.extra["vmin_tree"]["stock_clamp_mv"],
        json!([600.0, 700.0])
    );
    let pinned = edit(&ada_chip, &changes(json!({"nvvdd_vmin_mv": 650})), false).unwrap();
    let restored = edit(&pinned.image, &changes(json!({"nvvdd_vmin_fixed": 0})), false).unwrap();
    assert_eq!(restored.blob(), ada_chip.blob());

    // 3. 95.02.3C VMIN VFE clone slot + constant fixed REL/ALT
    let ada_clone = build_synthetic_ada(false, AdaVminMode::Clone, 2);
    let cl = resolve_all_voltage(&ada_clone);
    assert_eq!(
        cl["nvvdd_vmin_mv"].descriptor.extra["vfe_clone"]["state"],
        json!("coupled")
    );
    assert_eq!(cl["nvvdd_vmin_mv"].descriptor.extra["vfe_clone"]["referrer"], json!(6));
    assert_eq!(cl["nvvdd_vmin_mv"].descriptor.extra["vfe_clone"]["slot"], json!(8));
    assert_eq!(
        cl["nvvdd_vmin_mv"].descriptor.extra["vfe_clone"]["stock_mv"],
        json!(811.0)
    );
    assert_eq!(cl["nvvdd_vmin_mv"].descriptor.experimental, Some(true));
    assert_eq!(cl["nvvdd_vmin_mv"].companion.len(), 2);

    // Decouple into VFE slot 8 -> edit again -> restore to 811 mV re-couples exact stock bytes!
    let dec1 = edit(&ada_clone, &changes(json!({"nvvdd_vmin_mv": 700})), false).unwrap();
    assert_eq!(
        resolve_all_voltage(&dec1.image)["nvvdd_vmin_mv"].descriptor.extra["vfe_clone"]["state"],
        json!("decoupled")
    );
    let dec2 = edit(&dec1.image, &changes(json!({"nvvdd_vmin_mv": 725})), false).unwrap();
    let recoupled = edit(&dec2.image, &changes(json!({"nvvdd_vmin_mv": 811})), false).unwrap();
    assert_eq!(recoupled.blob(), ada_clone.blob());

    // Fixed REL/ALT joint ordering group on Ada (`opt_in` omitted)
    assert_eq!(cl["nvvdd_rel_fixed_mv"].descriptor.value_semantics, FIXED_SEMANTICS);
    assert_eq!(cl["nvvdd_rel_fixed_mv"].descriptor.opt_in, None);
    assert_eq!(
        cl["nvvdd_rel_fixed_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-alt")
    );
    assert_eq!(
        cl["nvvdd_alt_fixed_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-alt")
    );
    let fixed_ed = edit(
        &ada_clone,
        &changes(json!({"nvvdd_rel_fixed_mv": 1100, "nvvdd_alt_fixed_mv": 1125})),
        false,
    )
    .unwrap();
    let fa = resolve_all_voltage(&fixed_ed.image);
    assert_eq!(fa["nvvdd_rel_fixed_mv"].descriptor.current, Some(json!(1100.0)));
    assert_eq!(fa["nvvdd_alt_fixed_mv"].descriptor.current, Some(json!(1125.0)));

    // Ada follow-OV switch + flat voltage across 2 chains
    let fov = edit(&ada_temp, &changes(json!({"nvvdd_rel_alt_follow_ov": 1})), false).unwrap();
    let flat = edit(&fov.image, &changes(json!({"nvvdd_rel_alt_follow_ov_mv": 1150})), false).unwrap();
    assert_eq!(
        resolve_all_voltage(&flat.image)["nvvdd_rel_alt_follow_ov_mv"]
            .descriptor
            .current,
        Some(json!(1150.0))
    );
}

#[test]
fn ampere_two_rail_fixed_vmin_tree_and_follow_ov() {
    // Two-rail fixed REL/ALT (opt-in on Ampere)
    let amp2 = build_synthetic_ampere(true, false, true);
    let f2 = resolve_all_voltage(&amp2);
    assert_eq!(f2["nvvdd_rel_fixed_mv"].descriptor.opt_in, Some(true));
    assert_eq!(f2["msvdd_rel_fixed_mv"].descriptor.opt_in, Some(true));
    assert_eq!(
        f2["msvdd_rel_fixed_mv"].descriptor.ordering_group.as_deref(),
        Some("msvdd-rel-alt")
    );

    let edited = edit(
        &amp2,
        &changes(json!({"nvvdd_rel_fixed_mv": 1090, "nvvdd_alt_fixed_mv": 1100, "msvdd_rel_fixed_mv": 1090})),
        false,
    )
    .unwrap();
    let af = resolve_all_voltage(&edited.image);
    assert_eq!(af["nvvdd_rel_fixed_mv"].descriptor.current, Some(json!(1090.0)));
    assert_eq!(af["msvdd_rel_fixed_mv"].descriptor.current, Some(json!(1090.0)));

    // Compare VMIN tree root -> pin -> restore exact stock bytes
    let amp_tree = build_synthetic_ampere(false, true, true);
    let ft = resolve_all_voltage(&amp_tree);
    assert_eq!(
        ft["nvvdd_vmin_mv"].descriptor.extra["vmin_tree"]["kind"],
        json!("compare")
    );
    let pinned = edit(&amp_tree, &changes(json!({"nvvdd_vmin_mv": 640})), false).unwrap();
    let restored = edit(&pinned.image, &changes(json!({"nvvdd_vmin_fixed": 0})), false).unwrap();
    assert_eq!(restored.blob(), amp_tree.blob());

    // Unpadded legacy image keeps follow-OV read-only while other fields stay editable
    let amp_unpad = build_synthetic_ampere(false, false, false);
    let fu = resolve_all_voltage(&amp_unpad);
    assert!(!fu["nvvdd_rel_alt_follow_ov"].descriptor.editable);
    assert!(fu["nvvdd_rel_alt_follow_ov"]
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("lacks the reviewed checksum padding"));
    assert!(fu["nvvdd_rel_fixed_mv"].descriptor.editable);
}

#[test]
fn turing_fixed_vmin_joint_group_and_follow_ov() {
    let tu = build_synthetic_turing(false);
    let f = resolve_all_voltage(&tu);
    // Fixed REL, ALT, and VMIN share `nvvdd-rel-alt` ordering group on Turing
    assert_eq!(
        f["nvvdd_rel_fixed_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-alt")
    );
    assert_eq!(
        f["nvvdd_alt_fixed_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-alt")
    );
    assert_eq!(
        f["nvvdd_vmin_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-alt")
    );
    assert_eq!(f["nvvdd_rel_fixed_mv"].descriptor.opt_in, Some(true));

    let edited = edit(
        &tu,
        &changes(json!({
            "nvvdd_rel_fixed_mv": 1100,
            "nvvdd_alt_fixed_mv": 1115,
            "nvvdd_vmin_mv": 650,
        })),
        false,
    )
    .unwrap();
    let af = resolve_all_voltage(&edited.image);
    assert_eq!(af["nvvdd_rel_fixed_mv"].descriptor.current, Some(json!(1100.0)));
    assert_eq!(af["nvvdd_alt_fixed_mv"].descriptor.current, Some(json!(1115.0)));
    assert_eq!(af["nvvdd_vmin_mv"].descriptor.current, Some(json!(650.0)));

    // Follow-OV switch + flat voltage edit (respecting turing_floor >= 750 mV)
    let fov = edit(&tu, &changes(json!({"nvvdd_rel_alt_follow_ov": 1})), false).unwrap();
    let flat = edit(&fov.image, &changes(json!({"nvvdd_rel_alt_follow_ov_mv": 1150})), false).unwrap();
    let fl = resolve_all_voltage(&flat.image);
    assert_eq!(fl["nvvdd_rel_alt_follow_ov_mv"].descriptor.current, Some(json!(1150.0)));
    assert_eq!(
        fl["nvvdd_rel_alt_follow_ov_mv"].descriptor.ordering_group.as_deref(),
        Some("nvvdd-rel-alt")
    );

    // Already-followed XOC image: switch read-only at 1, flat voltage editable, fixed REL/ALT read-only
    let tu_xoc = build_synthetic_turing(true);
    let fx = resolve_all_voltage(&tu_xoc);
    assert_eq!(fx["nvvdd_rel_alt_follow_ov"].descriptor.current, Some(json!(1)));
    assert!(!fx["nvvdd_rel_alt_follow_ov"].descriptor.editable);
    assert!(fx["nvvdd_rel_alt_follow_ov_mv"].descriptor.editable);
    assert!(!fx["nvvdd_rel_fixed_mv"].descriptor.editable);
    assert!(!fx["nvvdd_alt_fixed_mv"].descriptor.editable);
    assert!(fx["nvvdd_rel_fixed_mv"]
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("nvvdd_rel_alt_follow_ov_mv"));
}
