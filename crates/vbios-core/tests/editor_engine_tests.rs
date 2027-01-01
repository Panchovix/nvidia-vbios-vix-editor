//! Comprehensive unit and integration tests for `vbios_core::editor`
//! (`types`, `registry::common`, `api`, and `transfer`) using self-contained synthetic ROMs.

use rust_decimal::Decimal;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use vbios_core::editor::api::{
    edit_with_registries, inspect_image, inspect_image_with, load, loader_outputs, loader_path, normalize,
    normalize_manifest, save, save_with_loaders, REPRESENTATION_ADA_RELOCATED_V1, REPRESENTATION_ADA_RELOCATED_V2,
    REPRESENTATION_AMPERE_RELOCATED_V1, REPRESENTATION_TURING_E0_END_V1,
};
use vbios_core::editor::registry::common::{
    celsius_text, clamped_quadratic, experimental_flag, fan_stop_accepted, fan_stop_parameters, field, format_g,
    fxp_percent, hardware_tested, normalize_hardware_tested_key, parse_finite_decimal, percent_fxp, FAN_ZERO_RPM_BITS,
    HARDWARE_TESTED, MAX_TEMP_SEMANTICS, RUNTIME_OFFSETS_SEMANTICS, VMIN_FIXED_SEMANTICS, VMIN_SEMANTICS,
    ZERO_RPM_PAIR_SEMANTICS,
};
use vbios_core::editor::registry::{default_registry, DEFAULT_RESOLVERS, REVIEWED_RESOLVERS};
use vbios_core::editor::transfer::{
    import_fields_with_registries, is_fan_curve_key, nothing_to_import_error, zero_rpm_pair_set,
    CODE_NOTHING_TO_IMPORT, IMPORT_SECTIONS, NOTE as TRANSFER_NOTE,
};
use vbios_core::editor::types::{Encoding, FieldChanges, FieldRegistry, PackError, StoredValue};
use vbios_core::errors::VbiosError;
use vbios_core::rom::blackwell::{FAN_POLICY_FLAG_OFFSET, FAN_TABLES};
use vbios_core::rom::image::{backend, from_bytes, sha256_hex, sha384_bytes, BiosImage, RomBackend};
use vbios_core::rom::tables::{ADA_CLOCK_HEADER, ADA_CLOCK_ROWS, ADA_POWER_VARIANTS};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TestTempDir {
    path: PathBuf,
}

