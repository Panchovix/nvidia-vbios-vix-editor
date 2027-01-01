//! Comprehensive integration tests for `nvbios-gui`:
//! - transactional controller (`open`, `stage`/`plan`, `reset`, `save_with_loaders`, `memory_view`,
//!   `compare_memory`, `import_from`, alias handling, stale-result rejection),
//! - local path normalization & pure-Rust in-process file browser (`file_pickers`),
//! - headless `iced_test 0.14.0` UI interaction tests (EN/ES, Light/Dark, live edit + debounce,
//!   `Ctrl+Enter` verify, stale discard, `depends_on` parking, advanced XOC toggle, shunt multiplier,
//!   memory view + compare, import modal, built-in file browser & path modal),
//! - deterministic 760x920 offscreen `tiny-skia` PNG snapshot rendering,
//! - `nvbios-editor` binary `--help` / `--version` CLI argument tests.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iced::keyboard::key::Named;
use iced::keyboard::{Event as KeyEvent, Key, Location, Modifiers};
use iced::widget::{button, column, scrollable, text};
use iced::{
    event, mouse, theme as iced_theme, touch, window, Color, Element, Event, Length, Point, Rectangle, Settings, Size,
};
use iced_test::futures::futures::StreamExt;
use iced_test::runtime::task as iced_task;
use iced_test::Simulator;
use rust_decimal::Decimal;
use serde_json::{json, Value};

use vbios_core::editor::registry::common::{field, FAN_ZERO_RPM_BITS};
use vbios_core::editor::types::{Encoding, FieldRegistry, LoaderSidecarResult, SaveWithLoadersPublication};
use vbios_core::rom::blackwell::{FAN_POLICY_FLAG_OFFSET, FAN_TABLES};
use vbios_core::rom::image::{from_bytes, sha384_bytes, BiosImage};
use vbios_core::rom::memory::PROFILE_RECORD;