impl TestTempDir {
    fn new(label: &str) -> Self {
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("vbios-engine-test-{label}-{pid}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("create test temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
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

fn fix_checksum(slice: &mut [u8]) {
    let last = slice.len() - 1;
    let sum = slice[..last].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    slice[last] = 0u8.wrapping_sub(sum);
}

fn changes_from(v: Value) -> FieldChanges {
    v.as_object().expect("JSON object for changes").clone()
}

// ---------------------------------------------------------------------------
// Synthetic Blackwell GB20x ROM builder (with power, VFE/rails, clocks, fans, factory clocks)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
struct SyntheticGb20x {
    blob: Vec<u8>,
    legacy_start: usize,
    legacy_size: usize,
    meta_start: usize,
    meta_size: usize,
    npds_start: usize,
    npds_size: usize,
    power_offset: usize,
    row8_offset: usize,
    clocks_offset: usize,
    vfe_offset: usize,
    rail_offset: usize,
    fan_policy_offset: usize,
    factory_offset: usize,
    scratch_offset: usize,
}

impl SyntheticGb20x {
    fn new(device: u16) -> Self {
        let legacy_start = 0usize;
        let legacy_size = 0x2000usize;
        let efi_start = legacy_start + legacy_size;
        let efi_size = 0x0400usize;
        let meta_start = efi_start + efi_size;
        let meta_size = 0x1000usize;
        let npds_start = meta_start + meta_size;
        let npds_size = 0x10000usize;
        let total = npds_start + npds_size;
        let mut blob = vec![0u8; total];

        // Legacy PCIR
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
        blob[0x0640..0x064E].copy_from_slice(b"98.02.2E.00.01");

        // BIT header ('P' and 'C')
        let bit_at = 0x0700usize;
        let bit_p_data = 0x0800usize;
        let bit_p_size = 0x0100usize;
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
        blob[bit_at + 12] = b'P';
        blob[bit_at + 13] = 2;
        put_u16(&mut blob, bit_at + 14, bit_p_size as u16);
        put_u16(&mut blob, bit_at + 16, bit_p_data as u16);
        blob[bit_at + 18] = b'C';
        blob[bit_at + 19] = 2;
        put_u16(&mut blob, bit_at + 20, bit_c_size as u16);
        put_u16(&mut blob, bit_at + 22, bit_c_data as u16);

        // Rail table at legacy + 0x0B00 (1 rail: NVVDD)
        let rail_offset = 0x0B00usize;
        blob[rail_offset..rail_offset + 5].copy_from_slice(&[0x30, 5, 0x41, 1, 0]);
        let r0 = rail_offset + 5;
        blob[r0] = 1;
        blob[r0 + 1] = 1; // logical rail ID 1 = NVVDD
        put_u32(&mut blob, r0 + 0x19, 800_000);
        // Set all 22 selectors to 0xFFFF initially
        for &sel_off in &[
            0x05usize, 0x07, 0x09, 0x0B, 0x0D, 0x0F, 0x11, 0x13, 0x15, 0x17, 0x19, 0x1B, 0x1D, 0x1F, 0x21, 0x23, 0x25,
            0x27, 0x29, 0x2B, 0x2D, 0x2F,
        ] {
            if sel_off != 0x19 && sel_off != 0x1B {
                put_u16(&mut blob, r0 + sel_off, 0xFFFF);
            }
        }
        put_u16(&mut blob, r0 + 0x0D, 0); // REL = eq 0
        put_u16(&mut blob, r0 + 0x0F, 1); // ALT = eq 1
        put_u16(&mut blob, r0 + 0x11, 2); // OV = eq 2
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

        // Helper to convert absolute NPDS offset to BIT virtual pointer
        let virt = |abs: usize| -> u32 { (abs - legacy_start - efi_size) as u32 };

        // Object layout inside NPDS:
        // Obj 0x13: Power table at npds + 0x0200 (size 0x0A00)
        let power_offset = npds_start + 0x0200;
        put_u32(&mut blob, bit_p_data + 0x2C, virt(power_offset));
        blob[power_offset] = 0x40;
        blob[power_offset + 1] = 0x38; // header_size
        blob[power_offset + 2] = 0x66; // entry_size
        blob[power_offset + 3] = 20; // row count
        for i in 0..20usize {
            let r = power_offset + 0x38 + i * 0x66;
            blob[r] = if matches!(i, 2 | 7 | 8) { 1 } else { 0 };
            if matches!(i, 2 | 7 | 8) {
                put_u32(&mut blob, r + 13, 100_000); // 100 W min
                put_u32(&mut blob, r + 17, 450_000); // 450 W default
                put_u32(&mut blob, r + 21, 500_000); // 500 W max
            }
        }
        let row8_offset = power_offset + 0x38 + 8 * 0x66;

        // Obj 0x03: Clocks table at npds + 0x0D00 (size 0x0200)
        let clocks_offset = npds_start + 0x0D00;
        put_u32(&mut blob, bit_c_data + 0x08, virt(clocks_offset));
        blob[clocks_offset..clocks_offset + 6].copy_from_slice(&[0x40, 0x0D, 0x0F, 5, 0, 0]);
        for i in 0..5usize {
            let r = clocks_offset + 0x0D + i * 0x0F;
            put_i16(&mut blob, r + 3, -1000);
            put_i16(&mut blob, r + 5, 2000);
        }

        // Obj 0x16: VFE table at npds + 0x1000 (size 0x2200)
        let vfe_offset = npds_start + 0x1000;
        put_u32(&mut blob, bit_p_data + 0x20, virt(vfe_offset));
        blob[vfe_offset] = 0x30;
        blob[vfe_offset + 1] = 0x0E; // header_size
        blob[vfe_offset + 2] = 29; // var_size
        blob[vfe_offset + 3] = 255; // var_count
        blob[vfe_offset + 4] = 25; // eq_size
        blob[vfe_offset + 5] = 16; // eq_count low
        blob[vfe_offset + 10] = 0; // eq_count high
        let eq_base = vfe_offset + 0x0E + 255 * 29;
        // eq 0: REL constant 1050 mV (1_050_000 uV)
        let write_const_eq = |b: &mut [u8], idx: usize, uv: f32| {
            let at = eq_base + idx * 25;
            b[at] = 1;
            b[at + 1] = 0;
            b[at + 2] = 0xFF;
            put_f32(b, at + 3, uv);
            put_f32(b, at + 7, uv);
            put_f32(b, at + 11, uv);
            b[at + 23] = 2;
            b[at + 24] = 0xFF;
        };
        write_const_eq(&mut blob, 0, 1_050_000.0); // REL = 1050 mV
        write_const_eq(&mut blob, 1, 1_100_000.0); // ALT = 1100 mV
        write_const_eq(&mut blob, 2, 1_200_000.0); // OV = 1200 mV

        // Fan tables (objects 0x1D, 0x1E, 0x20, 0x4A, 0x4B) starting at npds + 0x3800
        let fan_cooler_offset = npds_start + 0x3800;
        let fan_policy_offset = npds_start + 0x3900;
        let fan_mapping_offset = npds_start + 0x3C00;
        let fan_control_offset = npds_start + 0x3D00;
        let fan_speed_offset = npds_start + 0x3E00;
        let fan_offsets = [
            fan_cooler_offset,
            fan_policy_offset,
            fan_mapping_offset,
            fan_control_offset,
            fan_speed_offset,
        ];
        for (spec, &off) in FAN_TABLES.iter().zip(fan_offsets.iter()) {
            put_u32(&mut blob, bit_p_data + spec.pointer, virt(off));
            blob[off..off + 4].copy_from_slice(&spec.header);
        }
        // Activate channel 0 in all 5 fan tables
        blob[fan_cooler_offset + 4] = 0;
        blob[fan_cooler_offset + 5] = 0xFF;
        blob[fan_cooler_offset + 6] = 0xFF;
        blob[fan_cooler_offset + 7] = 0xFF;
        let c0 = fan_cooler_offset + FAN_TABLES[0].header_size;
        blob[c0] = 1; // enable
        put_u32(&mut blob, c0 + 11, 25_000); // 25 kHz PWM (byte 13 = 0)
        blob[c0 + 2] = 30; // min pct
        blob[c0 + 3] = 100; // max pct
        put_u16(&mut blob, c0 + 14, 1000); // min rpm
        put_u16(&mut blob, c0 + 16, 3000); // max rpm

        let p0 = fan_policy_offset + FAN_TABLES[1].header_size;
        blob[p0] = 1; // enable
        blob[p0 + 1] = 1; // stored channel marker
                          // Curve levels (bytes 14..17) and points (bytes 18..30): (50C, 1200 RPM), (70C, 2000 RPM), (85C, 2800 RPM)
        blob[p0 + 14] = 35;
        blob[p0 + 15] = 65;
        blob[p0 + 16] = 95;
        put_u16(&mut blob, p0 + 18, 50 * 32);
        put_u16(&mut blob, p0 + 20, 1200);
        put_u16(&mut blob, p0 + 22, 70 * 32);
        put_u16(&mut blob, p0 + 24, 2000);
        put_u16(&mut blob, p0 + 26, 85 * 32);
        put_u16(&mut blob, p0 + 28, 2800);
        // Zero-RPM params: low=35C, high=45C, valid fan-stop block, zero-RPM currently ON (bits 1|2 = 6)
        put_u16(&mut blob, p0 + 30, 35 * 32);
        put_u16(&mut blob, p0 + 32, 45 * 32);
        put_u32(&mut blob, p0 + 34, 25_000);
        put_u32(&mut blob, p0 + 38, 50_000);
        put_u16(&mut blob, p0 + 42, 10);
        put_u16(&mut blob, p0 + 44, 10);
        blob[p0 + 46] = 1;
        blob[p0 + FAN_POLICY_FLAG_OFFSET] = FAN_ZERO_RPM_BITS | 1;

        let m0 = fan_mapping_offset + FAN_TABLES[2].header_size;
        blob[m0] = 1;
        blob[m0 + 1] = 0;

        let ct0 = fan_control_offset + FAN_TABLES[3].header_size;
        blob[ct0] = 1;
        blob[ct0 + 2] = 0;
        blob[ct0 + 5] = 0x31;

        let sp0 = fan_speed_offset + FAN_TABLES[4].header_size;
        blob[sp0] = 1;
        blob[sp0 + 1] = 0;
        put_u16(&mut blob, sp0 + 2, 1200);

        // Obj 0x26: Factory clock record at npds + 0x3F00
        let factory_offset = npds_start + 0x3F00;
        put_u32(&mut blob, bit_p_data + 0x98, virt(factory_offset));
        blob[factory_offset..factory_offset + 7].copy_from_slice(&[0x10, 7, 5, 2, 5, 2, 0]);
        // Entry A0 at +7: flag=0, khz=0
        blob[factory_offset + 7] = 0;
        put_i32(&mut blob, factory_offset + 8, 0);

        // Obj 0x77: Generic scratch object at npds + 0x4000 (size 0x0400) for synthetic layout/companion/follower tests
        let scratch_offset = npds_start + 0x4000;
        put_u32(&mut blob, scratch_offset, 450_000);
        put_u32(&mut blob, scratch_offset + 4, 300_000); // follower
        put_u32(&mut blob, scratch_offset + 8, 400_000); // capped

        // Build main object directory in meta image (header at meta + 0x0300, digest at meta + 0x0209)
        let dir_at = meta_start + 0x0300;
        let obj_specs: Vec<(u32, usize, usize)> = vec![
            (0xFB, meta_start + 0x0780, 0x80),
            (0xBE, meta_pcir, 0x80),
            (0x13, power_offset, 0x0A00),
            (0x03, clocks_offset, 0x0200),
            (0x14, vfe_offset, 0x2200),
            (FAN_TABLES[0].owner, fan_cooler_offset, 0x0100),
            (FAN_TABLES[1].owner, fan_policy_offset, 0x0300),
            (FAN_TABLES[2].owner, fan_mapping_offset, 0x0100),
            (FAN_TABLES[3].owner, fan_control_offset, 0x0100),
            (FAN_TABLES[4].owner, fan_speed_offset, 0x0100),
            (0x26, factory_offset, 0x0100),
            (0x77, scratch_offset, 0x0400),
        ];
        let count = obj_specs.len();
        let data_base = dir_at + 16 + count * 60;
        assert!(data_base <= meta_pcir);
        put_u32(&mut blob, dir_at, 3);
        put_u32(&mut blob, dir_at + 4, 16);
        put_u32(&mut blob, dir_at + 8, count as u32);
        put_u32(&mut blob, dir_at + 12, u32::from(device));
        for (i, &(oid, data, size)) in obj_specs.iter().enumerate() {
            let h = dir_at + 16 + i * 60;
            put_u32(&mut blob, h, oid);
            put_u32(&mut blob, h + 4, (data - data_base) as u32);
            put_u32(&mut blob, h + 8, size as u32);
        }

        // Legacy object directory (header at legacy + 0x0300, digest at legacy + 0x0209)
        let ldir_at = legacy_start + 0x0300;
        let rail_size = 5 + 65;
        let lspecs: [(u32, usize, usize); 3] = [
            (0xFA, legacy_start + 0x0580, 0x80),
            (0xBD, legacy_pcir, 0x80),
            (0x21, rail_offset, rail_size),
        ];
        let lbase = ldir_at + 16 + lspecs.len() * 60;
        assert!(lbase <= legacy_pcir);
        put_u32(&mut blob, ldir_at, 3);
        put_u32(&mut blob, ldir_at + 4, 16);
        put_u32(&mut blob, ldir_at + 8, lspecs.len() as u32);
        put_u32(&mut blob, ldir_at + 12, u32::from(device));
        for (i, &(oid, data, size)) in lspecs.iter().enumerate() {
            let h = ldir_at + 16 + i * 60;
            put_u32(&mut blob, h, oid);
            put_u32(&mut blob, h + 4, (data - lbase) as u32);
            put_u32(&mut blob, h + 8, size as u32);
        }

        let mut fixture = Self {
            blob,
            legacy_start,
            legacy_size,
            meta_start,
            meta_size,
            npds_start,
            npds_size,
            power_offset,
            row8_offset,
            clocks_offset,
            vfe_offset,
            rail_offset,
            fan_policy_offset,
            factory_offset,
            scratch_offset,
        };
        fixture.seal();
        fixture
    }

    fn seal(&mut self) {
        // Seal legacy directory hashes + digest + legacy checksum
        let ldir_at = self.legacy_start + 0x0300;
        let lcount = u32::from_le_bytes(self.blob[ldir_at + 8..ldir_at + 12].try_into().unwrap()) as usize;
        let lbase = ldir_at + 16 + lcount * 60;
        for i in 0..lcount {
            let h = ldir_at + 16 + i * 60;
            let off = u32::from_le_bytes(self.blob[h + 4..h + 8].try_into().unwrap()) as usize;
            let sz = u32::from_le_bytes(self.blob[h + 8..h + 12].try_into().unwrap()) as usize;
            let data = lbase + off;
            let digest = sha384_bytes(&self.blob[data..data + sz]);
            self.blob[h + 12..h + 60].copy_from_slice(&digest);
        }
        let ldigest = sha384_bytes(&self.blob[ldir_at..lbase]);
        self.blob[self.legacy_start + 0x0209..self.legacy_start + 0x0209 + 48].copy_from_slice(&ldigest);
        fix_checksum(&mut self.blob[self.legacy_start..self.legacy_start + self.legacy_size]);

        // Seal main directory hashes + digest + meta/npds checksums
        let dir_at = self.meta_start + 0x0300;
        let count = u32::from_le_bytes(self.blob[dir_at + 8..dir_at + 12].try_into().unwrap()) as usize;
        let base = dir_at + 16 + count * 60;
        for i in 0..count {
            let h = dir_at + 16 + i * 60;
            let off = u32::from_le_bytes(self.blob[h + 4..h + 8].try_into().unwrap()) as usize;
            let sz = u32::from_le_bytes(self.blob[h + 8..h + 12].try_into().unwrap()) as usize;
            let data = base + off;
            let digest = sha384_bytes(&self.blob[data..data + sz]);
            self.blob[h + 12..h + 60].copy_from_slice(&digest);
        }
        let digest = sha384_bytes(&self.blob[dir_at..base]);
        self.blob[self.meta_start + 0x0209..self.meta_start + 0x0209 + 48].copy_from_slice(&digest);
        fix_checksum(&mut self.blob[self.meta_start..self.meta_start + self.meta_size]);
        fix_checksum(&mut self.blob[self.npds_start..self.npds_start + self.npds_size]);
    }

    fn image(&self, name: &str) -> BiosImage {
        from_bytes(&self.blob, name)
    }

    fn row_max_offset(&self, row: usize) -> usize {
        self.power_offset + 0x38 + row * 0x66 + 21
    }

    fn row_default_offset(&self, row: usize) -> usize {
        self.power_offset + 0x38 + row * 0x66 + 17
    }

    #[allow(dead_code)]
    fn row_min_offset(&self, row: usize) -> usize {
        self.power_offset + 0x38 + row * 0x66 + 13
    }

    fn vfe_eq_offset(&self, idx: usize) -> usize {
        self.vfe_offset + 0x0E + 255 * 29 + idx * 25
    }

    fn fan_p0_offset(&self) -> usize {
        self.fan_policy_offset + FAN_TABLES[1].header_size
    }
}

// ---------------------------------------------------------------------------
// Synthetic Ada / Ampere multi-chain TableRom builder
// ---------------------------------------------------------------------------

fn build_synthetic_legacy_rom(
    device: u16,
    version: &[u8; 14],
    copies: usize,
    nvgi: bool,
    padded_tail: bool,
) -> (Vec<u8>, usize, usize) {
    let legacy_size = 0x2000usize;
    let efi_size = 0x0400usize;
    let data_size = 0x4000usize;
    let is_ampere = version.starts_with(b"94.");

    let mut legacy = vec![0u8; legacy_size];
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
    legacy[0x80..0x8E].copy_from_slice(version);
    legacy[legacy_size - 16..legacy_size - 1].fill(0xFF);

    // BIT header with 'P' and 'C'
    let bit_at = 0x100usize;
    let p_data = 0x200usize;
    let c_data = 0x380usize;
    legacy[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
    legacy[bit_at + 6] = 0;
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
    put_u16(&mut legacy, bit_at + 14, 0x100);
    put_u16(&mut legacy, bit_at + 16, p_data as u16);
    legacy[bit_at + 18] = b'C';
    legacy[bit_at + 19] = 2;
    put_u16(&mut legacy, bit_at + 20, 0x30);
    put_u16(&mut legacy, bit_at + 22, c_data as u16);

    let mut efi = vec![0u8; efi_size];
    efi[0] = 0x55;
    efi[1] = 0xAA;
    put_u16(&mut efi, 0x18, 0x40);
    efi[0x40..0x44].copy_from_slice(b"PCIR");
    put_u16(&mut efi, 0x44, 0x10DE);
    put_u16(&mut efi, 0x46, device);
    put_u16(&mut efi, 0x4A, 0x18);
    put_u16(&mut efi, 0x50, (efi_size / 512) as u16);
    efi[0x54] = 0x03;
    efi[0x55] = 0x80;
    efi[efi_size - 16..efi_size - 1].fill(0xFF);
    fix_checksum(&mut efi);

    let mut data = vec![0u8; data_size];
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

    // Clocks table at data + 0x0400 (logical = legacy_size + 0x0400)
    let clocks_rel = 0x0400usize;
    put_u32(&mut legacy, c_data + 8, (legacy_size + clocks_rel) as u32);
    if is_ampere {
        data[clocks_rel..clocks_rel + 9].copy_from_slice(&[0x40, 0x0B, 0x0D, 0x0A, 0x03, 0x01, 0x03, 0xE8, 0x03]);
        let hs = 0x0Busize;
        let stride = 0x0D + 3;
        for (i, &(domain, usage, ord, rail_sub)) in ADA_CLOCK_ROWS.iter().enumerate() {
            let r = clocks_rel + hs + i * stride;
            data[r] = usage;
            data[r + 1] = 0;
            data[r + 2] = 0;
            put_i16(&mut data, r + 3, -500);
            put_i16(&mut data, r + 5, 1000);
            data[r + 7] = ord;
            data[r + 9] = 0xFF;
            data[r + 10] = 0xFF;
            data[r + 0x0D] = if domain == "VID" { 2 } else { rail_sub };
        }
        put_u32(
            &mut legacy,
            c_data + 0x20,
            (legacy_size + clocks_rel + hs + 10 * stride) as u32,
        );
    } else {
        data[clocks_rel..clocks_rel + 9].copy_from_slice(&ADA_CLOCK_HEADER);
        let hs = 0x0Dusize;
        let stride = 0x0F + 3;
        for (i, &(_domain, usage, ord, rail_sub)) in ADA_CLOCK_ROWS.iter().enumerate() {
            let r = clocks_rel + hs + i * stride;
            data[r] = usage;
            put_i16(&mut data, r + 3, -500);
            put_i16(&mut data, r + 5, 1000);
            data[r + 7] = ord;
            data[r + 9] = 0xFF;
            data[r + 10] = 0xFF;
            data[r + 0x0F] = rail_sub;
        }
        put_u32(
            &mut legacy,
            c_data + 0x20,
            (legacy_size + clocks_rel + hs + 10 * stride) as u32,
        );
    }

    // Power table at data + 0x0800 (Ada 30/32/53 or Ampere 30/2c/47)
    let power_rel = 0x0800usize;
    put_u32(&mut legacy, p_data + 0x2C, (legacy_size + power_rel) as u32);
    let (ver, hs, es) = if is_ampere {
        (0x30u8, 0x2Cu8, 0x47u8)
    } else {
        ADA_POWER_VARIANTS[0]
    };
    data[power_rel] = ver;
    data[power_rel + 1] = hs;
    data[power_rel + 2] = es;
    data[power_rel + 3] = 4;
    data[power_rel + 10] = 2; // TGP row index = 2
    let row2_rel = power_rel + (hs as usize) + 2 * (es as usize);
    data[row2_rel] = 1; // class 1 mW
    put_u32(&mut data, row2_rel + 2, 100_000);
    put_u32(&mut data, row2_rel + 6, 450_000);
    put_u32(&mut data, row2_rel + 10, 500_000);

    // Power channel table at data + 0x0C00 (P+0x3C) so power_rows() / channel lookups work if needed
    if padded_tail {
        data[data_size - 16..data_size - 1].fill(0xFF);
    } else {
        // Non-0xff tail bytes so checksum_tail fails
        data[data_size - 16..data_size - 1].fill(0x42);
    }
    fix_checksum(&mut legacy);
    fix_checksum(&mut data);

    let mut chain = Vec::with_capacity(legacy_size + efi_size + data_size);
    chain.extend_from_slice(&legacy);
    chain.extend_from_slice(&efi);
    chain.extend_from_slice(&data);

    let prefix_len = if nvgi { 0x200usize } else { 0usize };
    let bank_stride = if nvgi { 0x8000usize } else { chain.len() };
    let mut full = Vec::new();
    for _ in 0..copies {
        let mut bank = vec![0xFFu8; bank_stride];
        if nvgi {
            bank[0..4].copy_from_slice(b"NVGI");
        }
        bank[prefix_len..prefix_len + chain.len()].copy_from_slice(&chain);
        full.extend_from_slice(&bank);
    }

    let primary_data_start = prefix_len + legacy_size + efi_size;
    let gpc_max_abs = primary_data_start + clocks_rel + if is_ampere { 0x0B } else { 0x0D } + 5;
    let data_end_abs = primary_data_start + data_size;
    (full, gpc_max_abs, data_end_abs)
}

// ---------------------------------------------------------------------------
// 1. Types, Encoding, FieldBuilder, and registry::common tests
// ---------------------------------------------------------------------------

#[test]
fn encoding_pack_unpack_and_round_trip() {
    assert_eq!(Encoding::None.as_str(), "");
    assert_eq!(Encoding::None.byte_size(), 0);
    assert_eq!(Encoding::None.is_signed(), None);
    assert_eq!(Encoding::U8.byte_size(), 1);
    assert_eq!(Encoding::U8.is_signed(), Some(false));
    assert_eq!(Encoding::U16.byte_size(), 2);
    assert_eq!(Encoding::I16.is_signed(), Some(true));
    assert_eq!(Encoding::U32.byte_size(), 4);
    assert_eq!(Encoding::I32.is_signed(), Some(true));
    assert_eq!(Encoding::F32.is_signed(), Some(true));
    assert_eq!(Encoding::PadI32.as_str(), "<xi");
    assert_eq!(Encoding::PadI32.byte_size(), 5);
    assert_eq!(Encoding::PadI32.is_signed(), Some(true));

    for enc in [
        Encoding::None,
        Encoding::U8,
        Encoding::U16,
        Encoding::I16,
        Encoding::U32,
        Encoding::I32,
        Encoding::F32,
        Encoding::PadI32,
    ] {
        assert_eq!(Encoding::parse(enc.as_str()), Some(enc));
    }

    let (b, v) = Encoding::U32.pack_i64(450_000).unwrap();
    assert_eq!(b, 450_000u32.to_le_bytes());
    assert_eq!(v, StoredValue::Int(450_000));
    assert_eq!(Encoding::U32.unpack(&b), Some(StoredValue::Int(450_000)));
    assert_eq!(Encoding::U32.pack_i64(-1), Err(PackError::Overflow));

    let (pb, pv) = Encoding::PadI32.pack_i64(-150_000).unwrap();
    assert_eq!(pb.len(), 5);
    assert_eq!(pb[0], 0);
    assert_eq!(pv, StoredValue::Int(-150_000));
    assert_eq!(Encoding::PadI32.unpack(&pb), Some(StoredValue::Int(-150_000)));

    let (fb, fv) = Encoding::F32.pack_i64(1_050_000).unwrap();
    assert_eq!(fv, StoredValue::Float(1_050_000.0));
    assert_eq!(Encoding::F32.unpack(&fb), Some(StoredValue::Float(1_050_000.0)));
    // 16_777_217 (2^24 + 1) is NOT exact in IEEE-754 f32!
    assert_eq!(Encoding::F32.pack_i64(16_777_217), Err(PackError::Inexact));
}

#[test]
fn field_builder_schema_v1_and_common_helpers() {
    let binding = field("power_max_w", "Board power ceiling", "W")
        .current_f64(500.0)
        .bounds_f64(450.0, 600.0)
        .editable(true)
        .evidence(vec![json!({"kind": "reviewed-layout", "format": "GB20x power v40"})])
        .offsets(vec![0x100, 0x200])
        .encoding(Encoding::U32)
        .scale_i64(1000)
        .stored_units("mW")
        .ordering_group("board-power", json!(0), json!(2147483.647))
        .followers(vec![0x100, 0x300]) // 0x100 overlaps offsets -> stripped
        .capped(vec![0x300, 0x400]) // 0x300 overlaps followers -> stripped
        .extra("policy_indices", json!([2, 7, 8]))
        .extra(
            "runtime_offset",
            json!({"units": "uV", "type": "int32", "signed": true}),
        )
        .build();

    assert_eq!(binding.followers, vec![0x300]);
    assert_eq!(binding.capped, vec![0x400]);

    let val = binding.descriptor.to_value();
    assert_eq!(val["key"], "power_max_w");
    assert_eq!(val["type"], "number");
    assert_eq!(val["capability_status"], "supported");
    assert_eq!(val["bounds"]["kind"], "encoding-and-preserved-defaults");
    assert_eq!(val["bounds"]["hardware_safe_maximum"], Value::Null);
    assert_eq!(val["bounds"]["encoding_minimum"], 0);
    assert_eq!(val["bounds"]["encoding_maximum"], 2147483.647);
    assert_eq!(val["ordering_group"], "board-power");
    assert_eq!(val["capability"]["vbios"]["writable"], "verified");
    assert_eq!(val["capability"]["runtime"]["offset"]["units"], "uV");
    assert_eq!(val["unit_metadata"]["storage_encoding"], "<I");
    assert_eq!(val["unit_metadata"]["storage_signed"], false);
    assert_eq!(val["version_metadata"]["schema_version"], 1);
    assert_eq!(val["version_metadata"]["format_variant"], "GB20x power v40");
    assert_eq!(val["policy_indices"], json!([2, 7, 8]));
    assert!(val.get("experimental").is_none());
    assert!(val.get("opt_in").is_none());

    // Registry constants & helpers parity
    assert_eq!(DEFAULT_RESOLVERS.len(), 28);
    assert_eq!(REVIEWED_RESOLVERS.len(), 24);
    assert_eq!(HARDWARE_TESTED.len(), 26);
    assert_eq!(normalize_hardware_tested_key("fan_3_min_rpm"), "fan_N_min_rpm");
    assert_eq!(
        normalize_hardware_tested_key("connector_2_power_max_w"),
        "connector_N_power_max_w"
    );
    assert_eq!(
        normalize_hardware_tested_key("fan_extra_1_curve_1_rpm"),
        "fan_extra_1_curve_1_rpm"
    );

    assert_eq!(parse_finite_decimal(" 450.5 "), Some(Decimal::new(4505, 1)));
    assert_eq!(parse_finite_decimal("+1e3"), Some(Decimal::from(1000)));
    assert_eq!(parse_finite_decimal("1.25e+2"), Some(Decimal::from(125)));
    assert_eq!(parse_finite_decimal("NaN"), None);
    assert_eq!(parse_finite_decimal("inf"), None);

    assert_eq!(celsius_text(0), "0");
    assert_eq!(celsius_text(1600), "50");
    assert_eq!(celsius_text(1616), "50.5");
    assert_eq!(celsius_text(1661), "51.90625");
    assert_eq!(celsius_text(1), "0.03125");

    assert_eq!(format_g(0.0), "0");
    assert_eq!(format_g(50.0), "50");
    assert_eq!(format_g(50.25), "50.25");
    assert_eq!(format_g(1050.0), "1050");
    assert_eq!(format_g(1050.125), "1050.12");
    assert_eq!(format_g(123456.0), "123456");
    assert_eq!(format_g(1234567.0), "1.23457e+06");
    assert_eq!(format_g(0.0001), "0.0001");
    assert_eq!(format_g(0.00001), "1e-05");

    // FXP20.12 rounding half-up parity
    assert_eq!(fxp_percent(1638), 40);
    assert_eq!(fxp_percent(3072), 75);
    assert_eq!(fxp_percent(2129), 52);
    assert_eq!(fxp_percent(2621), 64);
    assert_eq!(percent_fxp(50), 2048);
    assert_eq!(percent_fxp(100), 4096);

    // Fan-stop parameter helpers
    let mut entry = [0u8; 52];
    put_u16(&mut entry, 30, 35 * 32);
    put_u16(&mut entry, 32, 45 * 32);
    put_u32(&mut entry, 34, 20_000);
    put_u32(&mut entry, 38, 40_000);
    put_u16(&mut entry, 42, 5);
    put_u16(&mut entry, 44, 5);
    entry[46] = 1;
    assert!(fan_stop_parameters(&entry, 0));
    assert!(fan_stop_accepted(&entry, 0));
    entry[46] = 0xFF;
    assert!(!fan_stop_parameters(&entry, 0));
    assert!(fan_stop_accepted(&entry, 0)); // byte 46 == 0xff still accepted if w44 != 0

    // Clamped quadratic helper
    let mut eq = [0u8; 25];
    eq[0] = 1;
    eq[1] = 2;
    eq[2] = 0xFF;
    put_f32(&mut eq, 3, 900_000.0);
    put_f32(&mut eq, 7, 1_100_000.0);
    put_f32(&mut eq, 11, 1_000_000.0);
    put_f32(&mut eq, 15, -1000.0);
    eq[23] = 2;
    eq[24] = 0xFF;
    let cq = clamped_quadratic(&eq, Some(0), 25, false, 2, 10).unwrap();
    assert_eq!(cq.variable, Some(2));
    assert_eq!(cq.eval(0.0), 1_000_000.0);
    assert_eq!(cq.eval(200.0), 900_000.0);

    // Hardware tested on Blackwell backend
    let fx = SyntheticGb20x::new(0x2B85);
    let img = fx.image("rtx5090.rom");
    let parser = backend(&img, true).unwrap();
    assert!(hardware_tested(&parser, "power_max_w"));
    assert!(hardware_tested(&parser, "fan_2_zero_rpm_high_temp_c"));
    assert!(!hardware_tested(&parser, "connector_1_power_max_w"));
    assert_eq!(experimental_flag(&parser, "power_max_w"), None);
    assert_eq!(experimental_flag(&parser, "connector_1_power_max_w"), Some(true));
}

#[test]
fn field_registry_diagnostics_and_duplicate_conflict() {
    let fx = SyntheticGb20x::new(0x2B85);
    let img = fx.image("rtx5090.rom");
    let parser = backend(&img, true).unwrap();

    let mut reg = FieldRegistry::new();
    reg.register_fn("failing_resolver", |_, _| {
        Err(VbiosError::format("synthetic diagnostic"))
    });
    reg.register_fn("ok_resolver", |_, _| {
        Ok(vec![field("sample_field", "Sample", "W").current_i64(10).build()])
    });
    let out = reg.resolve(&img, &parser).unwrap();
    assert_eq!(out.fields.len(), 1);
    assert_eq!(out.bindings.len(), 1);
    assert_eq!(out.diagnostics.len(), 1);
    assert_eq!(out.diagnostics[0]["resolver"], "failing_resolver");
    assert_eq!(out.diagnostics[0]["code"], "UNSUPPORTED_FORMAT");

    reg.register_fn("dup_resolver", |_, _| {
        Ok(vec![field("sample_field", "Duplicate", "W").current_i64(20).build()])
    });
    let err = reg.resolve(&img, &parser).unwrap_err();
    assert_eq!(err.code, "REGISTRY_CONFLICT");
}

// ---------------------------------------------------------------------------
// 2. Inspect, Normalize, and Normalize Manifest tests
// ---------------------------------------------------------------------------

#[test]
fn inspect_and_normalize_single_and_multi_chain_roms() {
    // Blackwell inspect & normalize
    let gb = SyntheticGb20x::new(0x2B85);
    let gb_img = gb.image("rtx5090.rom");
    let rep = inspect_image(&gb_img);
    assert_eq!(rep["schema_version"], 1);
    assert_eq!(rep["format"], "gb20x-object-directory-v3");
    assert_eq!(rep["pci_device"], "10de:2b85");
    assert_eq!(rep["integrity"]["valid"], true);
    assert_eq!(
        rep["integrity"]["scope"],
        "recognized format integrity; cryptographic signatures unverified"
    );
    assert_eq!(rep["duplicate_chain_count"], 1);
    assert_eq!(rep["capabilities"]["normalize"]["status"], "supported");

    let norm_gb = normalize(&gb_img, None).unwrap();
    assert_eq!(norm_gb.blob(), gb_img.blob());
    assert_eq!(
        normalize(&gb_img, Some(REPRESENTATION_ADA_RELOCATED_V2))
            .unwrap_err()
            .code,
        "UNREVIEWED_RELOCATION_SOURCE"
    );
    assert_eq!(
        normalize(&gb_img, Some("bogus-v9")).unwrap_err().code,
        "UNKNOWN_REPRESENTATION"
    );

    // Ada 2-bank NVGI normalize -> single bank
    let (nvgi_blob, _, _) = build_synthetic_legacy_rom(0x2684, b"95.02.3C.00.01", 2, true, true);
    let nvgi_img = from_bytes(&nvgi_blob, "ada-dual.rom");
    let nvgi_rep = inspect_image(&nvgi_img);
    assert_eq!(nvgi_rep["format"], "pci-bit-npds-v3x");
    assert_eq!(nvgi_rep["duplicate_chain_count"], 2);
    assert_eq!(nvgi_rep["directory"], Value::Null);

    let single = normalize(&nvgi_img, None).unwrap();
    assert_eq!(single.len(), nvgi_blob.len() / 2);
    assert_eq!(single.source_sha256(), nvgi_img.sha256());
    let single_rep = inspect_image(&single);
    assert_eq!(single_rep["duplicate_chain_count"], 1);
    assert_eq!(single_rep["integrity"]["valid"], true);

    // Explicit relocations enforce their real family/pin/verification rules
    for (rep_name, expected_code) in [
        (REPRESENTATION_ADA_RELOCATED_V1, "UNREVIEWED_RELOCATION_SOURCE"),
        (REPRESENTATION_ADA_RELOCATED_V2, "RELOCATION_VERIFICATION_FAILED"),
        (REPRESENTATION_AMPERE_RELOCATED_V1, "UNREVIEWED_RELOCATION_SOURCE"),
        (REPRESENTATION_TURING_E0_END_V1, "UNREVIEWED_RELOCATION_SOURCE"),
    ] {
        let err = normalize(&nvgi_img, Some(rep_name)).unwrap_err();
        assert_eq!(err.code, expected_code);
        let manifest = normalize_manifest(&nvgi_img, &single, Some(rep_name), "ada-dual.rom");
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["operation"], "normalize");
        assert_eq!(manifest["representation"], rep_name);
        assert_eq!(manifest["source_sha256"], nvgi_img.sha256());
        assert_eq!(manifest["output_sha256"], single.sha256());
        assert_eq!(manifest["archival_identity_checked"], false);
    }
    let m_v2 = normalize_manifest(&nvgi_img, &single, Some(REPRESENTATION_ADA_RELOCATED_V2), "src.rom");
    assert!(m_v2["note"].as_str().unwrap().contains("do not recognize"));
    let m_amp = normalize_manifest(&nvgi_img, &single, Some(REPRESENTATION_AMPERE_RELOCATED_V1), "src.rom");
    assert!(m_amp["note"].as_str().unwrap().contains("may not recognize"));
    let m_tur = normalize_manifest(&nvgi_img, &single, Some(REPRESENTATION_TURING_E0_END_V1), "src.rom");
    assert!(m_tur["note"].as_str().unwrap().contains("type-0x70 image"));
}

// ---------------------------------------------------------------------------
// 3. Edit engine: Blackwell repair, validation gates, ordering groups, preservation
// ---------------------------------------------------------------------------

fn make_gb20x_power_registry(row2_max: usize, row7_max: usize, row8_max: usize, row8_def: usize) -> FieldRegistry {
    let mut reg = FieldRegistry::new();
    reg.register_fn("power", move |image, _parser| {
        let read_w = |off: usize| -> f64 {
            f64::from(u32::from_le_bytes(image.blob()[off..off + 4].try_into().unwrap())) / 1000.0
        };
        let cur_max = read_w(row8_max);
        let cur_def = read_w(row8_def);
        let ev = vec![json!({"kind": "reviewed-layout", "format": "GB20x power v40"})];
        Ok(vec![
            field("power_max_w", "Board power ceiling", "W")
                .current_f64(cur_max)
                .bounds_f64(cur_def, 1000.0)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![row2_max, row7_max, row8_max])
                .encoding(Encoding::U32)
                .scale_i64(1000)
                .stored_units("mW")
                .ordering_group("board-power", json!(0), json!(1000.0))
                .extra("policy_indices", json!([2, 7, 8]))
                .build(),
            field("power_default_w", "Board power default", "W")
                .current_f64(cur_def)
                .bounds_f64(100.0, cur_max)
                .editable(true)
                .evidence(ev)
                .offsets(vec![row8_def])
                .encoding(Encoding::U32)
                .scale_i64(1000)
                .stored_units("mW")
                .ordering_group("board-power", json!(0), json!(1000.0))
                .extra("policy_indices", json!([8]))
                .build(),
        ])
    });
    reg
}

#[test]
fn blackwell_edit_plan_joint_bounds_and_preservation_checks() {
    let fx = SyntheticGb20x::new(0x2B85);
    let img = fx.image("rtx5090.rom");
    let reg = make_gb20x_power_registry(
        fx.row_max_offset(2),
        fx.row_max_offset(7),
        fx.row_max_offset(8),
        fx.row_default_offset(8),
    );

    // Dry-run plan raises power_max_w 500 -> 600 W and repairs SHA-384 + checksums
    let planned = edit_with_registries(
        &img,
        &changes_from(json!({"power_max_w": 600})),
        true,
        Some(&reg),
        Some(&reg),
    )
    .expect("plan power_max_w=600");
    assert_eq!(planned.manifest["operation"], "plan");
    assert_eq!(planned.manifest["changed_object_ids"], json!([0x13]));
    assert_eq!(planned.manifest["preservation"]["factory_defaults"], true);
    assert_eq!(planned.manifest["integrity"]["valid"], true);
    assert!(planned.manifest["integrity_repairs"].as_array().unwrap().len() >= 3);
    assert_eq!(planned.manifest["affected_fields"].as_array().unwrap().len(), 1);
    assert_eq!(planned.manifest["affected_fields"][0]["before"], 500.0);
    assert_eq!(planned.manifest["affected_fields"][0]["after"], 600.0);

    // Joint ordering-group edit: raise power_default_w to 550 W AND power_max_w to 600 W simultaneously!
    let joint_ok = edit_with_registries(
        &img,
        &changes_from(json!({"power_default_w": 550, "power_max_w": 600})),
        false,
        Some(&reg),
        Some(&reg),
    )
    .expect("joint raise default=550, max=600");
    assert_eq!(joint_ok.manifest["operation"], "edit");
    assert_eq!(joint_ok.manifest["preservation"]["factory_defaults"], false);
    assert_eq!(
        joint_ok.manifest["preservation"]["changed_rated_defaults"],
        json!(["power_default_w"])
    );

    // Joint ordering-group violation: default 620 > max 600 -> OUT_OF_BOUNDS
    let joint_bad = edit_with_registries(
        &img,
        &changes_from(json!({"power_default_w": 620, "power_max_w": 600})),
        true,
        Some(&reg),
        Some(&reg),
    )
    .unwrap_err();
    assert_eq!(joint_bad.code, "OUT_OF_BOUNDS");
    assert!(joint_bad.details["joint_fields"].as_array().unwrap().len() == 2);

    // Non-canonical extension trying to modify default_raw without canonical binding -> FACTORY_DEFAULT_CHANGED
    // (or INVALID_FIELD_EVIDENCE if using reviewed key `power_default_w` with non-canonical binding!)
    let mut rogue = FieldRegistry::new();
    let row8_def = fx.row_default_offset(8);
    rogue.register_fn("rogue", move |image, _| {
        let cur = f64::from(u32::from_le_bytes(
            image.blob()[row8_def..row8_def + 4].try_into().unwrap(),
        )) / 1000.0;
        Ok(vec![field("sneaky_default_w", "Sneaky", "W")
            .current_f64(cur)
            .bounds_f64(100.0, 500.0)
            .editable(true)
            .evidence(vec![json!({"kind": "custom"})])
            .offsets(vec![row8_def])
            .encoding(Encoding::U32)
            .scale_i64(1000)
            .build()])
    });
    let err = edit_with_registries(
        &img,
        &changes_from(json!({"sneaky_default_w": 475})),
        true,
        Some(&rogue),
        Some(&reg),
    )
    .unwrap_err();
    assert_eq!(err.code, "FACTORY_DEFAULT_CHANGED");

    // Basic input validation errors
    assert_eq!(
        edit_with_registries(
            &img,
            &changes_from(json!({"unknown_xyz": 1})),
            true,
            Some(&reg),
            Some(&reg)
        )
        .unwrap_err()
        .code,
        "UNKNOWN_FIELD"
    );
    assert_eq!(
        edit_with_registries(
            &img,
            &changes_from(json!({"power_max_w": true})),
            true,
            Some(&reg),
            Some(&reg)
        )
        .unwrap_err()
        .code,
        "INVALID_VALUE"
    );
    assert_eq!(
        edit_with_registries(
            &img,
            &changes_from(json!({"power_max_w": 1500})),
            true,
            Some(&reg),
            Some(&reg)
        )
        .unwrap_err()
        .code,
        "OUT_OF_BOUNDS"
    );
    assert_eq!(
        edit_with_registries(
            &img,
            &changes_from(json!({"power_max_w": "500.0005"})),
            true,
            Some(&reg),
            Some(&reg)
        )
        .unwrap_err()
        .code,
        "UNREPRESENTABLE_VALUE"
    );
}

#[test]
fn separate_edit_dependent_conflicting_layout_companion_and_follower_gates() {
    let fx = SyntheticGb20x::new(0x2B85);
    let img = fx.image("rtx5090.rom");
    let scratch = fx.scratch_offset;
    let factory_entry = fx.factory_offset + 7;

    let mut reg = FieldRegistry::new();
    reg.register_fn("gates", move |image, _| {
        let ev = vec![json!({"kind": "synthetic-review"})];
        let s0 = u32::from_le_bytes(image.blob()[scratch..scratch + 4].try_into().unwrap());
        let flag = image.blob()[factory_entry];
        let khz = i32::from_le_bytes(image.blob()[factory_entry + 1..factory_entry + 5].try_into().unwrap());
        let eff_mhz = if flag == 1 { khz / 1000 } else { 0 };

        let mut factory_layout = Vec::new();
        for mhz in -100..=100i64 {
            let chunk = if mhz == 0 {
                vec![0, 0, 0, 0, 0]
            } else {
                let b = ((mhz as i32) * 1000).to_le_bytes();
                vec![1, b[0], b[1], b[2], b[3]]
            };
            factory_layout.push((mhz, vec![chunk]));
        }

        Ok(vec![
            // Followers + capped + companion
            field("scratch_limit_w", "Scratch limit", "W")
                .current_f64(f64::from(s0) / 1000.0)
                .bounds_f64(100.0, 1000.0)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch])
                .encoding(Encoding::U32)
                .scale_i64(1000)
                .stored_units("mW")
                .followers(vec![scratch + 4])
                .capped(vec![scratch + 8])
                .companion(vec![(None, vec![(scratch + 16, vec![0xAA, 0xBB])])])
                .build(),
            // Overlapping alias at same offset (tests CONFLICTING_FIELDS)
            field("dram_max_table_mhz", "DRAM max table", "table MHz")
                .current_i64(1000)
                .bounds_i64(0, 5000)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 24])
                .encoding(Encoding::I16)
                .scale_i64(1)
                .build(),
            field("memory_offset_max_mhz", "Memory offset ceiling", "MHz")
                .current_i64(2000)
                .bounds_i64(0, 10000)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 24])
                .encoding(Encoding::I16)
                .scale(Decimal::new(5, 1))
                .build(),
            // Layout <xi factory clock write
            field("factory_gpc_offset_mhz", "Factory GPC offset", "MHz")
                .current_i64(i64::from(eff_mhz))
                .bounds_i64(-100, 100)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![factory_entry])
                .encoding(Encoding::PadI32)
                .scale_i64(1)
                .stored_units("kHz")
                .value_semantics("stored-factory-gpc-offset")
                .layout(factory_layout)
                .build(),
            // Switch + dependent field (`depends_on`)
            field("perf_cf_util_policy", "PERF_CF switch", "flag")
                .current_i64(0)
                .bounds_i64(0, 1)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 32])
                .encoding(Encoding::U8)
                .build(),
            field("perf_cf_gpc_target_pct", "PERF_CF GPC target", "%")
                .current_i64(40)
                .bounds_i64(10, 99)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 36])
                .encoding(Encoding::U8)
                .depends_on("perf_cf_util_policy", json!(1))
                .build(),
            // Separate-edit fixtures
            field("nvvdd_rel_alt_follow_ov", "Follow OV", "flag")
                .current_i64(0)
                .bounds_i64(0, 1)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 40])
                .encoding(Encoding::U8)
                .build(),
            field("nvvdd_rel_equation_max_mv", "NVVDD REL max", "mV")
                .current_i64(1050)
                .bounds_i64(850, 1200)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 44])
                .encoding(Encoding::F32)
                .scale_i64(1000)
                .build(),
            field("fan_channels", "Fan channels", "channels")
                .current_i64(1)
                .bounds_i64(1, 2)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 48])
                .encoding(Encoding::U8)
                .build(),
            field("fan_1_max_rpm", "Fan 1 max RPM", "RPM")
                .current_i64(3000)
                .bounds_i64(1000, 5000)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 52])
                .encoding(Encoding::U16)
                .extra("fan_channel", json!(0))
                .build(),
            field("fan_zero_rpm", "Zero RPM", "flag")
                .current_i64(1)
                .bounds_i64(0, 1)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 56])
                .encoding(Encoding::U8)
                .companion(vec![(Some(0), vec![(scratch + 100, vec![0; 17])])])
                .build(),
            field("fan_closed_loop", "Closed loop", "flag")
                .current_i64(1)
                .bounds_i64(0, 1)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 58])
                .encoding(Encoding::U8)
                .build(),
            field("fan_1_zero_rpm_high_temp_c", "Zero RPM high temp", "C")
                .current_f64(45.0)
                .bounds_f64(20.0, 90.0)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 102])
                .encoding(Encoding::U16)
                .scale_i64(32)
                .value_semantics(ZERO_RPM_PAIR_SEMANTICS[1])
                .build(),
            field("nvvdd_vmin_mv", "NVVDD VMIN", "mV")
                .current_i64(700)
                .bounds_i64(500, 1000)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 60])
                .encoding(Encoding::F32)
                .scale_i64(1000)
                .value_semantics(VMIN_SEMANTICS)
                .companion(vec![(None, vec![(scratch + 140, vec![1, 2, 3])])])
                .build(),
            field("nvvdd_vmin_fixed", "NVVDD VMIN fixed", "flag")
                .current_i64(1)
                .bounds_i64(0, 1)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 64])
                .encoding(Encoding::U8)
                .value_semantics(VMIN_FIXED_SEMANTICS)
                .build(),
            field("runtime_voltage_offsets", "Runtime hooks", "flag")
                .current_i64(0)
                .bounds_i64(0, 1)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 68])
                .encoding(Encoding::U8)
                .value_semantics(RUNTIME_OFFSETS_SEMANTICS)
                .build(),
            field("gpc_curve_offset_mhz", "GPC curve offset", "MHz")
                .current_i64(0)
                .bounds_i64(-500, 500)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 72])
                .encoding(Encoding::I16)
                .build(),
            field("locked_field", "Locked", "W")
                .current_i64(100)
                .editable(false)
                .evidence(ev)
                .build(),
        ])
    });

    // 1. Raise scratch_limit_w (450 -> 550): follower (300) raises to 550, capped (400) stays 400, companion written!
    let raised = edit_with_registries(
        &img,
        &changes_from(json!({"scratch_limit_w": 550})),
        false,
        Some(&reg),
        Some(&reg),
    )
    .expect("raise scratch_limit_w");
    assert_eq!(
        u32::from_le_bytes(raised.blob()[scratch + 4..scratch + 8].try_into().unwrap()),
        550_000
    );
    assert_eq!(
        u32::from_le_bytes(raised.blob()[scratch + 8..scratch + 12].try_into().unwrap()),
        400_000
    );
    assert_eq!(&raised.blob()[scratch + 16..scratch + 18], &[0xAA, 0xBB]);

    // 2. Lower scratch_limit_w (450 -> 250): BOTH follower (300) and capped (400) are capped to 250!
    let lowered = edit_with_registries(
        &img,
        &changes_from(json!({"scratch_limit_w": 250})),
        false,
        Some(&reg),
        Some(&reg),
    )
    .expect("lower scratch_limit_w");
    assert_eq!(
        u32::from_le_bytes(lowered.blob()[scratch + 4..scratch + 8].try_into().unwrap()),
        250_000
    );
    assert_eq!(
        u32::from_le_bytes(lowered.blob()[scratch + 8..scratch + 12].try_into().unwrap()),
        250_000
    );

    // 3. Layout <xi write for factory_gpc_offset_mhz = +45 MHz
    let fact = edit_with_registries(
        &img,
        &changes_from(json!({"factory_gpc_offset_mhz": 45})),
        false,
        Some(&reg),
        Some(&reg),
    )
    .expect("factory_gpc_offset_mhz=45");
    assert_eq!(fact.blob()[factory_entry], 1);
    assert_eq!(
        i32::from_le_bytes(fact.blob()[factory_entry + 1..factory_entry + 5].try_into().unwrap()),
        45_000
    );
    assert_eq!(fact.manifest["edits"][0]["stored_units"], "layout byte");

    // 4. CONFLICTING_FIELDS (overlapping offset)
    assert_eq!(
        edit_with_registries(
            &img,
            &changes_from(json!({"dram_max_table_mhz": 1500, "memory_offset_max_mhz": 3000})),
            true,
            Some(&reg),
            Some(&reg),
        )
        .unwrap_err()
        .code,
        "CONFLICTING_FIELDS"
    );

    // 5. DEPENDENT_FIELD_DISABLED
    assert_eq!(
        edit_with_registries(
            &img,
            &changes_from(json!({"perf_cf_gpc_target_pct": 55})),
            true,
            Some(&reg),
            Some(&reg),
        )
        .unwrap_err()
        .code,
        "DEPENDENT_FIELD_DISABLED"
    );

    // 6. All SEPARATE_EDIT_REQUIRED gates
    for req in [
        json!({"nvvdd_rel_alt_follow_ov": 1, "nvvdd_rel_equation_max_mv": 1100}),
        json!({"fan_channels": 2, "fan_1_max_rpm": 3200}),
        json!({"fan_zero_rpm": 0, "fan_closed_loop": 0}),
        json!({"runtime_voltage_offsets": 1, "gpc_curve_offset_mhz": 50}),
        json!({"nvvdd_vmin_fixed": 0, "nvvdd_vmin_mv": 750}),
        json!({"nvvdd_vmin_mv": 750, "gpc_curve_offset_mhz": 50}),
        json!({"fan_zero_rpm": 0, "fan_1_zero_rpm_high_temp_c": 50}),
    ] {
        let err = edit_with_registries(&img, &changes_from(req.clone()), true, Some(&reg), Some(&reg)).unwrap_err();
        assert_eq!(err.code, "SEPARATE_EDIT_REQUIRED", "for request {req}");
    }

    // 7. FIELD_READ_ONLY cannot be bypassed by a custom registry unlocking a reviewed key
    let mut unlock_attempt = FieldRegistry::new();
    unlock_attempt.register_fn("unlock", move |_, _| {
        Ok(vec![field("locked_field", "Unlocked?", "W")
            .current_i64(100)
            .bounds_i64(0, 200)
            .editable(true)
            .evidence(vec![json!({"kind": "custom"})])
            .offsets(vec![scratch + 80])
            .encoding(Encoding::U8)
            .build()])
    });
    assert_eq!(
        edit_with_registries(
            &img,
            &changes_from(json!({"locked_field": 120})),
            true,
            Some(&unlock_attempt),
            Some(&reg),
        )
        .unwrap_err()
        .code,
        "FIELD_READ_ONLY"
    );
}

#[test]
fn zero_rpm_above_curve_and_rel_above_alt_refusals() {
    let fx = SyntheticGb20x::new(0x2B85);
    let img = fx.image("rtx5090.rom");
    let p0 = fx.fan_p0_offset();
    let rel_eq = fx.vfe_eq_offset(0);

    let mut reg = FieldRegistry::new();
    reg.register_fn("fan_and_rail", move |image, _| {
        let ev = vec![json!({"kind": "reviewed"})];
        let upper_raw = u16::from_le_bytes([image.blob()[p0 + 32], image.blob()[p0 + 33]]);
        let rel_uv = f32::from_le_bytes(image.blob()[rel_eq + 7..rel_eq + 11].try_into().unwrap());
        Ok(vec![
            field("fan_1_zero_rpm_high_temp_c", "Fan 1 zero RPM high", "C")
                .current_f64(f64::from(upper_raw) / 32.0)
                .bounds_f64(36.0, 90.0)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![p0 + 32])
                .encoding(Encoding::U16)
                .scale_i64(32)
                .value_semantics(ZERO_RPM_PAIR_SEMANTICS[1])
                .extra("fan_policy", json!(0))
                .build(),
            field("nvvdd_rel_fixed_mv", "NVVDD REL fixed", "mV")
                .current_f64(f64::from(rel_uv) / 1000.0)
                .bounds_f64(850.0, 1200.0)
                .editable(true)
                .evidence(ev)
                .offsets(vec![rel_eq + 3, rel_eq + 7, rel_eq + 11])
                .encoding(Encoding::F32)
                .scale_i64(1000)
                .value_semantics("stored-fixed-equation-value")
                .build(),
        ])
    });

    // Zero-RPM upper 60 C > curve point 1 (50 C) -> ZERO_RPM_ABOVE_CURVE
    let zerr = edit_with_registries(
        &img,
        &changes_from(json!({"fan_1_zero_rpm_high_temp_c": 60})),
        true,
        Some(&reg),
        Some(&reg),
    )
    .unwrap_err();
    assert_eq!(zerr.code, "ZERO_RPM_ABOVE_CURVE");
    assert_eq!(zerr.details["field"], "fan_1_zero_rpm_high_temp_c");
    assert_eq!(zerr.details["fan_policies"], json!([0]));

    // Raising NVVDD REL to 1150 mV > ALT (1100 mV) -> OUT_OF_BOUNDS via rel_above_alt!
    let verr = edit_with_registries(
        &img,
        &changes_from(json!({"nvvdd_rel_fixed_mv": 1150})),
        true,
        Some(&reg),
        Some(&reg),
    )
    .unwrap_err();
    assert_eq!(verr.code, "OUT_OF_BOUNDS");
    assert!(verr.message.contains("REL above ALT"));
}