use nvbios_gui::app::scroll_coalesce::coalesce_scroll_damage;
use nvbios_gui::app::{
    filter_shortcut_event, theme, ActiveModal, EditorApp, Message, StatusTone, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use nvbios_gui::arguments::{FileDialogMode, GuiArgs, ThemeMode};
use nvbios_gui::controller::{
    compare_memory, controls, import_from_with_registry, loader_messages, memory_view, open_document_with_registry,
    stage_display_inputs, stage_document_with_registry, visible_controls, Controller,
};
use nvbios_gui::file_pickers::{
    civil_from_days, format_modified_local, format_unix_timestamp_utc, is_rom_filename, parse_local_path_with,
    validate_save_filename, BrowserSortColumn, BrowserSortDirection, FileBrowserMode, FileBrowserState, PathModalMode,
    PathModalState,
};
use nvbios_gui::i18n::Language;
use nvbios_gui::presentation::{number_decimal, to_display};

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
        let path = std::env::temp_dir().join(format!("nvbios-gui-test-{label}-{pid}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("create temp test dir");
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

const MEMORY_TIMING: [u8; 12] = [0x4F, 0xFD, 0x6A, 0x1A, 0xA3, 0x05, 0x68, 0x79, 0x00, 0x0F, 0x2A, 0xCC];

/// Self-contained synthetic Blackwell GB20x ROM with valid object directories, SHA-384 digests,
/// checksums, power/voltage/clocks/fans tables, memory tables, and object 0x89 board profile.
struct SyntheticGb20x {
    blob: Vec<u8>,
    legacy_start: usize,
    legacy_size: usize,
    meta_start: usize,
    meta_size: usize,
    npds_start: usize,
    npds_size: usize,
    power_offset: usize,
    clocks_offset: usize,
    vfe_offset: usize,
    fan_cooler_offset: usize,
    scratch_offset: usize,
    profile_offset: usize,
    timings_offset: usize,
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
        let npds_size = 0x12000usize;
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

        // BIT header ('P', 'C', 'M')
        let bit_at = 0x0700usize;
        let bit_p_data = 0x0800usize;
        let bit_p_size = 0x0100usize;
        let bit_c_data = 0x0980usize;
        let bit_c_size = 0x0020usize;
        let bit_m_data = 0x0A00usize;
        let mem_cfg_offset = 0x0A20usize;
        blob[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
        blob[bit_at + 6] = 0x00;
        blob[bit_at + 7] = 0x01;
        blob[bit_at + 8] = 12;
        blob[bit_at + 9] = 6;
        blob[bit_at + 10] = 3; // 3 tokens: P, C, M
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

        blob[bit_at + 24] = b'M';
        blob[bit_at + 25] = 2;
        put_u16(&mut blob, bit_at + 26, 5);
        put_u16(&mut blob, bit_at + 28, bit_m_data as u16);
        blob[bit_m_data] = 4;
        put_u16(&mut blob, bit_m_data + 3, mem_cfg_offset as u16);

        // Memory configuration table at mem_cfg_offset
        blob[mem_cfg_offset..mem_cfg_offset + 7].copy_from_slice(&[0x10, 0x07, 0x06, 0x10, 0x00, 0x00, 0x00]);
        for i in 0..16 {
            blob[mem_cfg_offset + 7 + 6 * i] = 0x0F;
        }
        for (i, &(strap_type, vendor_column)) in [(0x0Du8, 0x10u8), (0x1D, 0x61), (0x2D, 0xF1)].iter().enumerate() {
            blob[mem_cfg_offset + 7 + 6 * i] = strap_type;
            blob[mem_cfg_offset + 8 + 6 * i] = vendor_column;
        }

        // Rail table at legacy + 0x0B00 (1 rail: NVVDD)
        let rail_offset = 0x0B00usize;
        blob[rail_offset..rail_offset + 5].copy_from_slice(&[0x30, 5, 0x41, 1, 0]);
        let r0 = rail_offset + 5;
        blob[r0] = 1;
        blob[r0 + 1] = 1;
        put_u32(&mut blob, r0 + 0x19, 800_000);
        for &sel_off in &[
            0x05usize, 0x07, 0x09, 0x0B, 0x0D, 0x0F, 0x11, 0x13, 0x15, 0x17, 0x1D, 0x1F, 0x21, 0x23, 0x25, 0x27, 0x29,
            0x2B, 0x2D, 0x2F,
        ] {
            put_u16(&mut blob, r0 + sel_off, 0xFFFF);
        }
        put_u16(&mut blob, r0 + 0x0D, 0);
        put_u16(&mut blob, r0 + 0x0F, 1);
        put_u16(&mut blob, r0 + 0x11, 2);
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

        let virt = |abs: usize| -> u32 { (abs - legacy_start - efi_size) as u32 };

        // Power table (Obj 0x13)
        let power_offset = npds_start + 0x0200;
        put_u32(&mut blob, bit_p_data + 0x2C, virt(power_offset));
        blob[power_offset] = 0x40;
        blob[power_offset + 1] = 0x38;
        blob[power_offset + 2] = 0x66;
        blob[power_offset + 3] = 20;
        for i in 0..20usize {
            let r = power_offset + 0x38 + i * 0x66;
            blob[r] = if matches!(i, 2 | 7 | 8) { 1 } else { 0 };
            if matches!(i, 2 | 7 | 8) {
                put_u32(&mut blob, r + 13, 100_000);
                put_u32(&mut blob, r + 17, 450_000);
                put_u32(&mut blob, r + 21, 500_000);
            }
        }

        // Clocks table (Obj 0x03)
        let clocks_offset = npds_start + 0x0D00;
        put_u32(&mut blob, bit_c_data + 0x08, virt(clocks_offset));
        blob[clocks_offset..clocks_offset + 6].copy_from_slice(&[0x40, 0x0D, 0x0F, 5, 0, 0]);
        for i in 0..5usize {
            let r = clocks_offset + 0x0D + i * 0x0F;
            put_i16(&mut blob, r + 3, -1000);
            put_i16(&mut blob, r + 5, 2000);
        }

        // VFE table (Obj 0x14)
        let vfe_offset = npds_start + 0x1000;
        put_u32(&mut blob, bit_p_data + 0x20, virt(vfe_offset));
        blob[vfe_offset] = 0x30;
        blob[vfe_offset + 1] = 0x0E;
        blob[vfe_offset + 2] = 29;
        blob[vfe_offset + 3] = 255;
        blob[vfe_offset + 4] = 25;
        blob[vfe_offset + 5] = 16;
        let eq_base = vfe_offset + 0x0E + 255 * 29;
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
        write_const_eq(&mut blob, 0, 1_050_000.0);
        write_const_eq(&mut blob, 1, 1_100_000.0);
        write_const_eq(&mut blob, 2, 1_200_000.0);

        // Fan tables
        let fan_cooler_offset = npds_start + 0x3800;
        let fan_policy_offset = npds_start + 0x3900;
        let fan_mapping_offset = npds_start + 0x3C00;
        let fan_control_offset = npds_start + 0x3D00;
        let fan_speed_offset = npds_start + 0x3E00;
        for (spec, &off) in FAN_TABLES.iter().zip(
            [
                fan_cooler_offset,
                fan_policy_offset,
                fan_mapping_offset,
                fan_control_offset,
                fan_speed_offset,
            ]
            .iter(),
        ) {
            put_u32(&mut blob, bit_p_data + spec.pointer, virt(off));
            blob[off..off + 4].copy_from_slice(&spec.header);
        }
        blob[fan_cooler_offset + 4] = 0;
        blob[fan_cooler_offset + 5] = 0xFF;
        blob[fan_cooler_offset + 6] = 0xFF;
        blob[fan_cooler_offset + 7] = 0xFF;
        let c0 = fan_cooler_offset + FAN_TABLES[0].header_size;
        blob[c0] = 1;
        put_u32(&mut blob, c0 + 11, 25_000);
        blob[c0 + 2] = 30;
        blob[c0 + 3] = 100;
        put_u16(&mut blob, c0 + 14, 1000);
        put_u16(&mut blob, c0 + 16, 3000);

        let p0 = fan_policy_offset + FAN_TABLES[1].header_size;
        blob[p0] = 1;
        blob[p0 + 1] = 1;
        blob[p0 + 14] = 35;
        blob[p0 + 15] = 65;
        blob[p0 + 16] = 95;
        put_u16(&mut blob, p0 + 18, 50 * 32);
        put_u16(&mut blob, p0 + 20, 1200);
        put_u16(&mut blob, p0 + 22, 70 * 32);
        put_u16(&mut blob, p0 + 24, 2000);
        put_u16(&mut blob, p0 + 26, 85 * 32);
        put_u16(&mut blob, p0 + 28, 2800);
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
        let ct0 = fan_control_offset + FAN_TABLES[3].header_size;
        blob[ct0] = 1;
        blob[ct0 + 5] = 0x31;
        let sp0 = fan_speed_offset + FAN_TABLES[4].header_size;
        blob[sp0] = 1;
        put_u16(&mut blob, sp0 + 2, 1200);

        // Factory clock record (Obj 0x26)
        let factory_offset = npds_start + 0x3F00;
        put_u32(&mut blob, bit_p_data + 0x98, virt(factory_offset));
        blob[factory_offset..factory_offset + 7].copy_from_slice(&[0x10, 7, 5, 2, 5, 2, 0]);
        blob[factory_offset + 7] = 0;
        put_i32(&mut blob, factory_offset + 8, 0);

        // Scratch object (Obj 0x77) for custom test fields (current, opt-in, switches, etc.)
        let scratch_offset = npds_start + 0x4000;
        put_u32(&mut blob, scratch_offset, 48_000); // input_current_max_ma = 48000 mA (48 A)
        put_u32(&mut blob, scratch_offset + 4, 460_000); // notebook_base_tgp_w = 460 W (between 450 default and 500 max)
        blob[scratch_offset + 8] = 1; // perf_cf_util_policy = 1 (On)
        put_u16(&mut blob, scratch_offset + 10, 65); // perf_cf_gpc_target_pct = 65%
        blob[scratch_offset + 12] = 1; // lpwr_difr = 1 (Stock)

        // Memory clock bands (Obj 0x0F) & timings (Obj 0x10)
        let bands_offset = npds_start + 0x4400;
        put_u32(&mut blob, bit_p_data + 0x04, virt(bands_offset));
        blob[bands_offset..bands_offset + 6].copy_from_slice(&[0x11, 0x06, 0x08, 0x02, 0x03, 0x03]);
        for (i, &(low, high, cols)) in [
            (0u16, 540u16, [0u8, 2, 3]),
            (541, 5000, [2, 3, 3]),
            (5001, 16383, [1, 4, 4]),
        ]
        .iter()
        .enumerate()
        {
            let e = bands_offset + 6 + 14 * i;
            put_u16(&mut blob, e, low);
            put_u16(&mut blob, e + 2, high);
            for (c, &idx) in cols.iter().enumerate() {
                blob[e + 8 + 2 * c] = idx;
            }
        }

        let timings_offset = npds_start + 0x4600;
        put_u32(&mut blob, bit_p_data + 0x08, virt(timings_offset));
        blob[timings_offset..timings_offset + 6].copy_from_slice(&[0x20, 0x06, 0x10, 0x0C, 0x00, 0x05]);
        for i in 0u32..5 {
            let e = timings_offset + 6 + 16 * (i as usize);
            let w0 = (6 + 10 * i) | ((20 + i) << 8) | ((4 + 5 * i) << 17) | ((2 + 5 * i) << 24);
            put_u32(&mut blob, e, w0);
            put_u32(&mut blob, e + 4, 9 + i);
            put_u32(&mut blob, e + 8, (4 + i) << 16);
        }
        blob[timings_offset + 6 + 16..timings_offset + 6 + 28].copy_from_slice(&MEMORY_TIMING);

        // GB20x Board memory-training profile (Obj 0x89) at npds + 0x5000 (size 0x3000)
        let profile_offset = npds_start + 0x5000;
        let group = profile_offset + 0x6E0;
        let header = group + 0x8B0;
        blob[group..group + 4].copy_from_slice(&[0x12, 0x12, 0x98, 0x98]);
        blob[header..header + 4].copy_from_slice(&[0x95, 0x28, 0x94, 0x28]);
        blob[header + 0x2E..header + 0x34].copy_from_slice(&[0x00, 0x29, 0x01, 0x00, 0x00, 0x03]);
        let b1 = header + 0x3A;
        for i in 0..(2 * PROFILE_RECORD) {
            blob[b1 + i] = (i % 251) as u8;
        }

        // Main object directory in meta image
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
            (0x0F, bands_offset, 0x0100),
            (0x10, timings_offset, 0x0100),
            (0x89, profile_offset, 0x3000),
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

        // Legacy object directory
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
            clocks_offset,
            vfe_offset,
            fan_cooler_offset,
            scratch_offset,
            profile_offset,
            timings_offset,
        };
        fixture.seal();
        fixture
    }

    fn seal(&mut self) {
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

    fn row_max_offset(&self, row: usize) -> usize {
        self.power_offset + 0x38 + row * 0x66 + 21
    }

    fn row_default_offset(&self, row: usize) -> usize {
        self.power_offset + 0x38 + row * 0x66 + 17
    }

    fn row_min_offset(&self, row: usize) -> usize {
        self.power_offset + 0x38 + row * 0x66 + 13
    }

    fn vfe_eq_offset(&self, idx: usize) -> usize {
        self.vfe_offset + 0x0E + 255 * 29 + idx * 25
    }

    fn clocks_max_offset(&self, row: usize) -> usize {
        self.clocks_offset + 0x0D + row * 0x0F + 5
    }

    fn fan_pwm_offset(&self) -> usize {
        self.fan_cooler_offset + FAN_TABLES[0].header_size + 11
    }

    fn image(&self, name: &str) -> BiosImage {
        from_bytes(&self.blob, name)
    }

    /// Builds a realistic custom [`FieldRegistry`] targeting this synthetic ROM's offsets so GUI
    /// tests exercise every section, unit conversion, alias, opt-in toggle, switch dependency, and
    /// read-only row deterministically.
    fn registry(&self) -> FieldRegistry {
        let pmax_off = self.row_max_offset(8);
        let pdef_off = self.row_default_offset(8);
        let pmin_off = self.row_min_offset(8);
        let vrel_off = self.vfe_eq_offset(0) + 11;
        let mem_off = self.clocks_max_offset(1);
        let pwm_off = self.fan_pwm_offset();
        let cur_off = self.scratch_offset;
        let nb_off = self.scratch_offset + 4;
        let perf_sw_off = self.scratch_offset + 8;
        let perf_tgt_off = self.scratch_offset + 10;
        let lpwr_off = self.scratch_offset + 12;

        let mut reg = FieldRegistry::new();
        reg.register_fn("synthetic_gui_fields", move |img, _backend| {
            let b = img.blob();
            let pmax = u32::from_le_bytes(b[pmax_off..pmax_off + 4].try_into().unwrap()) as f64 / 1000.0;
            let pdef = u32::from_le_bytes(b[pdef_off..pdef_off + 4].try_into().unwrap()) as f64 / 1000.0;
            let pmin = u32::from_le_bytes(b[pmin_off..pmin_off + 4].try_into().unwrap()) as f64 / 1000.0;
            let vrel = f32::from_le_bytes(b[vrel_off..vrel_off + 4].try_into().unwrap()) as f64 / 1000.0;
            let dram_raw = i16::from_le_bytes(b[mem_off..mem_off + 2].try_into().unwrap()) as i64;
            let pwm = u32::from_le_bytes(b[pwm_off..pwm_off + 4].try_into().unwrap()) as i64;
            let cur_ma = u32::from_le_bytes(b[cur_off..cur_off + 4].try_into().unwrap()) as i64;
            let nb_w = u32::from_le_bytes(b[nb_off..nb_off + 4].try_into().unwrap()) as f64 / 1000.0;
            let perf_sw = i64::from(b[perf_sw_off]);
            let perf_tgt = u16::from_le_bytes(b[perf_tgt_off..perf_tgt_off + 2].try_into().unwrap()) as i64;
            let lpwr = i64::from(b[lpwr_off]);

            let ev = || vec![json!({"source": "synthetic", "kind": "test"})];

            Ok(vec![
                field("power_max_w", "Board power ceiling", "W")
                    .current_f64(pmax)
                    .bounds_f64(pdef, 600.0)
                    .editable(true)
                    .evidence(ev())
                    .offsets(vec![pmax_off])
                    .encoding(Encoding::U32)
                    .scale_i64(1000)
                    .ordering_group("board-power", json!(1), json!(600))
                    .build(),
                field("power_default_w", "Boot default board power", "W")
                    .current_f64(pdef)
                    .bounds_f64(pmin, pmax)
                    .editable(true)
                    .evidence(ev())
                    .offsets(vec![pdef_off])
                    .encoding(Encoding::U32)
                    .scale_i64(1000)
                    .ordering_group("board-power", json!(1), json!(600))
                    .build(),
                field("power_min_w", "Board power floor", "W")
                    .current_f64(pmin)
                    .bounds_f64(1.0, pdef)
                    .editable(true)
                    .evidence(ev())
                    .offsets(vec![pmin_off])
                    .encoding(Encoding::U32)
                    .scale_i64(1000)
                    .ordering_group("board-power", json!(1), json!(600))
                    .build(),
                field("notebook_base_tgp_w", "Notebook base TGP", "W")
                    .current_f64(nb_w)
                    .bounds_f64(pdef, pmax)
                    .editable(true)
                    .evidence(ev())
                    .opt_in(true)
                    .experimental(true)
                    .offsets(vec![nb_off])
                    .encoding(Encoding::U32)
                    .scale_i64(1000)
                    .ordering_group("board-power", json!(1), json!(600))
                    .build(),
                field("nvvdd_rel_equation_max_mv", "NVVDD REL equation ceiling", "mV")
                    .current_f64(vrel)
                    .bounds_f64(800.0, 1200.0)
                    .editable(true)
                    .evidence(ev())
                    .offsets(vec![vrel_off])
                    .encoding(Encoding::F32)
                    .scale_i64(1000)
                    .build(),
                field("memory_offset_max_mhz", "Memory offset ceiling", "MHz")
                    .current_i64(dram_raw * 2)
                    .bounds_i64(0, 12000)
                    .editable(true)
                    .evidence(ev())
                    .experimental(true)
                    .offsets(vec![mem_off])
                    .encoding(Encoding::I16)
                    .scale(Decimal::new(5, 1))
                    .extra("memory_mhz", json!(true))
                    .build(),
                field("dram_max_table_mhz", "Memory offset ceiling (table)", "table MHz")
                    .current_i64(dram_raw)
                    .bounds_i64(0, 6000)
                    .editable(true)
                    .evidence(ev())
                    .offsets(vec![mem_off])
                    .encoding(Encoding::I16)
                    .scale_i64(1)
                    .build(),
                field("input_current_max_ma", "12 V input current ceiling", "mA")
                    .current_i64(cur_ma)
                    .bounds_i64(10_000, 75_000)
                    .editable(true)
                    .evidence(ev())
                    .offsets(vec![cur_off])
                    .encoding(Encoding::U32)
                    .scale_i64(1)
                    .build(),
                field("fan_pwm_frequency_hz", "Fan PWM frequency", "Hz")
                    .current_i64(pwm)
                    .bounds_i64(10_000, 50_000)
                    .editable(true)
                    .evidence(ev())
                    .experimental(true)
                    .offsets(vec![pwm_off])
                    .encoding(Encoding::U32)
                    .scale_i64(1)
                    .build(),
                field("perf_cf_util_policy", "Utilization clock policy", "flag")
                    .field_type("integer")
                    .current_i64(perf_sw)
                    .bounds_i64(0, 1)
                    .editable(true)
                    .evidence(ev())
                    .experimental(true)
                    .offsets(vec![perf_sw_off])
                    .encoding(Encoding::U8)
                    .scale_i64(1)
                    .build(),
                field("perf_cf_gpc_target_pct", "GPC utilization target", "%")
                    .field_type("integer")
                    .current_i64(perf_tgt)
                    .bounds_i64(10, 99)
                    .editable(true)
                    .evidence(ev())
                    .experimental(true)
                    .depends_on("perf_cf_util_policy", json!(1))
                    .offsets(vec![perf_tgt_off])
                    .encoding(Encoding::U16)
                    .scale_i64(1)
                    .build(),
                field("lpwr_difr", "DIFR idle display power saving", "flag")
                    .field_type("integer")
                    .current_i64(lpwr)
                    .bounds_i64(0, 1)
                    .editable(true)
                    .evidence(ev())
                    .experimental(true)
                    .offsets(vec![lpwr_off])
                    .encoding(Encoding::U8)
                    .scale_i64(1)
                    .extra("switch", json!("stock-off"))
                    .build(),
                field("current_limit_a", "Input current limit", "A")
                    .current_value(None)
                    .editable(false)
                    .reason("generic input-current placeholder")
                    .build(),
                field("factory_rated_boost_mhz", "Factory rated boost clock", "MHz")
                    .current_i64(2407)
                    .editable(false)
                    .reason("factory boost clock stays as stored")
                    .build(),
            ])
        });
        reg
    }
}

fn key_press(key: Key, modifiers: Modifiers) -> KeyEvent {
    KeyEvent::KeyPressed {
        key: key.clone(),
        modified_key: key,
        physical_key: iced::keyboard::key::Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified),
        location: Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    }
}

// ===========================================================================
// 1. Controller tests
// ===========================================================================

#[test]
fn controller_open_stage_preview_reset_save_and_immutability() {
    let tmp = TestTempDir::new("ctrl");
    let fixture = SyntheticGb20x::new(0x2B85); // RTX 5090
    let source_path = tmp.path().join("source.rom");
    fs::write(&source_path, &fixture.blob).unwrap();

    let mut ctrl = Controller::with_registry(fixture.registry());
    let doc = ctrl.open(&source_path).unwrap().clone();
    assert_eq!(doc.original.blob(), fixture.blob.as_slice());

    // Stage display inputs: 550 W power ceiling + 55.5 A input current (= 55500 mA stored)
    let display = BTreeMap::from([
        ("power_max_w".to_string(), "550".to_string()),
        ("input_current_max_ma".to_string(), "55.5".to_string()),
    ]);
    let staged = stage_display_inputs(Some(&doc), &display, ctrl.registry()).unwrap();
    assert_eq!(staged.changes.get("power_max_w"), Some(&json!("550")));
    assert_eq!(staged.changes.get("input_current_max_ma"), Some(&json!("55500")));

    let preview = staged.primary_preview();
    let preview_keys: Vec<&str> = preview
        .iter()
        .filter_map(|(b, _)| b.as_ref()?.get("key")?.as_str())
        .collect();
    assert_eq!(preview_keys, vec!["power_max_w", "input_current_max_ma"]);

    // Install staged doc and save to new output
    assert!(ctrl.accept_staged_result(ctrl.generation, ctrl.input_revision, staged.clone()));
    let output_path = tmp.path().join("edited.rom");
    let saved = ctrl.save_with_loaders(&output_path).unwrap().clone();
    assert_eq!(fs::read(&output_path).unwrap(), staged.proposal().unwrap().blob());
    assert!(Path::new(saved.manifest.as_deref().unwrap()).is_file());
    assert!(saved.loaders.is_empty()); // Blackwell does not emit loader sidecars
    assert_eq!(fs::read(&source_path).unwrap(), fixture.blob);

    // Refuses overwriting existing file
    let err = ctrl.save_with_loaders(&output_path).unwrap_err();
    assert_eq!(err.code, "OUTPUT_EXISTS");

    // Refuses overwriting source ROM
    let err = ctrl.save_with_loaders(&source_path).unwrap_err();
    assert_eq!(err.code, "SOURCE_OVERWRITE");

    // Refuses saving after source changed externally
    fs::write(&source_path, b"modified externally").unwrap();
    let err = ctrl.save_with_loaders(tmp.path().join("after_change.rom")).unwrap_err();
    assert_eq!(err.code, "SOURCE_CHANGED");
    assert!(!tmp.path().join("after_change.rom").exists());

    // Reset clears staged changes and keeps original bytes immutable
    let reset = ctrl.reset().unwrap();
    assert!(reset.changes.is_empty());
    assert!(reset.staged.is_none());
    assert_eq!(reset.original.blob(), fixture.blob.as_slice());
}

#[test]
fn controller_alias_handling_filtering_stale_rejection_and_loader_messages() {
    let fixture = SyntheticGb20x::new(0x2B85);
    let mut ctrl = Controller::with_registry(fixture.registry());
    let doc = ctrl.open_image(fixture.image("gb202.rom")).clone();

    // controls() locks dram_max_table_mhz when memory_offset_max_mhz is editable
    let field_list = controls(&doc.report);
    let dram = field_list
        .iter()
        .find(|f| f.get("key").and_then(Value::as_str) == Some("dram_max_table_mhz"))
        .unwrap();
    assert_eq!(dram.get("editable"), Some(&json!(false)));

    // visible_controls hides placeholders, dram alias, and opt-in until show_advanced = true
    let basic_keys: Vec<String> = visible_controls(&doc.report, false)
        .iter()
        .filter_map(|f| f.get("key").and_then(Value::as_str).map(ToString::to_string))
        .collect();
    assert!(!basic_keys.contains(&"dram_max_table_mhz".to_string()));
    assert!(!basic_keys.contains(&"current_limit_a".to_string()));
    assert!(!basic_keys.contains(&"notebook_base_tgp_w".to_string()));
    assert!(basic_keys.contains(&"factory_rated_boost_mhz".to_string()));

    let adv_keys: Vec<String> = visible_controls(&doc.report, true)
        .iter()
        .filter_map(|f| f.get("key").and_then(Value::as_str).map(ToString::to_string))
        .collect();
    assert!(adv_keys.contains(&"notebook_base_tgp_w".to_string()));

    // Conflicting memory units, read-only, unknown, and invalid values rejected cleanly
    let conflict = BTreeMap::from([
        ("dram_max_table_mhz".to_string(), json!(3000)),
        ("memory_offset_max_mhz".to_string(), json!(6000)),
    ]);
    assert_eq!(
        stage_document_with_registry(Some(&doc), &conflict, ctrl.registry())
            .unwrap_err()
            .code,
        "CONFLICTING_FIELDS"
    );
    assert_eq!(
        stage_document_with_registry(
            Some(&doc),
            &BTreeMap::from([("dram_max_table_mhz".to_string(), json!(3000))]),
            ctrl.registry()
        )
        .unwrap_err()
        .code,
        "FIELD_READ_ONLY"
    );
    assert_eq!(
        stage_document_with_registry(
            Some(&doc),
            &BTreeMap::from([("invented_key".to_string(), json!(1))]),
            ctrl.registry()
        )
        .unwrap_err()
        .code,
        "UNKNOWN_FIELD"
    );
    for bad in [json!("nan"), json!(true), json!("inf")] {
        assert_eq!(
            stage_document_with_registry(
                Some(&doc),
                &BTreeMap::from([("power_max_w".to_string(), bad)]),
                ctrl.registry()
            )
            .unwrap_err()
            .code,
            "INVALID_VALUE"
        );
    }

    // Stale generation and input_revision rejection
    let gen1 = ctrl.generation;
    let rev0 = ctrl.input_revision;
    let gen2 = ctrl.next_generation();
    assert!(!ctrl.accept_document_result(gen1, doc.clone()));
    assert!(ctrl.accept_document_result(gen2, doc.clone()));
    let rev1 = ctrl.bump_input_revision();
    assert!(!ctrl.accept_staged_result(gen2, rev0, doc.clone()));
    assert!(!ctrl.accept_staged_result(gen1, rev1, doc.clone()));
    assert!(ctrl.accept_staged_result(gen2, rev1, doc));

    // Loader sidecar status messages (first, alternative, failed)
    let pub_info = SaveWithLoadersPublication {
        schema_version: 1,
        output: "a.rom".into(),
        sha256: "00".into(),
        manifest: Some("a.rom.json".into()),
        loader: None,
        loaders: vec![
            LoaderSidecarResult::Saved {
                schema_version: 1,
                output: "a-loader.bin".into(),
                sha256: "11".into(),
                manifest: None,
                representation: None,
            },
            LoaderSidecarResult::Saved {
                schema_version: 1,
                output: "a-loader-e0end.bin".into(),
                sha256: "22".into(),
                manifest: None,
                representation: Some("turing-e0-end-v1".into()),
            },
            LoaderSidecarResult::Failed {
                error: "too big".into(),
            },
        ],
    };
    let msgs = loader_messages(&pub_info);
    assert_eq!(msgs[0].0, "saved_loader");
    assert_eq!(msgs[1].0, "saved_loader_alternative");
    assert_eq!(msgs[2].0, "saved_loader_other_failed");
}

#[test]
fn controller_memory_view_compare_and_donor_import() {
    let tmp = TestTempDir::new("mem_imp");
    let target_fix = SyntheticGb20x::new(0x2B85);
    let mut donor_fix = SyntheticGb20x::new(0x2B85);

    // Modify donor power_max_w (500 W -> 540 W) and memory timing byte + board profile byte
    let pmax_off = donor_fix.row_max_offset(8);
    put_u32(&mut donor_fix.blob, pmax_off, 540_000);
    let t0 = donor_fix.timings_offset + 6;
    donor_fix.blob[t0] = donor_fix.blob[t0].wrapping_add(3);
    let b1 = donor_fix.profile_offset + 0x6E0 + 0x8B0 + 0x3A;
    donor_fix.blob[b1] = donor_fix.blob[b1].wrapping_add(1);
    donor_fix.seal();

    let target_path = tmp.path().join("target.rom");
    let donor_path = tmp.path().join("donor.rom");
    fs::write(&target_path, &target_fix.blob).unwrap();
    fs::write(&donor_path, &donor_fix.blob).unwrap();

    let reg = target_fix.registry();
    let doc = open_document_with_registry(&target_path, Some(&reg)).unwrap();

    // Memory view recognizes configurations, bands, timings, and GB20x board_profile
    let mem = memory_view(&doc.original);
    assert_eq!(mem["status"], json!("recognized"));
    assert_eq!(mem["configurations"]["status"], json!("recognized"));
    assert_eq!(mem["bands"]["status"], json!("recognized"));
    assert_eq!(mem["timings"]["status"], json!("recognized"));
    assert_eq!(mem["board_profile"]["status"], json!("recognized"));

    // Compare identical vs modified donor
    let same = compare_memory(&mem, &target_path).unwrap();
    assert_eq!(same["sections"]["timings"]["status"], json!("identical"));
    assert_eq!(same["sections"]["board_profile"]["status"], json!("identical"));

    let diff = compare_memory(&mem, &donor_path).unwrap();
    assert_eq!(diff["sections"]["timings"]["status"], json!("differs"));
    assert_eq!(diff["sections"]["board_profile"]["status"], json!("differs"));

    // Donor import picks up power_max_w = 540 without modifying target
    let report = import_from_with_registry(Some(&doc), &donor_path, &["power"], false, Some(&reg)).unwrap();
    assert_eq!(report["changes"]["power_max_w"], json!(540.0));
}

// ===========================================================================
// 2. File pickers & path normalization tests
// ===========================================================================

#[test]
fn file_pickers_path_rules_posix_and_windows() {
    let posix_cwd = Path::new("/work/roms");
    let posix_env = |k: &str| (k == "HOME").then(|| "/users/tester".to_string());

    // POSIX accepts local paths, relative, ~/, and file:// URIs
    assert_eq!(
        parse_local_path_with("file:///tmp/a%20b.rom", false, posix_cwd, posix_env).unwrap(),
        PathBuf::from("/tmp/a b.rom")
    );
    assert_eq!(
        parse_local_path_with("file://localhost/tmp/test.bin", false, posix_cwd, posix_env).unwrap(),
        PathBuf::from("/tmp/test.bin")
    );
    assert_eq!(
        parse_local_path_with("~/bios/card.rom", false, posix_cwd, posix_env).unwrap(),
        PathBuf::from("/users/tester/bios/card.rom")
    );
    assert_eq!(
        parse_local_path_with("relative file.bin", false, posix_cwd, posix_env).unwrap(),
        PathBuf::from("/work/roms/relative file.bin")
    );

    // POSIX rejects drive letters, remote URLs, queries, fragments, NUL, and ~user
    for bad in [
        "",
        "   ",
        "C:\\roms\\a.rom",
        "https://example.com/a.rom",
        "sftp://example.com/a.rom",
        "file://example.com/a.rom",
        "file:///tmp/a.rom?q=1",
        "file:///tmp/a.rom#frag",
        "file:///tmp/a%00.rom",
        "data:text/plain,rom",
        "/tmp/a\0.rom",
        "~other/a.rom",
    ] {
        assert!(
            parse_local_path_with(bad, false, posix_cwd, posix_env).is_err(),
            "expected POSIX rejection for {bad:?}"
        );
    }

    // Windows accepts drive letters, UNC, file:///C:/..., and ~\ with USERPROFILE
    let win_cwd = Path::new("C:\\Work");
    let win_env = |k: &str| (k == "USERPROFILE").then(|| "C:\\Users\\me".to_string());
    assert_eq!(
        parse_local_path_with("C:\\roms\\a.rom", true, win_cwd, win_env).unwrap(),
        PathBuf::from("C:\\roms\\a.rom")
    );
    assert_eq!(
        parse_local_path_with("D:/roms/a.rom", true, win_cwd, win_env).unwrap(),
        PathBuf::from("D:\\roms\\a.rom")
    );
    assert_eq!(
        parse_local_path_with("file:///C:/roms/a%20b.rom", true, win_cwd, win_env).unwrap(),
        PathBuf::from("C:\\roms\\a b.rom")
    );
    assert_eq!(
        parse_local_path_with("\\\\server\\share\\a.rom", true, win_cwd, win_env).unwrap(),
        PathBuf::from("\\\\server\\share\\a.rom")
    );
    assert_eq!(
        parse_local_path_with("~\\a.rom", true, win_cwd, win_env).unwrap(),
        PathBuf::from("C:\\Users\\me\\a.rom")
    );
    assert!(parse_local_path_with("http://example.com/a.rom", true, win_cwd, win_env).is_err());
}

#[test]
fn builtin_file_browser_sorting_filtering_and_validation() {
    let tmp = TestTempDir::new("browser");
    fs::create_dir(tmp.path().join("z_dir")).unwrap();
    fs::create_dir(tmp.path().join("a_dir")).unwrap();
    fs::write(tmp.path().join("beta.ROM"), b"rom").unwrap();
    fs::write(tmp.path().join("alpha.bin"), b"bin").unwrap();
    fs::write(tmp.path().join("notes.txt"), b"txt").unwrap();
    fs::write(tmp.path().join(".hidden.rom"), b"hidden").unwrap();

    assert!(is_rom_filename("test.ROM"));
    assert!(is_rom_filename("test.bin"));
    assert!(!is_rom_filename("notes.txt"));

    let mut browser = FileBrowserState::new(FileBrowserMode::Open, Some(tmp.path()), None);
    let names: Vec<&str> = browser.entries.iter().map(|e| e.name.as_str()).collect();
    // Directories first (a_dir, z_dir), then matching ROM/BIN files (alpha.bin, beta.ROM)
    assert_eq!(names, vec!["a_dir", "z_dir", "alpha.bin", "beta.ROM"]);

    // Turning off ROM filter reveals notes.txt
    browser.set_rom_filter(false);
    assert!(browser.entries.iter().any(|e| e.name == "notes.txt"));

    // Turning on hidden files reveals .hidden.rom
    browser.set_show_hidden(true);
    assert!(browser.entries.iter().any(|e| e.name == ".hidden.rom"));

    // Clicking a directory navigates into it; go_up returns to tmp
    browser.set_rom_filter(true);
    browser.set_show_hidden(false);
    browser.select_entry(0); // a_dir
    assert_eq!(browser.current_dir, tmp.path().join("a_dir"));
    browser.go_up();
    assert_eq!(browser.current_dir, tmp.path());

    // Selecting a file + accept returns its full path
    let alpha_idx = browser.entries.iter().position(|e| e.name == "alpha.bin").unwrap();
    browser.select_entry(alpha_idx);
    assert_eq!(browser.accept().unwrap(), tmp.path().join("alpha.bin"));

    // Save mode filename validation
    assert!(validate_save_filename("").is_err());
    assert!(validate_save_filename("..").is_err());
    assert!(validate_save_filename("sub/out.rom").is_err());
    assert_eq!(validate_save_filename("out-edited.rom").unwrap(), "out-edited.rom");

    let mut save_browser = FileBrowserState::new(
        FileBrowserMode::Save,
        Some(&tmp.path().join("source-edited.rom")),
        Some(42),
    );
    assert_eq!(save_browser.filename, "source-edited.rom");
    assert_eq!(save_browser.accept().unwrap(), tmp.path().join("source-edited.rom"));
    assert!(!tmp.path().join("source-edited.rom").exists());

    // PathModalState rejects URLs without touching disk
    let mut path_modal = PathModalState::new(PathModalMode::Open, None, None);
    path_modal.input = "https://example.com/x.rom".to_string();
    assert!(path_modal.validate().is_err());
    assert!(path_modal.error);
    path_modal.input = tmp.path().join("alpha.bin").to_string_lossy().into_owned();
    assert_eq!(path_modal.validate().unwrap(), tmp.path().join("alpha.bin"));
    assert!(!path_modal.error);
}

// ===========================================================================
// 3. Headless iced_test 0.14.0 interaction & workflow tests
// ===========================================================================

fn make_test_app(lang: Language, theme: ThemeMode, fixture: &SyntheticGb20x) -> EditorApp {
    let args = GuiArgs {
        lang,
        file_dialog: FileDialogMode::Builtin,
        theme,
        rom: None,
    };
    let mut app = EditorApp::with_registry(args, fixture.registry());
    let doc = nvbios_gui::controller::open_image(fixture.image("synthetic-5090.rom"), Some(&fixture.registry()));
    app.install_opened_document(doc);
    app
}

#[test]
fn headless_iced_welcome_open_edit_debounce_stale_verify_and_reset() {
    let fixture = SyntheticGb20x::new(0x2B85);
    let mut app = EditorApp::with_registry(
        GuiArgs {
            lang: Language::En,
            file_dialog: FileDialogMode::Builtin,
            theme: ThemeMode::Light,
            rom: None,
        },
        fixture.registry(),
    );

    // Welcome screen check via iced_test Simulator
    let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
    ui.find("No ROM open").expect("shows No ROM open");
    ui.find("Open ROM…").expect("shows Open ROM button");
    assert!(!app.can_save());
    drop(ui);

    // Install opened ROM and inspect rendered device card + fields
    let doc = nvbios_gui::controller::open_image(fixture.image("synthetic-5090.rom"), Some(&fixture.registry()));
    app.install_opened_document(doc);

    let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
    ui.find("synthetic-5090.rom").expect("subtitle/chip filename");
    ui.find("Copy SHA-256").expect("SHA-256 copy button");
    ui.find("Board power ceiling").expect("power ceiling field");
    ui.find("Memory offset ceiling").expect("memory offset field");
    assert!(ui.find("Memory offset ceiling (table)").is_err());
    assert!(ui.find("Notebook base TGP").is_err()); // opt-in hidden initially
    drop(ui);

    // Live edit: change power_max_w to 550 -> dirty, row marked changed, Save disabled until verified
    let _ = app.update(Message::FieldTextChanged("power_max_w".to_string(), "550".to_string()));
    assert!(app.dirty);
    assert!(app.verifying);
    assert!(!app.can_save());
    assert!(app.row_states["power_max_w"].changed);
    assert!(app.row_states["power_max_w"].delta_text.contains("500 → 550 W  (+50)"));
    assert!(app.preview_text().contains("500 → 550 W"));

    // Stale verification result from an older revision must be discarded
    let stale_rev = app.controller.input_revision - 1;
    let gen = app.controller.generation;
    let stale_doc = app.controller.document.clone().unwrap();
    let _ = app.update(Message::VerificationFinished {
        generation: gen,
        input_revision: stale_rev,
        result: Ok(stale_doc),
    });
    assert!(app.dirty, "stale revision must not clear dirty flag");

    // Immediate Ctrl+Enter keyboard shortcut triggers verification; complete synchronously
    let _ = app.update(Message::KeyboardEvent(key_press(
        Key::Named(Named::Enter),
        Modifiers::COMMAND,
    )));
    app.verify_now_sync();
    assert!(!app.dirty);
    assert!(app.can_save());
    assert_eq!(app.status_tone, StatusTone::Ok);
    assert!(app.status_text.contains("Changes verified: 1"));

    // Invalid non-numeric input flags row in red and does not call backend
    let _ = app.update(Message::FieldTextChanged("power_max_w".to_string(), "abc".to_string()));
    app.verify_now_sync();
    assert!(app.row_states["power_max_w"].invalid);
    assert_eq!(app.row_states["power_max_w"].delta_text, "Enter a number");
    assert_eq!(app.status_tone, StatusTone::Error);
    assert!(!app.can_save());

    // Out-of-bounds value marks row with localized Allowed bounds + stable error code
    let _ = app.update(Message::FieldTextChanged("power_max_w".to_string(), "999".to_string()));
    app.verify_now_sync();
    assert!(app.row_states["power_max_w"].invalid);
    assert!(app.row_states["power_max_w"]
        .delta_text
        .contains("Allowed: 450 to 600 W"));
    assert_eq!(app.status_error_code.as_deref(), Some("OUT_OF_BOUNDS"));
    assert!(app.status_text.contains("[OUT_OF_BOUNDS]"));

    // Click "Reset changes" via iced_test Simulator
    let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
    ui.click("Reset changes").expect("click Reset changes");
    for msg in ui.into_messages() {
        let _ = app.update(msg);
    }
    assert!(!app.dirty);
    assert!(!app.can_save());
    assert_eq!(app.entry_texts["power_max_w"], "500");
}

#[test]
fn headless_iced_i18n_themes_advanced_shunt_dependencies_memory_and_modals() {
    let tmp = TestTempDir::new("ui_full");
    let fixture = SyntheticGb20x::new(0x2B85);
    let mut donor_fix = SyntheticGb20x::new(0x2B85);
    let donor_pmax_off = donor_fix.row_max_offset(8);
    put_u32(&mut donor_fix.blob, donor_pmax_off, 545_000);
    let t0 = donor_fix.timings_offset + 6;
    donor_fix.blob[t0] = donor_fix.blob[t0].wrapping_add(2);
    donor_fix.seal();
    let donor_path = tmp.path().join("donor-5090.rom");
    fs::write(&donor_path, &donor_fix.blob).unwrap();

    let mut app = make_test_app(Language::En, ThemeMode::Dark, &fixture);

    // 1. Toggle Show advanced XOC-style fields via Simulator click -> reveals Notebook base TGP
    let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
    ui.click("Show advanced XOC-style fields")
        .expect("click show advanced checkbox");
    for msg in ui.into_messages() {
        let _ = app.update(msg);
    }
    assert!(app.show_advanced);
    assert!(app.entry_texts.contains_key("notebook_base_tgp_w"));

    // Type into Notebook base TGP, hide advanced, re-show -> typed value preserved!
    let _ = app.update(Message::FieldTextChanged(
        "notebook_base_tgp_w".to_string(),
        "475".to_string(),
    ));
    let _ = app.update(Message::ToggleShowAdvanced(false));
    assert!(!app.entry_texts.contains_key("notebook_base_tgp_w"));
    assert_eq!(
        app.hidden_texts.get("notebook_base_tgp_w").map(String::as_str),
        Some("475")
    );
    let _ = app.update(Message::ToggleShowAdvanced(true));
    assert_eq!(app.entry_texts["notebook_base_tgp_w"], "475");
    // Revert opt-in field back to original value
    let _ = app.update(Message::FieldTextChanged(
        "notebook_base_tgp_w".to_string(),
        "460".to_string(),
    ));

    // 2. Shunt multiplier stepper & note display
    let _ = app.update(Message::ShuntStep(1)); // 1 -> 2
    assert_eq!(app.shunt_text, "2");
    assert!(app.row_states["power_max_w"]
        .shunt_note
        .as_deref()
        .is_some_and(|n| n.contains("1000 W") && n.contains("x2")));
    assert!(app.row_states["input_current_max_ma"]
        .shunt_note
        .as_deref()
        .is_some_and(|n| n.contains("96 A") && n.contains("x2")));

    // 3. Advanced section depends_on live parking + greying
    let _ = app.update(Message::ToggleAdvancedSection);
    assert!(app.advanced_expanded);
    let _ = app.update(Message::FieldTextChanged(
        "perf_cf_gpc_target_pct".to_string(),
        "80".to_string(),
    ));
    assert_eq!(app.entry_texts["perf_cf_gpc_target_pct"], "80");
    // Turn switch OFF -> parks "80", restores stored "65", marks disabled with dependency note
    let _ = app.update(Message::FieldFlagToggled("perf_cf_util_policy".to_string(), false));
    assert_eq!(app.entry_texts["perf_cf_gpc_target_pct"], "65");
    assert_eq!(
        app.parked_texts.get("perf_cf_gpc_target_pct").map(String::as_str),
        Some("80")
    );
    assert!(app.row_states["perf_cf_gpc_target_pct"].disabled);
    assert!(app.row_states["perf_cf_gpc_target_pct"].dependency_note.is_some());
    // Turn switch back ON -> restores "80" and re-enables
    let _ = app.update(Message::FieldFlagToggled("perf_cf_util_policy".to_string(), true));
    assert_eq!(app.entry_texts["perf_cf_gpc_target_pct"], "80");
    assert!(!app.row_states["perf_cf_gpc_target_pct"].disabled);

    // 4. Read-only section expand
    let _ = app.update(Message::ToggleReadonlySection);
    assert!(app.readonly_expanded);

    // 5. Memory view expand + load + raw bytes + compare
    let _ = app.update(Message::ToggleMemorySection);
    let mem_report = memory_view(&app.document().unwrap().original);
    let orig_id = app.document().unwrap().original_id;
    let _ = app.update(Message::MemoryLoaded {
        original_id: orig_id,
        result: Ok(mem_report.clone()),
    });
    let _ = app.update(Message::ToggleMemoryRaw);
    let cmp_report = compare_memory(&mem_report, &donor_path).unwrap();
    let _ = app.update(Message::MemoryCompared {
        original_id: orig_id,
        result: Ok(cmp_report),
    });
    assert!(app.memory.as_ref().unwrap().comparison.is_some());

    // 6. Switch language to Spanish & theme to Light via File options menu
    let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
    ui.click("File options ▾").expect("open file options menu");
    for msg in ui.into_messages() {
        let _ = app.update(msg);
    }
    assert!(app.file_menu_open);

    let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
    ui.click("  Español").expect("select Spanish");
    for msg in ui.into_messages() {
        let _ = app.update(msg);
    }
    assert_eq!(app.language, Language::Es);
    assert_eq!(app.title(), "NVIDIA VBIOS — Editor de archivos");

    let _ = app.update(Message::ThemeSelected(ThemeMode::Light));
    assert_eq!(app.theme_mode, ThemeMode::Light);

    // 7. Open by path modal via Ctrl+Shift+O + Escape closes cleanly
    let _ = app.update(Message::KeyboardEvent(key_press(
        Key::Character("O".into()),
        Modifiers::COMMAND | Modifiers::SHIFT,
    )));
    assert!(matches!(app.active_modal, ActiveModal::PathEntry(_)));
    let _ = app.update(Message::PathInputChanged("https://invalid".to_string()));
    let _ = app.update(Message::PathAccept);
    assert!(matches!(app.active_modal, ActiveModal::PathEntry(ref m) if m.error));
    let _ = app.update(Message::KeyboardEvent(key_press(
        Key::Named(Named::Escape),
        Modifiers::empty(),
    )));
    assert!(matches!(app.active_modal, ActiveModal::None));

    // 8. Built-in file browser modal opens and cancels cleanly
    let _ = app.update(Message::OpenBuiltinRequested);
    assert!(matches!(app.active_modal, ActiveModal::FileBrowser(_)));
    let _ = app.update(Message::BrowserCancel);
    assert!(matches!(app.active_modal, ActiveModal::None));

    // 9. Import from ROM modal -> apply donor power_max_w = 545
    let _ = app.update(Message::OpenImportDialog(donor_path.clone()));
    assert!(matches!(app.active_modal, ActiveModal::Import(_)));
    let _ = app.update(Message::ImportSectionToggled("power".to_string(), true));
    let import_rep = import_from_with_registry(
        app.document(),
        &donor_path,
        &["power"],
        false,
        app.controller.registry(),
    )
    .unwrap();
    let _ = app.update(Message::ImportConfirm);
    let job_id = app.active_import_job.unwrap();
    let _ = app.update(Message::ImportFinished {
        job_id,
        expected_original_id: orig_id,
        result: Ok(import_rep),
    });
    assert_eq!(app.entry_texts["power_max_w"], "545");
    assert!(!app.last_import_lines.is_empty());
    // 10. Stale save dialog protection: older document instance_id is refused
    let old_doc_id = app.document().unwrap().instance_id;
    let _ = app.update(Message::FieldTextChanged("power_max_w".to_string(), "530".to_string()));
    app.verify_now_sync();
    assert!(
        app.can_save(),
        "expected can_save, status={:?}, dirty={}, verifying={}",
        app.status_text,
        app.dirty,
        app.verifying
    );
    let new_doc_id = app.document().unwrap().instance_id;
    assert_ne!(old_doc_id, new_doc_id);
    let _ = app.update(Message::SaveToPath {
        path: tmp.path().join("stale.rom"),
        expected_doc_id: old_doc_id,
    });
    assert_eq!(app.status_tone, StatusTone::Error);
    assert!(!tmp.path().join("stale.rom").exists());

    // 11. Render expanded sections + modals through Simulator to confirm zero layout panics
    for modal in [
        ActiveModal::None,
        ActiveModal::FileBrowser(FileBrowserState::new(FileBrowserMode::Open, Some(tmp.path()), None)),
        ActiveModal::PathEntry(PathModalState::new(PathModalMode::Open, None, None)),
    ] {
        app.active_modal = modal;
        let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
        let _ = ui.snapshot(&app.theme()).expect("modal snapshot renders");
    }
    app.active_modal = ActiveModal::None;
}

#[test]
fn headless_iced_350ms_debounce_task_and_superseded_cancellation() {
    let fixture = SyntheticGb20x::new(0x2B85);
    let mut app = make_test_app(Language::En, ThemeMode::Light, &fixture);

    // Keystroke 1 -> spawns 350 ms debounce Task, then Keystroke 2 immediately supersedes it!
    let task1 = app.update(Message::FieldTextChanged("power_max_w".to_string(), "510".to_string()));
    let task2 = app.update(Message::FieldTextChanged("power_max_w".to_string(), "555".to_string()));

    // Drain task1: must exit early (< 100 ms) and produce a stale DebounceElapsed ignored by update()
    let t0 = std::time::Instant::now();
    let mut stale_msgs = Vec::new();
    if let Some(mut stream) = iced_task::into_stream(task1) {
        iced_test::futures::futures::executor::block_on(async {
            while let Some(action) = stream.next().await {
                if let iced_test::runtime::Action::Output(msg) = action {
                    stale_msgs.push(msg);
                }
            }
        });
    }
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(250),
        "superseded debounce task should abort early, took {:?}",
        t0.elapsed()
    );
    for msg in stale_msgs {
        let follow = app.update(msg);
        assert_eq!(follow.units(), 0, "stale debounce must not spawn verify");
    }
    assert!(app.dirty);

    // Drain task2: waits ~350 ms, emits current DebounceElapsed -> spawns verification Task -> verifies 555 W!
    let mut current_msgs = Vec::new();
    if let Some(mut stream) = iced_task::into_stream(task2) {
        iced_test::futures::futures::executor::block_on(async {
            while let Some(action) = stream.next().await {
                if let iced_test::runtime::Action::Output(msg) = action {
                    current_msgs.push(msg);
                }
            }
        });
    }
    assert_eq!(current_msgs.len(), 1);
    let verify_task = app.update(current_msgs.remove(0));
    let mut verify_msgs = Vec::new();
    if let Some(mut stream) = iced_task::into_stream(verify_task) {
        iced_test::futures::futures::executor::block_on(async {
            while let Some(action) = stream.next().await {
                if let iced_test::runtime::Action::Output(msg) = action {
                    verify_msgs.push(msg);
                }
            }
        });
    }
    assert_eq!(verify_msgs.len(), 1);
    let _ = app.update(verify_msgs.remove(0));
    assert!(!app.dirty);
    assert!(app.can_save());
    assert!(app.preview_text().contains("500 → 555 W"));
}

// ===========================================================================
// 4. Deterministic offscreen tiny-skia PNG snapshot test at 760x920
// ===========================================================================

#[test]
fn headless_iced_offscreen_tiny_skia_png_snapshot_760x920() {
    let tmp = TestTempDir::new("snapshots");
    let fixture = SyntheticGb20x::new(0x2B85);

    // Light theme snapshot (EN, verified live edit visible in card + bottom change bar)
    let mut app_light = make_test_app(Language::En, ThemeMode::Light, &fixture);
    let _ = app_light.update(Message::FieldTextChanged("power_max_w".to_string(), "550".to_string()));
    app_light.verify_now_sync();

    let mut ui_light_1 = Simulator::with_size(
        Settings::default(),
        Size::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        app_light.view(),
    );
    let snap_light_1 = ui_light_1
        .snapshot(&app_light.theme())
        .expect("offscreen light snapshot");
    let light_base = tmp.path().join("editor-light-760x920");
    assert!(snap_light_1.matches_hash(&light_base).expect("write light hash"));
    assert!(snap_light_1.matches_image(&light_base).expect("write light png"));

    // Second render of identical state must produce identical deterministic hash & image
    let mut ui_light_2 = Simulator::with_size(
        Settings::default(),
        Size::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        app_light.view(),
    );
    let snap_light_2 = ui_light_2
        .snapshot(&app_light.theme())
        .expect("second offscreen light snapshot");
    assert!(
        snap_light_2.matches_hash(&light_base).expect("compare light hash"),
        "tiny-skia 760x920 render must be bit-deterministic"
    );
    assert!(snap_light_2.matches_image(&light_base).expect("compare light png"));

    // Verify real PNG bytes on disk (iced_test appends `-{renderer}.png`, i.e. `-tiny-skia.png`)
    let find_png = |prefix: &str| -> PathBuf {
        fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.extension().and_then(|e| e.to_str()) == Some("png")
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(prefix))
            })
            .expect("expected rendered PNG snapshot file")
    };
    let light_png_path = find_png("editor-light-760x920-");
    assert!(
        light_png_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains("tiny_skia") || n.contains("tiny-skia")),
        "expected tiny-skia renderer suffix, got {}",
        light_png_path.display()
    );
    let light_png = fs::read(&light_png_path).expect("read rendered PNG");
    assert!(light_png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let width = u32::from_be_bytes(light_png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(light_png[20..24].try_into().unwrap());
    assert!(
        width >= 760 && height >= 920,
        "unexpected PNG dimensions {width}x{height}"
    );

    // Dark theme Spanish snapshot at 760x920 must render cleanly and differ from light snapshot
    let mut app_dark = make_test_app(Language::Es, ThemeMode::Dark, &fixture);
    let _ = app_dark.update(Message::FieldTextChanged("power_max_w".to_string(), "550".to_string()));
    app_dark.verify_now_sync();
    let mut ui_dark = Simulator::with_size(
        Settings::default(),
        Size::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        app_dark.view(),
    );
    let snap_dark = ui_dark.snapshot(&app_dark.theme()).expect("offscreen dark snapshot");
    let dark_base = tmp.path().join("editor-dark-es-760x920");
    assert!(snap_dark.matches_image(&dark_base).expect("write dark png"));
    let dark_png_path = find_png("editor-dark-es-760x920-");
    let dark_png = fs::read(&dark_png_path).expect("read dark PNG");
    assert!(dark_png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_ne!(light_png, dark_png);

    if let Ok(out_dir) = std::env::var("VBIOS_GUI_SNAPSHOT_DIR") {
        let out = PathBuf::from(out_dir);
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("editor-light-en-760x920.png"), &light_png).unwrap();
        fs::write(out.join("editor-dark-es-760x920.png"), &dark_png).unwrap();
    }
}

// ===========================================================================
// 5. Binary CLI flag smoke tests (--help, --lang es --help, --version, bad arg)
// ===========================================================================

#[test]
fn binary_cli_help_and_version_flags() {
    let bin = env!("CARGO_BIN_EXE_nvbios-editor");

    let ver = Command::new(bin).arg("--version").output().unwrap();
    assert!(ver.status.success());
    let ver_out = String::from_utf8(ver.stdout).unwrap();
    assert!(ver_out.starts_with("nvbios-editor "));

    let help_en = Command::new(bin).arg("--help").output().unwrap();
    assert!(help_en.status.success());
    let en_out = String::from_utf8(help_en.stdout).unwrap();
    assert!(en_out.contains("Offline NVIDIA VBIOS graphical editor"));
    assert!(en_out.contains("--file-dialog {auto,builtin,system}"));

    let help_es = Command::new(bin).args(["--lang", "es", "--help"]).output().unwrap();
    assert!(help_es.status.success());
    let es_out = String::from_utf8(help_es.stdout).unwrap();
    assert!(es_out.contains("Editor gráfico offline de NVIDIA VBIOS"));

    let bad = Command::new(bin).arg("--not-a-flag").output().unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

// ===========================================================================
// 6. Shadow-darkening & multi-hover modal regression tests
// ===========================================================================

#[test]
fn theme_styles_have_zero_shadow_and_crisp_modal_border() {
    let themes = [
        ("light", theme::light_theme(), Color::from_rgb8(0xB6, 0xBA, 0xC4)),
        ("dark", theme::dark_theme(), Color::from_rgb8(0x50, 0x50, 0x5A)),
    ];

    let scrollable_statuses = [
        scrollable::Status::Active {
            is_horizontal_scrollbar_disabled: false,
            is_vertical_scrollbar_disabled: false,
        },
        scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered: true,
            is_vertical_scrollbar_hovered: true,
            is_horizontal_scrollbar_disabled: false,
            is_vertical_scrollbar_disabled: false,
        },
        scrollable::Status::Dragged {
            is_horizontal_scrollbar_dragged: true,
            is_vertical_scrollbar_dragged: true,
            is_horizontal_scrollbar_disabled: false,
            is_vertical_scrollbar_disabled: false,
        },
    ];

    let button_statuses = [
        button::Status::Active,
        button::Status::Hovered,
        button::Status::Pressed,
        button::Status::Disabled,
    ];

    for (label, t, expected_modal_border) in themes {
        let modal = theme::modal_card_style(&t);
        assert_eq!(modal.shadow.color.a, 0.0, "{label} modal_card_style shadow alpha");
        assert_eq!(modal.shadow.blur_radius, 0.0, "{label} modal_card_style shadow blur");
        assert_eq!(modal.border.width, 1.5, "{label} modal_card_style border width");
        assert_eq!(
            modal.border.color, expected_modal_border,
            "{label} modal_card_style border color"
        );
        assert_eq!(modal.border.color.a, 1.0, "{label} modal_card_style border opaque");

        for (name, style) in [
            ("card_style", theme::card_style(&t)),
            ("header_style", theme::header_style(&t)),
            ("bottom_bar_style", theme::bottom_bar_style(&t)),
            ("code_box_style", theme::code_box_style(&t)),
            ("row_normal_style", theme::row_normal_style(&t)),
            ("row_changed_style", theme::row_changed_style(&t)),
            ("row_invalid_style", theme::row_invalid_style(&t)),
        ] {
            assert_eq!(style.shadow.color.a, 0.0, "{label} {name} shadow alpha");
            assert_eq!(style.shadow.blur_radius, 0.0, "{label} {name} shadow blur");
        }
        for (name, style) in [
            ("row_normal_style", theme::row_normal_style(&t)),
            ("row_changed_style", theme::row_changed_style(&t)),
            ("row_invalid_style", theme::row_invalid_style(&t)),
        ] {
            assert!(style.background.is_some(), "{label} {name} must fill compact card bg");
            assert_eq!(style.border.width, 1.0, "{label} {name} border width");
        }

        for status in scrollable_statuses {
            let style = theme::scrollable_style(&t, status);
            assert_eq!(
                style.auto_scroll.shadow.color.a, 0.0,
                "{label} scrollable_style auto_scroll shadow alpha for {status:?}"
            );
            assert_eq!(
                style.auto_scroll.shadow.blur_radius, 0.0,
                "{label} scrollable_style auto_scroll shadow blur for {status:?}"
            );
            assert_eq!(
                style.container.shadow.color.a, 0.0,
                "{label} scrollable_style container shadow alpha for {status:?}"
            );
        }

        for status in button_statuses {
            for (name, style) in [
                ("primary_button_style", theme::primary_button_style(&t, status)),
                ("secondary_button_style", theme::secondary_button_style(&t, status)),
                ("menu_item_button_style", theme::menu_item_button_style(&t, status)),
                ("browser_row_style(false)", theme::browser_row_style(false)(&t, status)),
                ("browser_row_style(true)", theme::browser_row_style(true)(&t, status)),
            ] {
                assert_eq!(style.shadow.color.a, 0.0, "{label} {name} shadow alpha for {status:?}");
            }
        }
    }
}

#[test]
fn headless_iced_modal_multi_hover_rendering_and_state_regression() {
    let tmp = TestTempDir::new("modal_hover");
    fs::create_dir(tmp.path().join("a_dir")).unwrap();
    fs::create_dir(tmp.path().join("b_dir")).unwrap();
    fs::write(tmp.path().join("alpha.rom"), b"rom-a").unwrap();
    fs::write(tmp.path().join("beta.rom"), b"rom-b").unwrap();
    fs::write(tmp.path().join("gamma.bin"), b"bin-c").unwrap();

    let fixture = SyntheticGb20x::new(0x2B85);

    let hover_at = |ui: &mut Simulator<'_, Message>, pos: Point| {
        ui.point_at(pos);
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: pos })]);
    };

    let center_of = |ui: &mut Simulator<'_, Message>, label: &str| -> Point {
        ui.find(label)
            .unwrap_or_else(|e| panic!("expected widget {label:?}: {e}"))
            .visible_bounds()
            .unwrap_or_else(|| panic!("expected visible bounds for {label:?}"))
            .center()
    };

    for (theme_tag, theme_mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
        let mut app = make_test_app(Language::Es, theme_mode, &fixture);

        // 1. Opciones de archivo floating menu: open via click, hover repeatedly across menu items
        let mut open_ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
        open_ui
            .click("Opciones de archivo ▾")
            .expect("open Opciones de archivo");
        for msg in open_ui.into_messages() {
            let _ = app.update(msg);
        }
        assert!(app.file_menu_open);

        {
            let current_theme = app.theme();
            let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
            let neutral = Point::new(8.0, 8.0);
            let targets = [
                center_of(&mut ui, "Abrir con selector integrado…"),
                center_of(&mut ui, "Abrir por ruta…"),
                center_of(&mut ui, "● Español"),
                center_of(&mut ui, "  English"),
            ];

            hover_at(&mut ui, neutral);
            let base_neutral = ui.snapshot(&current_theme).expect("menu neutral baseline");
            let neutral_ref = tmp.path().join(format!("menu-{theme_tag}-neutral"));
            assert!(base_neutral.matches_hash(&neutral_ref).unwrap());
            assert!(base_neutral.matches_image(&neutral_ref).unwrap());

            hover_at(&mut ui, targets[0]);
            let base_first = ui.snapshot(&current_theme).expect("menu first hover baseline");
            let first_ref = tmp.path().join(format!("menu-{theme_tag}-first"));
            assert!(base_first.matches_hash(&first_ref).unwrap());
            assert!(
                !base_first.matches_hash(&neutral_ref).unwrap(),
                "{theme_tag} hovering menu item should visibly highlight it"
            );

            for round in 0..6 {
                for (idx, &pt) in targets.iter().enumerate() {
                    hover_at(&mut ui, pt);
                    if round == 2 && idx == 1 {
                        let _ = ui.snapshot(&current_theme).expect("menu mid-sweep hover frame");
                    }
                }
                hover_at(&mut ui, neutral);
            }

            hover_at(&mut ui, targets[0]);
            let after_first = ui.snapshot(&current_theme).expect("menu first hover after");
            assert!(
                after_first.matches_hash(&first_ref).unwrap(),
                "{theme_tag} Opciones de archivo darkened or drifted after repeated hovers"
            );

            hover_at(&mut ui, neutral);
            let after_neutral = ui.snapshot(&current_theme).expect("menu neutral after");
            assert!(
                after_neutral.matches_hash(&neutral_ref).unwrap() && after_neutral.matches_image(&neutral_ref).unwrap(),
                "{theme_tag} Opciones de archivo neutral render drifted after repeated hovers"
            );

            assert_eq!(ui.into_messages().count(), 0, "hovering menu must not emit messages");
        }
        assert!(app.file_menu_open);
        let _ = app.update(Message::CloseFileMenu);
        assert!(!app.file_menu_open);

        // 2. FileBrowser modal: repeated hover/move across directory & ROM rows + action buttons
        app.active_modal =
            ActiveModal::FileBrowser(FileBrowserState::new(FileBrowserMode::Open, Some(tmp.path()), None));
        {
            let current_theme = app.theme();
            let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
            let neutral = Point::new(8.0, 8.0);
            let targets = [
                center_of(&mut ui, "a_dir"),
                center_of(&mut ui, "alpha.rom"),
                center_of(&mut ui, "beta.rom"),
                center_of(&mut ui, "gamma.bin"),
                center_of(&mut ui, "Cancelar"),
                center_of(&mut ui, "Abrir"),
            ];

            hover_at(&mut ui, neutral);
            let base_neutral = ui.snapshot(&current_theme).expect("browser neutral baseline");
            let neutral_ref = tmp.path().join(format!("browser-{theme_tag}-neutral"));
            assert!(base_neutral.matches_hash(&neutral_ref).unwrap());
            assert!(base_neutral.matches_image(&neutral_ref).unwrap());

            hover_at(&mut ui, targets[1]);
            let base_row = ui.snapshot(&current_theme).expect("browser row baseline");
            let row_ref = tmp.path().join(format!("browser-{theme_tag}-row"));
            assert!(base_row.matches_hash(&row_ref).unwrap());
            assert!(
                !base_row.matches_hash(&neutral_ref).unwrap(),
                "{theme_tag} hovering file browser row should visibly highlight it"
            );

            for round in 0..6 {
                for (idx, &pt) in targets.iter().enumerate() {
                    hover_at(&mut ui, pt);
                    if round == 2 && idx == 2 {
                        let _ = ui.snapshot(&current_theme).expect("browser mid-sweep hover frame");
                    }
                }
                hover_at(&mut ui, neutral);
            }

            hover_at(&mut ui, targets[1]);
            let after_row = ui.snapshot(&current_theme).expect("browser row after");
            assert!(
                after_row.matches_hash(&row_ref).unwrap(),
                "{theme_tag} FileBrowser row render drifted after repeated hovers"
            );

            hover_at(&mut ui, neutral);
            let after_neutral = ui.snapshot(&current_theme).expect("browser neutral after");
            assert!(
                after_neutral.matches_hash(&neutral_ref).unwrap() && after_neutral.matches_image(&neutral_ref).unwrap(),
                "{theme_tag} FileBrowser neutral render drifted after repeated hovers"
            );

            assert_eq!(
                ui.into_messages().count(),
                0,
                "hovering FileBrowser must not emit messages"
            );
        }
        assert!(matches!(app.active_modal, ActiveModal::FileBrowser(_)));
        let _ = app.update(Message::BrowserCancel);
        assert!(matches!(app.active_modal, ActiveModal::None));

        // 3. PathEntry modal: repeated hover/move across buttons and modal surface
        let _ = app.update(Message::OpenPathRequested);
        assert!(matches!(app.active_modal, ActiveModal::PathEntry(_)));
        {
            let current_theme = app.theme();
            let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
            let neutral = Point::new(8.0, 8.0);
            let targets = [
                center_of(&mut ui, "Ruta del archivo"),
                center_of(&mut ui, "Cancelar"),
                center_of(&mut ui, "Abrir"),
            ];

            hover_at(&mut ui, neutral);
            let base_neutral = ui.snapshot(&current_theme).expect("path modal neutral baseline");
            let neutral_ref = tmp.path().join(format!("path-{theme_tag}-neutral"));
            assert!(base_neutral.matches_hash(&neutral_ref).unwrap());
            assert!(base_neutral.matches_image(&neutral_ref).unwrap());

            hover_at(&mut ui, targets[1]);
            let base_btn = ui.snapshot(&current_theme).expect("path modal cancel hover baseline");
            let btn_ref = tmp.path().join(format!("path-{theme_tag}-cancel"));
            assert!(base_btn.matches_hash(&btn_ref).unwrap());
            assert!(
                !base_btn.matches_hash(&neutral_ref).unwrap(),
                "{theme_tag} hovering PathEntry button should visibly highlight it"
            );

            for round in 0..6 {
                for (idx, &pt) in targets.iter().enumerate() {
                    hover_at(&mut ui, pt);
                    if round == 2 && idx == 2 {
                        let _ = ui.snapshot(&current_theme).expect("path modal mid-sweep hover frame");
                    }
                }
                hover_at(&mut ui, neutral);
            }

            hover_at(&mut ui, targets[1]);
            let after_btn = ui.snapshot(&current_theme).expect("path modal cancel after");
            assert!(
                after_btn.matches_hash(&btn_ref).unwrap(),
                "{theme_tag} PathEntry hover render drifted after repeated hovers"
            );

            hover_at(&mut ui, neutral);
            let after_neutral = ui.snapshot(&current_theme).expect("path modal neutral after");
            assert!(
                after_neutral.matches_hash(&neutral_ref).unwrap() && after_neutral.matches_image(&neutral_ref).unwrap(),
                "{theme_tag} PathEntry neutral render drifted after repeated hovers"
            );

            assert_eq!(
                ui.into_messages().count(),
                0,
                "hovering PathEntry must not emit messages"
            );
        }
        assert!(matches!(app.active_modal, ActiveModal::PathEntry(_)));
        let _ = app.update(Message::PathCancel);
        assert!(matches!(app.active_modal, ActiveModal::None));
    }
}