#[test]
fn table_rom_multi_chain_checksum_repair_tail_protection_and_ampere_zero_collapse() {
    // 1. Multi-chain Ada NVGI edit writes across both chains and keeps duplicate chains identical!
    let (blob, gpc_max_abs, data_end_abs) = build_synthetic_legacy_rom(0x2684, b"95.02.3C.00.01", 2, true, true);
    let img = from_bytes(&blob, "ada-2bank.rom");
    let mut reg = FieldRegistry::new();
    reg.register_fn("clocks", move |image, parser| {
        let RomBackend::Table(table) = parser else {
            return Ok(Vec::new());
        };
        let offsets = table.copy_offsets(gpc_max_abs, 2)?;
        let cur = i16::from_le_bytes([image.blob()[gpc_max_abs], image.blob()[gpc_max_abs + 1]]);
        Ok(vec![field("gpc_offset_max_mhz", "GPC max", "MHz")
            .current_i64(i64::from(cur))
            .bounds_i64(0, 5000)
            .editable(true)
            .evidence(vec![json!({"kind": "reviewed"})])
            .offsets(offsets)
            .encoding(Encoding::I16)
            .build()])
    });

    let edited = edit_with_registries(
        &img,
        &changes_from(json!({"gpc_offset_max_mhz": 1500})),
        false,
        Some(&reg),
        Some(&reg),
    )
    .expect("2-bank Ada edit");
    assert_eq!(edited.manifest["integrity"]["valid"], true);
    assert_eq!(edited.manifest["integrity"]["duplicate_image_chains_identical"], true);
    assert_eq!(edited.manifest["integrity_repairs"].as_array().unwrap().len(), 2);

    // 2. Overlapping checksum tail -> CONFLICTING_FIELDS
    let mut tail_reg = FieldRegistry::new();
    let tail_at = data_end_abs - 4;
    tail_reg.register_fn("tail_overlap", move |_, _| {
        Ok(vec![field("bad_tail_field", "Bad", "raw")
            .current_i64(255)
            .bounds_i64(0, 255)
            .editable(true)
            .evidence(vec![json!({"kind": "custom"})])
            .offsets(vec![tail_at])
            .encoding(Encoding::U8)
            .build()])
    });
    let terr = edit_with_registries(
        &img,
        &changes_from(json!({"bad_tail_field": 1})),
        true,
        Some(&tail_reg),
        None,
    )
    .unwrap_err();
    assert_eq!(terr.code, "CONFLICTING_FIELDS");

    // 3. Unpadded data image -> UNSUPPORTED_CHECKSUM_LAYOUT
    let (unpadded_blob, unpadded_gpc, _) = build_synthetic_legacy_rom(0x2684, b"95.02.3C.00.01", 1, false, false);
    let unpadded_img = from_bytes(&unpadded_blob, "ada-unpadded.rom");
    let mut unpadded_reg = FieldRegistry::new();
    unpadded_reg.register_fn("clocks", move |image, _| {
        let cur = i16::from_le_bytes([image.blob()[unpadded_gpc], image.blob()[unpadded_gpc + 1]]);
        Ok(vec![field("gpc_offset_max_mhz", "GPC max", "MHz")
            .current_i64(i64::from(cur))
            .bounds_i64(0, 5000)
            .editable(true)
            .evidence(vec![json!({"kind": "reviewed"})])
            .offsets(vec![unpadded_gpc])
            .encoding(Encoding::I16)
            .build()])
    });
    let uerr = edit_with_registries(
        &unpadded_img,
        &changes_from(json!({"gpc_offset_max_mhz": 1500})),
        true,
        Some(&unpadded_reg),
        None,
    )
    .unwrap_err();
    assert_eq!(uerr.code, "UNSUPPORTED_CHECKSUM_LAYOUT");

    // 4. Ampere clock range collapse to 0..0 -> OUT_OF_BOUNDS
    let (amp_blob, amp_gpc_max, _) = build_synthetic_legacy_rom(0x2204, b"94.02.42.00.01", 1, false, true);
    let amp_img = from_bytes(&amp_blob, "rtx3090.rom");
    let amp_gpc_min = amp_gpc_max - 2;
    let mut amp_reg = FieldRegistry::new();
    amp_reg.register_fn("amp_clocks", move |image, _| {
        let lo = i16::from_le_bytes([image.blob()[amp_gpc_min], image.blob()[amp_gpc_min + 1]]);
        let hi = i16::from_le_bytes([image.blob()[amp_gpc_max], image.blob()[amp_gpc_max + 1]]);
        Ok(vec![
            field("gpc_offset_min_mhz", "GPC min", "MHz")
                .current_i64(i64::from(lo))
                .bounds_i64(-1000, 0)
                .editable(true)
                .evidence(vec![json!({"kind": "reviewed"})])
                .offsets(vec![amp_gpc_min])
                .encoding(Encoding::I16)
                .build(),
            field("gpc_offset_max_mhz", "GPC max", "MHz")
                .current_i64(i64::from(hi))
                .bounds_i64(0, 5000)
                .editable(true)
                .evidence(vec![json!({"kind": "reviewed"})])
                .offsets(vec![amp_gpc_max])
                .encoding(Encoding::I16)
                .build(),
        ])
    });
    let cerr = edit_with_registries(
        &amp_img,
        &changes_from(json!({"gpc_offset_min_mhz": 0, "gpc_offset_max_mhz": 0})),
        true,
        Some(&amp_reg),
        None,
    )
    .unwrap_err();
    assert_eq!(cerr.code, "OUT_OF_BOUNDS");
    assert!(cerr.message.contains("collapse to 0..0"));
}

// ---------------------------------------------------------------------------
// 4. Atomic save() + rollback + loader sidecar tests
// ---------------------------------------------------------------------------

#[test]
fn atomic_save_no_overwrite_source_checks_and_loader_helpers() {
    let tmp = TestTempDir::new("save");
    let fx = SyntheticGb20x::new(0x2B85);
    let src_path = tmp.path().join("stock.rom");
    fs::write(&src_path, &fx.blob).unwrap();

    let loaded = load(&src_path).unwrap();
    let reg = make_gb20x_power_registry(
        fx.row_max_offset(2),
        fx.row_max_offset(7),
        fx.row_max_offset(8),
        fx.row_default_offset(8),
    );
    let result = edit_with_registries(
        &loaded,
        &changes_from(json!({"power_max_w": 550})),
        false,
        Some(&reg),
        Some(&reg),
    )
    .unwrap();

    // 1. Refuse overwriting source ROM (even via ./stock.rom)
    assert_eq!(save(&result, &src_path, None).unwrap_err().code, "SOURCE_OVERWRITE");
    assert_eq!(
        save(&result, tmp.path().join(".").join("stock.rom"), None)
            .unwrap_err()
            .code,
        "SOURCE_OVERWRITE"
    );

    // 2. Clean save writes both ROM and .rom.json manifest
    let out_path = tmp.path().join("edited.rom");
    let pub_info = save(&result, &out_path, None).unwrap();
    assert_eq!(pub_info.schema_version, 1);
    assert_eq!(pub_info.sha256, result.image.sha256());
    let json_path = tmp.path().join("edited.rom.json");
    assert_eq!(pub_info.manifest.as_deref(), Some(json_path.to_str().unwrap()));
    assert_eq!(fs::read(&out_path).unwrap(), result.blob());
    let saved_manifest: Value = serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(saved_manifest["output"], out_path.to_str().unwrap());
    assert_eq!(saved_manifest["output_sha256"], result.image.sha256());

    // 3. Refuse overwriting existing ROM or existing .json
    assert_eq!(save(&result, &out_path, None).unwrap_err().code, "OUTPUT_EXISTS");
    let out2 = tmp.path().join("preexisting_json.rom");
    fs::write(tmp.path().join("preexisting_json.rom.json"), b"{}").unwrap();
    assert_eq!(save(&result, &out2, None).unwrap_err().code, "OUTPUT_EXISTS");
    assert!(!out2.exists());

    // 4. Refuse dangling symlink
    #[cfg(unix)]
    {
        let link = tmp.path().join("dangling.rom");
        std::os::unix::fs::symlink(tmp.path().join("does-not-exist.rom"), &link).unwrap();
        assert_eq!(save(&result, &link, None).unwrap_err().code, "OUTPUT_EXISTS");
    }

    // 5. Refuse if original source changed on disk since load()
    let mut mutated = fx.blob.clone();
    mutated[0] ^= 0xFF;
    fs::write(&src_path, &mutated).unwrap();
    let out3 = tmp.path().join("after_change.rom");
    assert_eq!(save(&result, &out3, None).unwrap_err().code, "SOURCE_CHANGED");
    assert!(!out3.exists());

    // 6. Loader sidecar helpers (`loader_outputs`, `loader_path`, `save_with_loaders`)
    assert_eq!(
        loader_outputs(&json!({"pci_device": "10de:1e04"})),
        vec![
            ("-loader.bin", None),
            ("-loader-e0end.bin", Some(REPRESENTATION_TURING_E0_END_V1)),
        ]
    );
    assert_eq!(
        loader_outputs(&json!({"pci_device": "10de:2204"})),
        vec![("-loader.bin", Some(REPRESENTATION_AMPERE_RELOCATED_V1))]
    );
    assert_eq!(
        loader_outputs(&json!({"pci_device": "10de:2684"})),
        vec![("-loader.bin", Some(REPRESENTATION_ADA_RELOCATED_V2))]
    );
    assert_eq!(loader_outputs(&json!({"pci_device": "10de:2b85"})), vec![]);
    assert_eq!(loader_outputs(&json!({"pci_device": "10de:20b0"})), vec![]); // GA100 excluded
    assert_eq!(
        loader_path(Path::new("/a/b/mod.rom"), "-loader.bin"),
        PathBuf::from("/a/b/mod-loader.bin")
    );

    // Pre-existing -loader.bin triggers LOADER_OUTPUT_EXISTS before writing the main copy
    let ada_tmp_path = tmp.path().join("ada_mod.rom");
    fs::write(tmp.path().join("ada_mod-loader.bin"), b"old").unwrap();
    let mem_img = from_bytes(&fx.blob, "mem.rom");
    let mem_res = edit_with_registries(
        &mem_img,
        &changes_from(json!({"power_max_w": 550})),
        false,
        Some(&reg),
        Some(&reg),
    )
    .unwrap();
    let lerr = save_with_loaders(&mem_res, &json!({"pci_device": "10de:2684"}), &ada_tmp_path).unwrap_err();
    assert_eq!(lerr.code, "LOADER_OUTPUT_EXISTS");
    assert!(!ada_tmp_path.exists());
}