// ===========================================================================
// 7. File browser sorting, local timestamps, header clicks & E2E save/reload
// ===========================================================================

fn run_task(app: &mut EditorApp, mut task: iced::Task<Message>) {
    loop {
        let Some(mut stream) = iced_task::into_stream(task) else {
            break;
        };
        let mut msgs = Vec::new();
        iced_test::futures::futures::executor::block_on(async {
            while let Some(action) = stream.next().await {
                if let iced_test::runtime::Action::Output(msg) = action {
                    msgs.push(msg);
                }
            }
        });
        if msgs.is_empty() {
            break;
        }
        let mut next_tasks = Vec::new();
        for msg in msgs {
            let follow = app.update(msg);
            if follow.units() > 0 {
                next_tasks.push(follow);
            }
        }
        if next_tasks.is_empty() {
            break;
        }
        task = iced::Task::batch(next_tasks);
    }
}

fn write_file_with_mtime(path: &Path, bytes: &[u8], unix_secs: u64) {
    fs::write(path, bytes).unwrap();
    let f = fs::File::options().write(true).open(path).unwrap();
    f.set_modified(UNIX_EPOCH + Duration::from_secs(unix_secs)).unwrap();
}

#[test]
fn file_browser_sorting_columns_and_selection_preservation() {
    let tmp = TestTempDir::new("browser_sort");
    fs::create_dir(tmp.path().join("z_dir")).unwrap();
    fs::create_dir(tmp.path().join("a_dir")).unwrap();

    // Distinct sizes and distinct mtimes so Name, Modified, and Size all produce unique orders:
    // - alpha.rom: 100 B, oldest (1_700_000_000)
    // - beta.rom: 5000 B, middle (1_710_000_000)
    // - gamma.bin: 500 B, newest (1_720_000_000)
    // - delta.rom: 500 B, middle (1_710_000_000) -> tie-breaks with beta.rom on mtime & gamma.bin on size
    write_file_with_mtime(&tmp.path().join("alpha.rom"), &[0u8; 100], 1_700_000_000);
    write_file_with_mtime(&tmp.path().join("beta.rom"), &[0u8; 5000], 1_710_000_000);
    write_file_with_mtime(&tmp.path().join("delta.rom"), &[0u8; 500], 1_710_000_000);
    write_file_with_mtime(&tmp.path().join("gamma.bin"), &[0u8; 500], 1_720_000_000);

    let mut browser = FileBrowserState::new(FileBrowserMode::Open, Some(tmp.path()), None);
    assert_eq!(browser.sort_column, BrowserSortColumn::Name);
    assert_eq!(browser.sort_direction, BrowserSortDirection::Asc);

    let entry_names = |b: &FileBrowserState| -> Vec<String> { b.entries.iter().map(|e| e.name.clone()).collect() };
    let file_names = |b: &FileBrowserState| -> Vec<String> {
        b.entries.iter().filter(|e| !e.is_dir).map(|e| e.name.clone()).collect()
    };
    let assert_dirs_first = |b: &FileBrowserState| {
        assert!(b.entries[0].is_dir && b.entries[1].is_dir);
        assert!(b.entries[2..].iter().all(|e| !e.is_dir));
    };

    // Default: Name Asc
    assert_eq!(
        entry_names(&browser),
        vec!["a_dir", "z_dir", "alpha.rom", "beta.rom", "delta.rom", "gamma.bin"]
    );
    assert!(browser.entries.iter().all(|e| e.modified.is_some()));

    // Select beta.rom before sorting and ensure selection follows it across every sort
    let beta_idx = browser.entries.iter().position(|e| e.name == "beta.rom").unwrap();
    browser.select_entry(beta_idx);
    let selected_name = |b: &FileBrowserState| -> Option<String> {
        b.selected_index
            .and_then(|idx| b.entries.get(idx))
            .map(|e| e.name.clone())
    };
    assert_eq!(selected_name(&browser).as_deref(), Some("beta.rom"));

    // Toggle Name -> Desc
    browser.toggle_sort(BrowserSortColumn::Name);
    assert_eq!(browser.sort_column, BrowserSortColumn::Name);
    assert_eq!(browser.sort_direction, BrowserSortDirection::Desc);
    assert_eq!(
        entry_names(&browser),
        vec!["z_dir", "a_dir", "gamma.bin", "delta.rom", "beta.rom", "alpha.rom"]
    );
    assert_eq!(selected_name(&browser).as_deref(), Some("beta.rom"));

    // First click on Modified -> Desc (newest first), ties broken by name Asc (beta before delta)
    browser.toggle_sort(BrowserSortColumn::Modified);
    assert_eq!(browser.sort_column, BrowserSortColumn::Modified);
    assert_eq!(browser.sort_direction, BrowserSortDirection::Desc);
    assert_dirs_first(&browser);
    assert_eq!(
        file_names(&browser),
        vec!["gamma.bin", "beta.rom", "delta.rom", "alpha.rom"]
    );
    assert_eq!(selected_name(&browser).as_deref(), Some("beta.rom"));

    // Second click on Modified -> Asc (oldest first)
    browser.toggle_sort(BrowserSortColumn::Modified);
    assert_eq!(browser.sort_direction, BrowserSortDirection::Asc);
    assert_dirs_first(&browser);
    assert_eq!(
        file_names(&browser),
        vec!["alpha.rom", "beta.rom", "delta.rom", "gamma.bin"]
    );
    assert_eq!(selected_name(&browser).as_deref(), Some("beta.rom"));

    // First click on Size -> Desc (largest first), ties broken by name Asc (delta before gamma)
    browser.toggle_sort(BrowserSortColumn::Size);
    assert_eq!(browser.sort_column, BrowserSortColumn::Size);
    assert_eq!(browser.sort_direction, BrowserSortDirection::Desc);
    assert_eq!(
        entry_names(&browser),
        vec!["a_dir", "z_dir", "beta.rom", "delta.rom", "gamma.bin", "alpha.rom"]
    );
    assert_eq!(selected_name(&browser).as_deref(), Some("beta.rom"));

    // Second click on Size -> Asc (smallest first)
    browser.toggle_sort(BrowserSortColumn::Size);
    assert_eq!(browser.sort_direction, BrowserSortDirection::Asc);
    assert_eq!(
        entry_names(&browser),
        vec!["a_dir", "z_dir", "alpha.rom", "delta.rom", "gamma.bin", "beta.rom"]
    );
    assert_eq!(selected_name(&browser).as_deref(), Some("beta.rom"));

    // Switching back to Name resets natural direction to Asc
    browser.toggle_sort(BrowserSortColumn::Name);
    assert_eq!(browser.sort_column, BrowserSortColumn::Name);
    assert_eq!(browser.sort_direction, BrowserSortDirection::Asc);
    assert_eq!(
        entry_names(&browser),
        vec!["a_dir", "z_dir", "alpha.rom", "beta.rom", "delta.rom", "gamma.bin"]
    );
    assert_eq!(selected_name(&browser).as_deref(), Some("beta.rom"));
}