// ---------------------------------------------------------------------------
// 5. Transfer (`import_fields`) tests
// ---------------------------------------------------------------------------

#[test]
fn transfer_regex_helpers_match_python_patterns() {
    assert!(is_fan_curve_key("fan_1_min_rpm"));
    assert!(is_fan_curve_key("fan_4_max_pct"));
    assert!(is_fan_curve_key("fan_2_curve_3_temp_c"));
    assert!(is_fan_curve_key("fan_extra_7_curve_1_pct"));
    assert!(!is_fan_curve_key("fan_channels"));
    assert!(!is_fan_curve_key("fan_zero_rpm"));
    assert!(!is_fan_curve_key("fan_1_zero_rpm_high_temp_c"));
    assert!(!is_fan_curve_key("fan_extra_1_min_rpm"));

    assert_eq!(
        zero_rpm_pair_set("fan_1_zero_rpm_low_temp_c").as_deref(),
        Some("fan-zero-rpm-fan_1")
    );
    assert_eq!(
        zero_rpm_pair_set("fan_extra_3_zero_rpm_high_temp_c").as_deref(),
        Some("fan-zero-rpm-fan_extra_3")
    );
    assert_eq!(zero_rpm_pair_set("fan_1_zero_rpm_high_power_w"), None);
}