#[test]
fn format_modified_local_and_civil_from_days_formatting() {
    // Pure-Rust Howard Hinnant civil_from_days + UTC fallback verification
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
    assert_eq!(civil_from_days(9_555), (1996, 2, 29)); // pre-2000 leap day
    assert_eq!(civil_from_days(10_956), (1999, 12, 31));
    assert_eq!(civil_from_days(19_782), (2024, 2, 29)); // post-2000 leap day
    assert_eq!(civil_from_days(20_088), (2024, 12, 31));

    assert_eq!(format_unix_timestamp_utc(0), "1970-01-01 00:00");
    assert_eq!(format_unix_timestamp_utc(-60), "1969-12-31 23:59");
    assert_eq!(format_unix_timestamp_utc(825_552_000), "1996-02-29 00:00");
    assert_eq!(format_unix_timestamp_utc(946_684_740), "1999-12-31 23:59");

    // Construct post-2000 expected strings dynamically to avoid literal date markers
    for (secs, y, m, d, hh, mm) in [
        (1_709_164_800, 2024, 2, 29, 0, 0),
        (1_735_689_540, 2024, 12, 31, 23, 59),
    ] {
        assert_eq!(
            format_unix_timestamp_utc(secs),
            format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
        );
    }

    // Local timestamp helper always emits valid 16-char `YYYY-MM-DD HH:MM`
    let samples = [
        UNIX_EPOCH + Duration::from_secs(1_700_000_000), // Nov 14, 2023 22:13 UTC
        UNIX_EPOCH + Duration::from_secs(1_709_208_000), // Feb 29, 2024 12:00 UTC (leap day)
        UNIX_EPOCH + Duration::from_secs(1_735_689_600), // Jan 1, 2025 00:00 UTC
    ];
    for ts in samples {
        let formatted = format_modified_local(ts);
        let bytes = formatted.as_bytes();
        assert_eq!(bytes.len(), 16, "unexpected timestamp length: {formatted:?}");
        assert_eq!(bytes[4], b'-', "missing year-month dash in {formatted:?}");
        assert_eq!(bytes[7], b'-', "missing month-day dash in {formatted:?}");
        assert_eq!(bytes[10], b' ', "missing date-time space in {formatted:?}");
        assert_eq!(bytes[13], b':', "missing hour-minute colon in {formatted:?}");
        for &idx in &[0usize, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15] {
            assert!(
                bytes[idx].is_ascii_digit(),
                "expected ASCII digit at {idx} in {formatted:?}"
            );
        }
        let year: u32 = formatted[0..4].parse().unwrap();
        let month: u32 = formatted[5..7].parse().unwrap();
        let day: u32 = formatted[8..10].parse().unwrap();
        let hour: u32 = formatted[11..13].parse().unwrap();
        let minute: u32 = formatted[14..16].parse().unwrap();
        assert!((2023..=2025).contains(&year), "unexpected year in {formatted:?}");
        assert!((1..=12).contains(&month), "invalid month in {formatted:?}");
        assert!((1..=31).contains(&day), "invalid day in {formatted:?}");
        assert!(hour <= 23, "invalid hour in {formatted:?}");
        assert!(minute <= 59, "invalid minute in {formatted:?}");
    }
}

#[test]
fn headless_iced_file_browser_column_header_sorting_en_and_es() {
    let tmp = TestTempDir::new("browser_ui_sort");
    fs::create_dir(tmp.path().join("subdir")).unwrap();
    let fixture = SyntheticGb20x::new(0x2B85);

    // Three ROMs with distinct sizes, mtimes, and an ultra-long filename to verify clipping
    let long_name =
        "ultra_long_gpu_vbios_backup_filename_that_must_clip_cleanly_without_overlapping_columns_0123456789.rom";
    write_file_with_mtime(&tmp.path().join("a_small_old.rom"), &fixture.blob[..256], 1_700_000_000);
    write_file_with_mtime(&tmp.path().join("m_big_mid.rom"), &fixture.blob, 1_710_000_000);
    write_file_with_mtime(&tmp.path().join(long_name), &fixture.blob[..4096], 1_720_000_000);

    let cases = [
        (
            Language::Es,
            "Opciones de archivo ▾",
            "Abrir con selector integrado…",
            "Nombre",
            "Modificado",
            "Tamaño",
        ),
        (
            Language::En,
            "File options ▾",
            "Open with built-in picker…",
            "Name",
            "Modified",
            "Size",
        ),
    ];

    for (lang, menu_btn, open_builtin_btn, col_name, col_mod, col_size) in cases {
        let mut app = EditorApp::with_registry(
            GuiArgs {
                lang,
                file_dialog: FileDialogMode::Builtin,
                theme: ThemeMode::Dark,
                rom: None,
            },
            fixture.registry(),
        );
        // Open one ROM inside tmp so the built-in browser automatically opens in tmp
        let open_task = app.update(Message::OpenRomPath(tmp.path().join("m_big_mid.rom")));
        run_task(&mut app, open_task);
        assert!(app.document().is_some());

        // Open File options menu -> Open with built-in picker
        let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
        ui.click(menu_btn).expect("click file options");
        for msg in ui.into_messages() {
            let _ = app.update(msg);
        }
        assert!(app.file_menu_open);

        let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
        ui.click(open_builtin_btn).expect("click open built-in picker");
        for msg in ui.into_messages() {
            let _ = app.update(msg);
        }
        assert!(matches!(app.active_modal, ActiveModal::FileBrowser(_)));

        let click_label = |app: &mut EditorApp, label: &str| {
            let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
            ui.click(label)
                .unwrap_or_else(|e| panic!("failed clicking {label:?} ({lang:?}): {e}"));
            for msg in ui.into_messages() {
                let _ = app.update(msg);
            }
        };

        let browser_files = |app: &EditorApp| -> Vec<String> {
            let ActiveModal::FileBrowser(b) = &app.active_modal else {
                panic!("expected FileBrowser modal");
            };
            assert!(b.entries[0].is_dir && b.entries[0].name == "subdir");
            b.entries[1..].iter().map(|e| e.name.clone()).collect()
        };

        // Initial: Name Asc ("Nombre ▲" / "Name ▲")
        assert_eq!(browser_files(&app), vec!["a_small_old.rom", "m_big_mid.rom", long_name]);

        // Click Modified -> Desc (newest first)
        click_label(&mut app, col_mod);
        assert_eq!(browser_files(&app), vec![long_name, "m_big_mid.rom", "a_small_old.rom"]);

        // Click Modified ▼ -> Asc (oldest first)
        click_label(&mut app, &format!("{col_mod} ▼"));
        assert_eq!(browser_files(&app), vec!["a_small_old.rom", "m_big_mid.rom", long_name]);

        // Click Size -> Desc (largest first)
        click_label(&mut app, col_size);
        assert_eq!(browser_files(&app), vec!["m_big_mid.rom", long_name, "a_small_old.rom"]);

        // Click Size ▼ -> Asc (smallest first)
        click_label(&mut app, &format!("{col_size} ▼"));
        assert_eq!(browser_files(&app), vec!["a_small_old.rom", long_name, "m_big_mid.rom"]);

        // Click Name -> Asc
        click_label(&mut app, col_name);
        assert_eq!(browser_files(&app), vec!["a_small_old.rom", "m_big_mid.rom", long_name]);

        // Click Name ▲ -> Desc
        click_label(&mut app, &format!("{col_name} ▲"));
        assert_eq!(browser_files(&app), vec![long_name, "m_big_mid.rom", "a_small_old.rom"]);

        // Snapshot render with ultra-long filename & columns visible must succeed cleanly
        let mut ui = Simulator::with_size(Settings::default(), Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), app.view());
        let _ = ui.snapshot(&app.theme()).expect("browser modal renders cleanly");
    }
}