#[test]
fn transfer_import_sections_warnings_holding_and_iterative_rollback() {
    let target_fx = SyntheticGb20x::new(0x2C02); // RTX 5080
    let mut donor_fx = SyntheticGb20x::new(0x2B85); // RTX 5090 (same family, different device)
                                                    // Donor has power_max_w = 575 W, power_default_w = 525 W, max_operating_temp_c = 88 C,
                                                    // and fan_1_zero_rpm_high_temp_c = 60 C (which breaks ZERO_RPM_ABOVE_CURVE on target whose curve point 1 is 50 C!)
    let d_r2 = donor_fx.row_max_offset(2);
    let d_r7 = donor_fx.row_max_offset(7);
    let d_r8 = donor_fx.row_max_offset(8);
    let d_def = donor_fx.row_default_offset(8);
    put_u32(&mut donor_fx.blob, d_r2, 575_000);
    put_u32(&mut donor_fx.blob, d_r7, 575_000);
    put_u32(&mut donor_fx.blob, d_r8, 575_000);
    put_u32(&mut donor_fx.blob, d_def, 525_000);
    let donor_p0 = donor_fx.fan_p0_offset();
    put_u16(&mut donor_fx.blob, donor_p0 + 32, 60 * 32);
    donor_fx.seal();

    let target = target_fx.image("target-5080.rom");
    let donor = donor_fx.image("donor-5090.rom");

    // 1. INVALID_SECTIONS
    assert_eq!(
        import_fields_with_registries(&target, &donor, &[], false, true, None, None)
            .unwrap_err()
            .code,
        "INVALID_SECTIONS"
    );
    assert_eq!(
        import_fields_with_registries(&target, &donor, &["advanced"], false, true, None, None)
            .unwrap_err()
            .code,
        "INVALID_SECTIONS"
    );

    // 2. FAMILY_MISMATCH (GB20x vs Ada)
    let (ada_blob, _, _) = build_synthetic_legacy_rom(0x2684, b"95.02.3C.00.01", 1, false, true);
    let ada_img = from_bytes(&ada_blob, "ada.rom");
    assert_eq!(
        import_fields_with_registries(&target, &ada_img, &["power"], false, true, None, None)
            .unwrap_err()
            .code,
        "FAMILY_MISMATCH"
    );

    // 3. Full transfer with DIFFERENT_DEVICE warning, PRODUCT_KEYS skip, BOARD_KEYS skip,
    //    opt_in skip, dependent set held_back, AND iterative rollback of a refused unit!
    let r2_max = target_fx.row_max_offset(2);
    let r7_max = target_fx.row_max_offset(7);
    let r8_max = target_fx.row_max_offset(8);
    let r8_def = target_fx.row_default_offset(8);
    let p0 = target_fx.fan_p0_offset();
    let scratch = target_fx.scratch_offset;

    let mut reg = FieldRegistry::new();
    reg.register_fn("transfer_suite", move |image, _| {
        let ev = vec![json!({"kind": "reviewed"})];
        let read_w = |off: usize| -> f64 {
            f64::from(u32::from_le_bytes(image.blob()[off..off + 4].try_into().unwrap())) / 1000.0
        };
        let cur_max = read_w(r8_max);
        let cur_def = read_w(r8_def);
        let upper_raw = u16::from_le_bytes([image.blob()[p0 + 32], image.blob()[p0 + 33]]);
        let is_donor = cur_max > 510.0;
        Ok(vec![
            field("power_max_w", "Board power ceiling", "W")
                .current_f64(cur_max)
                .bounds_f64(cur_def, 1000.0)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![r2_max, r7_max, r8_max])
                .encoding(Encoding::U32)
                .scale_i64(1000)
                .stored_units("mW")
                .ordering_group("board-power", json!(0), json!(1000.0))
                .extra("policy_indices", json!([2, 7, 8]))
                .build(),
            field("power_default_w", "Board power default", "W")
                .current_f64(cur_def)
                .bounds_f64(100.0, cur_max)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![r8_def])
                .encoding(Encoding::U32)
                .scale_i64(1000)
                .stored_units("mW")
                .ordering_group("board-power", json!(0), json!(1000.0))
                .extra("policy_indices", json!([8]))
                .build(),
            // Product-specific key: skipped as `product_specific`
            field("max_operating_temp_c", "Max operating temp", "C")
                .current_i64(if is_donor { 88 } else { 84 })
                .bounds_i64(70, 95)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch])
                .encoding(Encoding::U16)
                .value_semantics(MAX_TEMP_SEMANTICS)
                .build(),
            // Board-specific key: skipped as `board_specific`
            field("fan_channels", "Fan channels", "channels")
                .current_i64(if is_donor { 3 } else { 1 })
                .bounds_i64(1, 4)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 4])
                .encoding(Encoding::U8)
                .build(),
            // Zero-RPM upper temp: fails edit() with ZERO_RPM_ABOVE_CURVE, so iterative rollback drops it
            // while keeping the valid power_max_w + power_default_w unit!
            field("fan_1_zero_rpm_high_temp_c", "Fan 1 zero RPM high", "C")
                .current_f64(f64::from(upper_raw) / 32.0)
                .bounds_f64(36.0, 90.0)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![p0 + 32])
                .encoding(Encoding::U16)
                .scale_i64(32)
                .value_semantics(ZERO_RPM_PAIR_SEMANTICS[1])
                .extra("fan_policy", json!(0))
                .build(),
            // Opt-in zero-RPM switch differing in donor -> appears in `partners` lifting list!
            field("fan_zero_rpm", "Zero RPM", "flag")
                .current_i64(if is_donor { 0 } else { 1 })
                .bounds_i64(0, 1)
                .editable(true)
                .opt_in(true)
                .evidence(ev.clone())
                .offsets(vec![p0 + FAN_POLICY_FLAG_OFFSET])
                .encoding(Encoding::U8)
                .build(),
            // Ordering group where one partner is opt-in -> holds back the non-opt-in partner!
            field("slot_power_max_w", "Slot power max", "W")
                .current_i64(if is_donor { 90 } else { 75 })
                .bounds_i64(50, 150)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch + 8])
                .encoding(Encoding::U32)
                .ordering_group("slot-power", json!(0), json!(150))
                .build(),
            field("slot_power_rated_w", "Slot power rated", "W")
                .current_i64(if is_donor { 80 } else { 66 })
                .bounds_i64(50, 150)
                .editable(true)
                .opt_in(true)
                .evidence(ev)
                .offsets(vec![scratch + 12])
                .encoding(Encoding::U32)
                .ordering_group("slot-power", json!(0), json!(150))
                .build(),
        ])
    });

    let (report, result) = import_fields_with_registries(
        &target,
        &donor,
        &["power", "fans"],
        false,
        false,
        Some(&reg),
        Some(&reg),
    )
    .expect("import_fields");

    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["note"], TRANSFER_NOTE);
    assert_eq!(report["warnings"][0]["code"], "DIFFERENT_DEVICE");
    assert_eq!(
        report["changes"],
        json!({"power_max_w": 575.0, "power_default_w": 525.0})
    );
    assert!(result.is_some());

    let skipped = report["skipped"].as_array().unwrap();
    let find_skip = |k: &str| skipped.iter().find(|e| e["field"] == k).unwrap();
    assert_eq!(find_skip("max_operating_temp_c")["reason"], "product_specific");
    assert_eq!(find_skip("fan_channels")["reason"], "board_specific");
    assert_eq!(find_skip("slot_power_rated_w")["reason"], "opt_in");
    assert_eq!(find_skip("slot_power_max_w")["reason"], "held_back");
    assert_eq!(find_skip("slot_power_max_w")["partners"], json!(["slot_power_rated_w"]));
    let fan_refused = find_skip("fan_1_zero_rpm_high_temp_c");
    assert_eq!(fan_refused["reason"], "refused");
    assert_eq!(fan_refused["code"], "ZERO_RPM_ABOVE_CURVE");
    assert_eq!(fan_refused["partners"], json!(["fan_zero_rpm"]));

    // Identical donor -> nothing applied, nothing_to_import_error carries report
    let (same_rep, same_res) =
        import_fields_with_registries(&target, &target, IMPORT_SECTIONS, false, true, Some(&reg), Some(&reg)).unwrap();
    assert!(same_res.is_none());
    assert!(same_rep["applied"].as_array().unwrap().is_empty());
    let nti = nothing_to_import_error(same_rep.clone());
    assert_eq!(nti.code, CODE_NOTHING_TO_IMPORT);
    assert_eq!(nti.details["schema_version"], 1);
    assert_eq!(sha256_hex(target.blob()), target.sha256());

    // Sanity check default_registry compiles and runs cleanly
    let def_reg = default_registry();
    let _ = inspect_image_with(&target, &def_reg);
}