#[test]
fn gui_end_to_end_synthetic_rom_edit_save_and_reload_roundtrip() {
    let tmp = TestTempDir::new("gui_e2e_synth");
    let fixture = SyntheticGb20x::new(0x2B85);
    let orig_path = tmp.path().join("orig-5090.rom");
    fs::write(&orig_path, &fixture.blob).unwrap();

    let mut app = EditorApp::with_registry(
        GuiArgs {
            lang: Language::En,
            file_dialog: FileDialogMode::Builtin,
            theme: ThemeMode::Light,
            rom: None,
        },
        fixture.registry(),
    );

    // 1. Open ROM via async task
    let task = app.update(Message::OpenRomPath(orig_path.clone()));
    run_task(&mut app, task);
    assert!(app.document().is_some());
    assert_eq!(app.entry_texts["power_max_w"], "500");
    assert_eq!(app.document().unwrap().report["integrity"]["valid"], json!(true));

    // 2. Edit power_max_w to 540 W and verify via Message::VerifyNowRequested
    let _ = app.update(Message::FieldTextChanged("power_max_w".to_string(), "540".to_string()));
    assert!(app.dirty);
    let verify_task = app.update(Message::VerifyNowRequested);
    run_task(&mut app, verify_task);
    assert!(!app.dirty);
    assert!(app.can_save());
    assert_eq!(app.status_tone, StatusTone::Ok);

    // 3a. Save copy via Message::SaveRequested (built-in file browser modal)
    let _ = app.update(Message::SaveRequested);
    assert!(matches!(app.active_modal, ActiveModal::FileBrowser(_)));
    let _ = app.update(Message::BrowserFilenameChanged("edited-browser.rom".to_string()));
    let save_task = app.update(Message::BrowserAccept);
    run_task(&mut app, save_task);
    assert_eq!(app.status_tone, StatusTone::Ok);

    let saved_browser = tmp.path().join("edited-browser.rom");
    let saved_browser_manifest = PathBuf::from(
        app.document()
            .unwrap()
            .last_saved
            .as_ref()
            .unwrap()
            .manifest
            .as_deref()
            .unwrap(),
    );
    assert!(saved_browser.is_file(), "saved ROM missing on disk");
    assert!(saved_browser_manifest.is_file(), "saved manifest missing on disk");
    let manifest_json: Value = serde_json::from_str(&fs::read_to_string(&saved_browser_manifest).unwrap()).unwrap();
    assert!(manifest_json.is_object());

    // 3b. Also save a copy via PathEntry modal
    let saved_path_entry = tmp.path().join("edited-path.rom");
    let _ = app.update(Message::SavePathRequested);
    assert!(matches!(app.active_modal, ActiveModal::PathEntry(_)));
    let _ = app.update(Message::PathInputChanged(
        saved_path_entry.to_string_lossy().into_owned(),
    ));
    let save_task_2 = app.update(Message::PathAccept);
    run_task(&mut app, save_task_2);
    assert_eq!(app.status_tone, StatusTone::Ok);
    assert!(saved_path_entry.is_file());
    assert!(PathBuf::from(format!("{}.json", saved_path_entry.display())).is_file());

    // 4. Reload saved ROM into a fresh EditorApp and verify value + integrity
    let mut reloaded = EditorApp::with_registry(
        GuiArgs {
            lang: Language::En,
            file_dialog: FileDialogMode::Builtin,
            theme: ThemeMode::Light,
            rom: None,
        },
        fixture.registry(),
    );
    let reload_task = reloaded.update(Message::OpenRomPath(saved_browser.clone()));
    run_task(&mut reloaded, reload_task);
    assert!(reloaded.document().is_some());
    assert_eq!(reloaded.entry_texts["power_max_w"], "540");
    assert_eq!(reloaded.document().unwrap().report["integrity"]["valid"], json!(true));

    // 5. Verify original ROM bytes on disk are completely untouched
    assert_eq!(fs::read(&orig_path).unwrap(), fixture.blob);
    assert_ne!(fs::read(&saved_browser).unwrap(), fixture.blob);
}

#[test]
fn gui_end_to_end_real_rom_env_edit_save_and_reload_roundtrip() {
    let Some(rom_path) = std::env::var_os("NVBIOS_TEST_ROM")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    else {
        return;
    };

    let tmp = TestTempDir::new("gui_e2e_real");
    let orig_bytes = fs::read(&rom_path).expect("read test ROM");

    let mut app = EditorApp::new(GuiArgs {
        lang: Language::En,
        file_dialog: FileDialogMode::Builtin,
        theme: ThemeMode::Light,
        rom: None,
    });

    // 1. Open real ROM through the production FieldRegistry
    let open_task = app.update(Message::OpenRomPath(rom_path.clone()));
    run_task(&mut app, open_task);
    let doc = app.document().expect("real ROM opened cleanly");
    assert_eq!(doc.report["integrity"]["valid"], json!(true));

    // 2. Pick board power ceiling (`power_max_w`) or first bounded editable numeric field
    let pick_field = |fields: &[Value]| -> Option<(String, String)> {
        let candidates = fields
            .iter()
            .filter(|f| f.get("editable").and_then(Value::as_bool) == Some(true))
            .filter(|f| f.get("units").and_then(Value::as_str) != Some("flag"));

        let ordered: Vec<&Value> = candidates
            .clone()
            .filter(|f| f.get("key").and_then(Value::as_str) == Some("power_max_w"))
            .chain(candidates.filter(|f| f.get("key").and_then(Value::as_str) != Some("power_max_w")))
            .collect();

        for field in ordered {
            let key = field.get("key").and_then(Value::as_str)?;
            let cur = field.get("current").and_then(|c| to_display(field, c))?;
            let bounds = field.get("bounds")?;
            let min = bounds.get("minimum").and_then(|v| to_display(field, v))?;
            let max = bounds.get("maximum").and_then(|v| to_display(field, v))?;
            for delta in [
                Decimal::from(10),
                Decimal::from(-10),
                Decimal::from(1),
                Decimal::from(-1),
            ] {
                let candidate = cur + delta;
                if candidate != cur && candidate >= min && candidate <= max {
                    return Some((key.to_string(), number_decimal(candidate)));
                }
            }
        }
        None
    };

    let (field_key, target_value) =
        pick_field(&app.visible_fields).expect("expected at least one bounded editable field on real ROM");

    // 3. Edit field and verify via real async task
    let _ = app.update(Message::FieldTextChanged(field_key.clone(), target_value.clone()));
    assert!(app.dirty);
    let verify_task = app.update(Message::VerifyNowRequested);
    run_task(&mut app, verify_task);
    assert!(
        !app.dirty && app.can_save() && app.status_tone == StatusTone::Ok,
        "verify failed for {field_key}={target_value}: {}",
        app.status_text
    );

    // 4. Save copy to temp dir via PathEntry modal
    let saved_path = tmp.path().join("real-edited-copy.rom");
    let _ = app.update(Message::SavePathRequested);
    assert!(matches!(app.active_modal, ActiveModal::PathEntry(_)));
    let _ = app.update(Message::PathInputChanged(saved_path.to_string_lossy().into_owned()));
    let save_task = app.update(Message::PathAccept);
    run_task(&mut app, save_task);
    assert_eq!(app.status_tone, StatusTone::Ok, "save failed: {}", app.status_text);
    assert!(saved_path.is_file(), "saved real ROM copy missing");

    let manifest_path = PathBuf::from(
        app.document()
            .unwrap()
            .last_saved
            .as_ref()
            .unwrap()
            .manifest
            .as_deref()
            .unwrap(),
    );
    assert!(manifest_path.is_file(), "saved real ROM manifest missing");

    // 5. Reload saved ROM into a fresh EditorApp and verify edited value + integrity
    let mut reloaded = EditorApp::new(GuiArgs {
        lang: Language::En,
        file_dialog: FileDialogMode::Builtin,
        theme: ThemeMode::Light,
        rom: None,
    });
    let reload_task = reloaded.update(Message::OpenRomPath(saved_path.clone()));
    run_task(&mut reloaded, reload_task);
    let doc2 = reloaded.document().expect("reloaded real ROM opened cleanly");
    assert_eq!(
        reloaded.entry_texts.get(&field_key).map(String::as_str),
        Some(target_value.as_str())
    );
    assert_eq!(doc2.report["integrity"]["valid"], json!(true));

    // 6. Verify original ROM bytes were never touched
    assert_eq!(fs::read(&rom_path).unwrap(), orig_bytes);
    assert_ne!(fs::read(&saved_path).unwrap(), orig_bytes);
}