#[test]
fn transfer_per_chip_vmin_handling() {
    let fx = SyntheticGb20x::new(0x2B85);
    let donor = fx.image("donor.rom");
    let scratch = fx.scratch_offset;

    // Target has fixed VMIN (800 mV, vmin_fixed=1); donor has stock per-chip VMIN (current=null, vmin_fixed=0 read-only).
    let mut stateful = FieldRegistry::new();
    stateful.register_fn("vmin_stateful", move |image, _| {
        let is_donor = image.name() == "donor.rom";
        let fixed_byte = image.blob()[scratch + 4];
        let is_stock = is_donor || fixed_byte == 0;
        let ev = vec![json!({"kind": "reviewed"})];
        let tree = if is_stock {
            json!({"state": "stock", "kind": "min-max"})
        } else {
            json!({"state": "pinned", "kind": "min-max"})
        };
        Ok(vec![
            field("nvvdd_vmin_mv", "NVVDD VMIN", "mV")
                .current_opt_i64(if is_stock { None } else { Some(800) })
                .bounds_i64(500, 1000)
                .editable(true)
                .evidence(ev.clone())
                .offsets(vec![scratch])
                .encoding(Encoding::F32)
                .scale_i64(1000)
                .value_semantics(VMIN_SEMANTICS)
                .extra("vmin_tree", tree.clone())
                .build(),
            field("nvvdd_vmin_fixed", "NVVDD VMIN fixed", "flag")
                .current_i64(if is_stock { 0 } else { 1 })
                .bounds_opt_i64(
                    if is_stock { None } else { Some(0) },
                    if is_stock { None } else { Some(1) },
                )
                .editable(!is_stock)
                .evidence(ev)
                .offsets(vec![scratch + 4])
                .encoding(Encoding::U8)
                .value_semantics(VMIN_FIXED_SEMANTICS)
                .extra("vmin_tree", tree)
                .build(),
        ])
    });

    // Make target have fixed_byte = 1 at scratch+4
    let mut target_fx = SyntheticGb20x::new(0x2B85);
    target_fx.blob[scratch + 4] = 1;
    target_fx.seal();
    let pinned_target = target_fx.image("target.rom");

    let (report, res) = import_fields_with_registries(
        &pinned_target,
        &donor,
        &["voltage"],
        false,
        true,
        Some(&stateful),
        Some(&stateful),
    )
    .expect("import stock per-chip VMIN from donor");
    assert!(res.is_some());
    assert_eq!(report["changes"], json!({"nvvdd_vmin_fixed": 0}));
    let skipped = report["skipped"].as_array().unwrap();
    let vmin_skip = skipped.iter().find(|e| e["field"] == "nvvdd_vmin_mv").unwrap();
    assert_eq!(vmin_skip["reason"], "per_chip_in_donor");
}

#[test]
fn semantics_constants_and_descriptor_key_order_match_spec() {
    use vbios_core::editor::registry::common::{
        ADVANCED_SEMANTICS, FACTORY_MEMORY_OFFSET_SEMANTICS, FACTORY_OFFSET_SEMANTICS, FACTORY_SEMANTICS,
        LPWR_SWITCH_SEMANTICS, LPWR_TIME_SEMANTICS, PERF_CF_HYSTERESIS_SEMANTICS, PERF_CF_JUMP_SEMANTICS,
        PERF_CF_SWITCH_SEMANTICS, PERF_CF_TARGET_SEMANTICS,
    };

    assert_eq!(FACTORY_OFFSET_SEMANTICS, "stored-factory-gpc-offset");
    assert_eq!(FACTORY_MEMORY_OFFSET_SEMANTICS, "stored-factory-memory-offset");
    assert_eq!(
        FACTORY_SEMANTICS,
        ["stored-factory-gpc-offset", "stored-factory-memory-offset"]
    );
    assert_eq!(PERF_CF_SWITCH_SEMANTICS, "stored-perf-cf-policy-switch");
    assert_eq!(PERF_CF_TARGET_SEMANTICS, "stored-perf-cf-target");
    assert_eq!(PERF_CF_JUMP_SEMANTICS, "stored-perf-cf-jump");
    assert_eq!(PERF_CF_HYSTERESIS_SEMANTICS, "stored-perf-cf-hysteresis");
    assert_eq!(LPWR_SWITCH_SEMANTICS, "stored-lpwr-switch");
    assert_eq!(LPWR_TIME_SEMANTICS, "stored-lpwr-idle-time");
    assert_eq!(
        ADVANCED_SEMANTICS,
        [
            "stored-perf-cf-policy-switch",
            "stored-perf-cf-target",
            "stored-perf-cf-jump",
            "stored-perf-cf-hysteresis",
            "stored-lpwr-switch",
            "stored-lpwr-idle-time",
        ]
    );

    // Explicit `value_semantics` stays in insertion position inside `**extra`, before `ordering_group` and `capability`.
    let explicit = field("k1", "K1", "W")
        .current_i64(100)
        .bounds_i64(50, 200)
        .editable(true)
        .evidence(vec![])
        .ordering_group("grp", json!(0), json!(300))
        .experimental(true)
        .extra("zeta", json!(1))
        .value_semantics("custom-sem")
        .extra("alpha", json!(2))
        .opt_in(true)
        .reason("note")
        .stored_units("mW")
        .build();
    let explicit_val = explicit.descriptor.to_value();
    let explicit_keys: Vec<&str> = explicit_val.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        explicit_keys,
        vec![
            "key",
            "label",
            "type",
            "units",
            "current",
            "bounds",
            "editable",
            "capability_status",
            "evidence",
            "experimental",
            "zeta",
            "value_semantics",
            "alpha",
            "opt_in",
            "ordering_group",
            "capability",
            "unit_metadata",
            "version_metadata",
            "reason",
            "stored_units",
        ]
    );

    // Default `value_semantics` is emitted after `unit_metadata` and before `version_metadata`.
    let defaulted = field("k2", "K2", "W")
        .current_i64(100)
        .bounds_i64(50, 200)
        .editable(true)
        .evidence(vec![])
        .extra("factory_default", json!(100.0))
        .ordering_group("grp", json!(0), json!(300))
        .reason("note")
        .stored_units("mW")
        .build();
    let defaulted_val = defaulted.descriptor.to_value();
    let defaulted_keys: Vec<&str> = defaulted_val.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        defaulted_keys,
        vec![
            "key",
            "label",
            "type",
            "units",
            "current",
            "bounds",
            "editable",
            "capability_status",
            "evidence",
            "factory_default",
            "ordering_group",
            "capability",
            "unit_metadata",
            "value_semantics",
            "version_metadata",
            "reason",
            "stored_units",
        ]
    );
}