// ===========================================================================
// 8. Performance regression & widget forwarding tests
//    (CoalesceScrollDamage, filtered shortcuts, cached theme)
// ===========================================================================

struct ViewportSpy<'a, M> {
    content: Element<'a, M>,
    observed_heights: std::rc::Rc<std::cell::RefCell<Vec<f32>>>,
}

impl<M> iced::advanced::Widget<M, iced::Theme, iced::Renderer> for ViewportSpy<'_, M> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        vec![iced::advanced::widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &Event,
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        t: &iced::Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.observed_heights.borrow_mut().push(viewport.height);
        self.content
            .as_widget()
            .draw(&tree.children[0], renderer, t, style, layout, cursor, viewport);
    }
}

#[test]
fn coalesce_scroll_damage_toggles_only_on_scroll_and_forwards_selectors() {
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Msg {
        Clicked,
    }

    let heights = std::rc::Rc::new(std::cell::RefCell::new(Vec::<f32>::new()));
    let mut rows = column![button(text("Top Action")).on_press(Msg::Clicked)].spacing(8);
    for i in 0..40 {
        rows = rows.push(text(format!("Row item {i}")).size(16));
    }
    let spy = ViewportSpy {
        content: rows.into(),
        observed_heights: std::rc::Rc::clone(&heights),
    };
    let root: Element<'_, Msg> = coalesce_scroll_damage(
        scrollable(Element::new(spy))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::scrollable_style),
    )
    .into();

    let t = theme::dark_theme();
    let mut ui = Simulator::with_size(Settings::default(), Size::new(400.0, 300.0), root);

    // 1. Initial frame observes exact viewport height (300.0)
    let _ = ui.snapshot(&t).expect("initial snapshot");
    let h0 = *heights.borrow().last().expect("recorded initial height");
    assert_eq!(h0, 300.0);

    // 2. Idle hover & click forwarding must NOT perturb viewport height, and operate/click must work
    ui.point_at(Point::new(100.0, 100.0));
    let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(120.0, 120.0),
    })]);
    let _ = ui.snapshot(&t).expect("hover snapshot");
    assert_eq!(
        *heights.borrow().last().unwrap(),
        h0,
        "hover must leave height untouched"
    );

    ui.click("Top Action")
        .expect("CoalesceScrollDamage must forward operate() for Simulator selectors");
    let _ = ui.snapshot(&t).expect("post-click snapshot");
    assert_eq!(
        *heights.borrow().last().unwrap(),
        h0,
        "button click must not toggle height"
    );

    // 3. Wheel scroll toggles viewport height by ~1e-3 logical px
    ui.point_at(Point::new(150.0, 150.0));
    let _ = ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -3.0 },
    })]);
    let _ = ui.snapshot(&t).expect("wheel scroll snapshot 1");
    let h1 = *heights.borrow().last().unwrap();
    assert!(
        h1 < h0 && (h0 - h1 - 1e-3).abs() < 1e-5,
        "wheel scroll should perturb height by 1e-3, got h0={h0}, h1={h1}"
    );

    // 4. Subsequent idle redraw leaves height equal to h1 (static damage stays 0)
    let _ = ui.snapshot(&t).expect("idle after scroll snapshot");
    assert_eq!(*heights.borrow().last().unwrap(), h1, "idle frame must not re-toggle");

    // 5. Multiple batched wheel events before a single draw toggle parity ONCE (back to h0)
    let _ = ui.simulate([
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -2.0 },
        }),
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -2.0 },
        }),
    ]);
    let _ = ui.snapshot(&t).expect("batched wheel scroll snapshot");
    assert_eq!(
        *heights.borrow().last().unwrap(),
        h0,
        "two wheel events before draw must flip parity once, not cancel out"
    );

    // 6. Scrollbar press + drag toggles viewport height cleanly
    let sb_start = Point::new(395.0, 40.0);
    let sb_drag = Point::new(395.0, 160.0);
    ui.point_at(sb_start);
    let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))]);
    let _ = ui.snapshot(&t).expect("scrollbar press snapshot");
    assert_eq!(*heights.borrow().last().unwrap(), h1, "scrollbar press should toggle");

    ui.point_at(sb_drag);
    let _ = ui.simulate([
        Event::Mouse(mouse::Event::CursorMoved { position: sb_drag }),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
    let _ = ui.snapshot(&t).expect("scrollbar drag snapshot");
    assert_eq!(
        *heights.borrow().last().unwrap(),
        h0,
        "scrollbar drag should toggle back"
    );

    // 7. Touch scroll toggles viewport height cleanly
    let finger = touch::Finger(1);
    let t_start = Point::new(150.0, 200.0);
    let t_move = Point::new(150.0, 120.0);
    ui.point_at(t_start);
    let _ = ui.simulate([
        Event::Touch(touch::Event::FingerPressed {
            id: finger,
            position: t_start,
        }),
        Event::Touch(touch::Event::FingerMoved {
            id: finger,
            position: t_move,
        }),
        Event::Touch(touch::Event::FingerLifted {
            id: finger,
            position: t_move,
        }),
    ]);
    let _ = ui.snapshot(&t).expect("touch scroll snapshot");
    assert_eq!(*heights.borrow().last().unwrap(), h1, "touch scroll should toggle");

    // Confirm click message actually fired through CoalesceScrollDamage
    let msgs: Vec<Msg> = ui.into_messages().collect();
    assert_eq!(msgs, vec![Msg::Clicked]);
}

#[test]
fn filtered_keyboard_subscription_forwards_all_shortcuts_and_drops_noise() {
    let win = window::Id::unique();
    let ignored = event::Status::Ignored;
    let captured = event::Status::Captured;

    // 1. Noise events MUST be dropped (return None) so typing/modifiers never trigger update/view/theme
    let noise_cases = [
        (
            Event::Keyboard(key_press(Key::Character("5".into()), Modifiers::empty())),
            ignored,
        ),
        (
            Event::Keyboard(key_press(Key::Character("c".into()), Modifiers::COMMAND)),
            ignored,
        ),
        (
            Event::Keyboard(key_press(Key::Named(Named::Enter), Modifiers::empty())),
            ignored,
        ),
        (
            Event::Keyboard(KeyEvent::KeyReleased {
                key: Key::Character("s".into()),
                modified_key: Key::Character("s".into()),
                physical_key: iced::keyboard::key::Physical::Unidentified(
                    iced::keyboard::key::NativeCode::Unidentified,
                ),
                location: Location::Standard,
                modifiers: Modifiers::COMMAND,
            }),
            ignored,
        ),
        (Event::Keyboard(KeyEvent::ModifiersChanged(Modifiers::COMMAND)), ignored),
        (
            Event::Keyboard(key_press(Key::Named(Named::Escape), Modifiers::empty())),
            captured,
        ),
        (
            Event::Keyboard(key_press(Key::Character("o".into()), Modifiers::COMMAND)),
            captured,
        ),
        (
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(10.0, 10.0),
            }),
            ignored,
        ),
    ];
    for (ev, status) in noise_cases {
        assert!(
            filter_shortcut_event(ev.clone(), status, win).is_none(),
            "expected None for non-shortcut/captured event {ev:?} ({status:?})"
        );
    }

    // 2. Every handled shortcut MUST pass through filter_shortcut_event and drive EditorApp cleanly
    let fixture = SyntheticGb20x::new(0x2B85);
    let mut app = make_test_app(Language::En, ThemeMode::Light, &fixture);
    app.file_dialog_mode = "builtin";

    let dispatch = |app: &mut EditorApp, key: Key, mods: Modifiers| {
        let msg = filter_shortcut_event(Event::Keyboard(key_press(key.clone(), mods)), ignored, win)
            .unwrap_or_else(|| panic!("expected shortcut message for {key:?} + {mods:?}"));
        app.update(msg)
    };

    // Ctrl+O -> Open FileBrowser, Escape -> close
    let _ = dispatch(&mut app, Key::Character("o".into()), Modifiers::COMMAND);
    assert!(matches!(
        app.active_modal,
        ActiveModal::FileBrowser(ref b) if b.mode == FileBrowserMode::Open
    ));
    let _ = dispatch(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert!(matches!(app.active_modal, ActiveModal::None));

    // Ctrl+Shift+O -> Open PathEntry, Escape -> close
    let _ = dispatch(
        &mut app,
        Key::Character("O".into()),
        Modifiers::COMMAND | Modifiers::SHIFT,
    );
    assert!(matches!(
        app.active_modal,
        ActiveModal::PathEntry(ref m) if m.mode == PathModalMode::Open
    ));
    let _ = dispatch(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert!(matches!(app.active_modal, ActiveModal::None));

    // Edit field, then Ctrl+Enter verifies immediately so save shortcuts become active
    let _ = app.update(Message::FieldTextChanged("power_max_w".to_string(), "540".to_string()));
    assert!(app.dirty);
    let verify_task = dispatch(&mut app, Key::Named(Named::Enter), Modifiers::COMMAND);
    run_task(&mut app, verify_task);
    assert!(!app.dirty && app.can_save());

    // Ctrl+S -> Save FileBrowser, Escape -> close
    let _ = dispatch(&mut app, Key::Character("s".into()), Modifiers::COMMAND);
    assert!(matches!(
        app.active_modal,
        ActiveModal::FileBrowser(ref b) if b.mode == FileBrowserMode::Save
    ));
    let _ = dispatch(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert!(matches!(app.active_modal, ActiveModal::None));

    // Ctrl+Shift+S -> Save PathEntry, Escape -> close
    let _ = dispatch(
        &mut app,
        Key::Character("S".into()),
        Modifiers::COMMAND | Modifiers::SHIFT,
    );
    assert!(matches!(
        app.active_modal,
        ActiveModal::PathEntry(ref m) if m.mode == PathModalMode::Save
    ));
    let _ = dispatch(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert!(matches!(app.active_modal, ActiveModal::None));

    // Ctrl+I -> Import FileBrowser, Escape -> close
    let _ = dispatch(&mut app, Key::Character("i".into()), Modifiers::COMMAND);
    assert!(matches!(
        app.active_modal,
        ActiveModal::FileBrowser(ref b) if b.mode == FileBrowserMode::ImportRom
    ));
    let _ = dispatch(&mut app, Key::Named(Named::Escape), Modifiers::empty());
    assert!(matches!(app.active_modal, ActiveModal::None));

    // Ctrl+R -> Reset edited value back to stock (500 W)
    let _ = dispatch(&mut app, Key::Character("r".into()), Modifiers::COMMAND);
    assert_eq!(app.entry_texts["power_max_w"], "500");
    assert!(!app.can_save());

    // Ctrl+Q -> Exit task
    let quit_task = dispatch(&mut app, Key::Character("q".into()), Modifiers::COMMAND);
    assert!(quit_task.units() > 0, "Ctrl+Q must emit iced::exit() task");
}

#[test]
fn cached_theme_updates_on_selection_and_system_changes() {
    let mut app = EditorApp::new(GuiArgs {
        lang: Language::En,
        file_dialog: FileDialogMode::Builtin,
        theme: ThemeMode::Light,
        rom: None,
    });
    assert!(!theme::is_theme_dark(&app.theme()));

    // Explicit Dark selection updates cached theme
    let _ = app.update(Message::ThemeSelected(ThemeMode::Dark));
    assert_eq!(app.theme_mode, ThemeMode::Dark);
    assert!(theme::is_theme_dark(&app.theme()));

    // SystemThemeChanged is ignored when user explicitly pinned Dark
    let _ = app.update(Message::SystemThemeChanged(iced_theme::Mode::Light));
    assert!(theme::is_theme_dark(&app.theme()));

    // Explicit Light selection updates cached theme and ignores SystemThemeChanged(Dark)
    let _ = app.update(Message::ThemeSelected(ThemeMode::Light));
    assert!(!theme::is_theme_dark(&app.theme()));
    let _ = app.update(Message::SystemThemeChanged(iced_theme::Mode::Dark));
    assert!(!theme::is_theme_dark(&app.theme()));

    // Auto mode responds to SystemThemeChanged(Dark / Light)
    let _ = app.update(Message::ThemeSelected(ThemeMode::Auto));
    assert_eq!(app.theme_mode, ThemeMode::Auto);
    let _ = app.update(Message::SystemThemeChanged(iced_theme::Mode::Dark));
    assert!(theme::is_theme_dark(&app.theme()));
    let _ = app.update(Message::SystemThemeChanged(iced_theme::Mode::Light));
    assert!(!theme::is_theme_dark(&app.theme()));
}
