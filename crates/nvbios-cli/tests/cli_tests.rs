//! End-to-end integration tests for the `nvbios` CLI binary and relocation wiring.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use vbios_core::editor::{inspect_image, loader_outputs, save_with_loaders, EditResult};
use vbios_core::rom::image::{from_bytes, sha256_hex, sha384_bytes};
use vbios_core::rom::structure::{vfe_hook_equation, VFE_HOOK_VARIABLE};

const BIN: &str = env!("CARGO_BIN_EXE_nvbios");

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("nvbios-cli-test-{label}-{pid}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct CliOut {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl CliOut {
    fn stdout_str(&self) -> String {
        String::from_utf8(self.stdout.clone()).expect("stdout valid UTF-8")
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.stdout).unwrap_or_else(|e| {
            panic!(
                "stdout is not valid JSON ({e}): {:?}",
                String::from_utf8_lossy(&self.stdout)
            )
        })
    }
}

fn run_cli(args: &[&str]) -> CliOut {
    run_cli_in(BIN, args, None)
}

fn run_cli_cwd(args: &[&str], cwd: &Path) -> CliOut {
    run_cli_in(BIN, args, Some(cwd))
}

fn spawn_output_retry_etxtbsy(cmd: &mut Command) -> std::process::Output {
    // On Linux, parallel test threads calling fork/exec while another thread writes a freshly
    // created executable can transiently hold an inherited writable FD until execve closes it,
    // causing ETXTBSY (ExecutableFileBusy). Retry briefly with backoff.
    let mut last_err = None;
    for attempt in 0..25u64 {
        match cmd.output() {
            Ok(out) => return out,
            Err(err) if err.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                last_err = Some(err);
                std::thread::sleep(std::time::Duration::from_millis(5 * (attempt + 1).min(10)));
            }
            Err(err) => panic!("spawn nvbios: {err}"),
        }
    }
    panic!("spawn nvbios failed after ETXTBSY retries: {last_err:?}");
}

fn run_cli_in(bin: impl AsRef<Path>, args: &[&str], cwd: Option<&Path>) -> CliOut {
    let mut cmd = Command::new(bin.as_ref());
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = spawn_output_retry_etxtbsy(&mut cmd);
    CliOut {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: out.stderr,
    }
}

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

/// Builds a minimal valid Blackwell GB20x ROM with optional installed runtime voltage-offset hooks.
fn build_synthetic_gb20x(with_hooks: bool) -> Vec<u8> {
    let device: u16 = 0x2B85;
    let legacy_start = 0usize;
    let legacy_size = 0x2000usize;
    let efi_start = legacy_start + legacy_size;
    let efi_size = 0x0400usize;
    let meta_start = efi_start + efi_size;
    let meta_size = 0x1000usize;
    let npds_start = meta_start + meta_size;
    let npds_size = 0x10000usize;
    let mut blob = vec![0u8; npds_start + npds_size];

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

    // BIT header ('P')
    let bit_at = 0x0700usize;
    let bit_p_data = 0x0800usize;
    let bit_p_size = 0x0100usize;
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

    // Rail table at legacy + 0x0B00 (1 rail: NVVDD with REL, ALT, OV, VMIN)
    let rail_offset = 0x0B00usize;
    blob[rail_offset..rail_offset + 5].copy_from_slice(&[0x30, 5, 0x41, 1, 0]);
    let r0 = rail_offset + 5;
    blob[r0] = 1;
    blob[r0 + 1] = 1; // NVVDD
    for sel in [
        0x05usize, 0x07, 0x09, 0x0B, 0x0D, 0x0F, 0x11, 0x13, 0x15, 0x17, 0x19, 0x1B, 0x1D, 0x1F, 0x21, 0x23, 0x25,
        0x27, 0x29, 0x2B, 0x2D, 0x2F,
    ] {
        put_u16(&mut blob, r0 + sel, 0xFFFF);
    }
    put_u32(&mut blob, r0 + 0x19, 800_000);
    if with_hooks {
        // Selectors point to wrapper equations 4, 5, 6, 7 wrapping targets 0, 1, 2, 3
        put_u16(&mut blob, r0 + 0x0D, 4); // REL -> wrapper 4 (next 0)
        put_u16(&mut blob, r0 + 0x0F, 5); // ALT -> wrapper 5 (next 1)
        put_u16(&mut blob, r0 + 0x11, 6); // OV  -> wrapper 6 (next 2)
        put_u16(&mut blob, r0 + 0x13, 7); // VMIN -> wrapper 7 (next 3)
    } else {
        put_u16(&mut blob, r0 + 0x0D, 0);
        put_u16(&mut blob, r0 + 0x0F, 1);
        put_u16(&mut blob, r0 + 0x11, 2);
        put_u16(&mut blob, r0 + 0x13, 3);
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
    blob[efi_pcir + 0x15] = 0x00;
    fix_checksum(&mut blob[efi_start..efi_start + efi_size]);

    // Metadata image (0xE0)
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

    // VFE table inside object 0x14 at npds + 0x0200 (2048 equations -> size 0xE600)
    let vfe_offset = npds_start + 0x0200;
    put_u32(&mut blob, bit_p_data + 0x20, virt(vfe_offset));
    blob[vfe_offset..vfe_offset + 6].copy_from_slice(&[0x30, 0x0E, 0x1D, 0xFF, 0x19, 0x00]);
    blob[vfe_offset + 6] = 0x00;
    blob[vfe_offset + 7..vfe_offset + 14].copy_from_slice(&[0x00, 0x00, 0x01, 0x08, 0x05, 0x00, 0x20]);

    let vars_base = vfe_offset + 0x0E;
    // Var 0: stock reference template variable (class 9)
    blob[vars_base..vars_base + 29].copy_from_slice(&VFE_HOOK_VARIABLE);
    if with_hooks {
        for slot in 0..4usize {
            let v_off = vars_base + 29 * (1 + slot);
            blob[v_off..v_off + 29].copy_from_slice(&VFE_HOOK_VARIABLE);
        }
    }

    let eq_base = vars_base + 255 * 29;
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
    write_const_eq(&mut blob, 3, 750_000.0);
    if with_hooks {
        for slot in 0..4usize {
            let eq = vfe_hook_equation((1 + slot) as u8, slot as u16);
            let at = eq_base + (4 + slot) * 25;
            blob[at..at + 25].copy_from_slice(&eq);
        }
    }

    // Main object directory inside metadata image (header at meta + 0x0300, digest at meta + 0x0209)
    let dir_at = meta_start + 0x0300;
    let obj_specs: [(u32, usize, usize); 3] = [
        (0xFB, meta_start + 0x0780, 0x80),
        (0xBE, meta_pcir, 0x80),
        (0x14, vfe_offset, 0xE600),
    ];
    let base = dir_at + 16 + obj_specs.len() * 60;
    put_u32(&mut blob, dir_at, 3);
    put_u32(&mut blob, dir_at + 4, 16);
    put_u32(&mut blob, dir_at + 8, obj_specs.len() as u32);
    put_u32(&mut blob, dir_at + 12, u32::from(device));
    for (i, &(oid, data, size)) in obj_specs.iter().enumerate() {
        let h = dir_at + 16 + i * 60;
        put_u32(&mut blob, h, oid);
        put_u32(&mut blob, h + 4, (data - base) as u32);
        put_u32(&mut blob, h + 8, size as u32);
        let d = sha384_bytes(&blob[data..data + size]);
        blob[h + 12..h + 60].copy_from_slice(&d);
    }
    let dir_digest = sha384_bytes(&blob[dir_at..base]);
    blob[meta_start + 0x0209..meta_start + 0x0209 + 48].copy_from_slice(&dir_digest);

    // Legacy object directory (header at legacy + 0x0300, digest at legacy + 0x0209)
    let ldir_at = legacy_start + 0x0300;
    let rail_size = 5 + 65;
    let lspecs: [(u32, usize, usize); 3] = [
        (0xFA, legacy_start + 0x0580, 0x80),
        (0xBD, legacy_pcir, 0x80),
        (0x21, rail_offset, rail_size),
    ];
    let lbase = ldir_at + 16 + lspecs.len() * 60;
    put_u32(&mut blob, ldir_at, 3);
    put_u32(&mut blob, ldir_at + 4, 16);
    put_u32(&mut blob, ldir_at + 8, lspecs.len() as u32);
    put_u32(&mut blob, ldir_at + 12, u32::from(device));
    for (i, &(oid, data, size)) in lspecs.iter().enumerate() {
        let h = ldir_at + 16 + i * 60;
        put_u32(&mut blob, h, oid);
        put_u32(&mut blob, h + 4, (data - lbase) as u32);
        put_u32(&mut blob, h + 8, size as u32);
        let d = sha384_bytes(&blob[data..data + size]);
        blob[h + 12..h + 60].copy_from_slice(&d);
    }
    let ldir_digest = sha384_bytes(&blob[ldir_at..lbase]);
    blob[legacy_start + 0x0209..legacy_start + 0x0209 + 48].copy_from_slice(&ldir_digest);

    // Seal checksums
    fix_checksum(&mut blob[legacy_start..legacy_start + legacy_size]);
    fix_checksum(&mut blob[meta_start..meta_start + meta_size]);
    fix_checksum(&mut blob[npds_start..npds_start + npds_size]);
    blob
}

/// Builds a minimal valid TableRom (Ada/Ampere/Turing) with optional memory tables,
/// 2-bank NVGI, or Turing trailing type-0x70 image.
fn build_synthetic_table_rom(
    device: u16,
    version: &[u8; 14],
    banks: usize,
    with_memory: bool,
    with_type70: bool,
) -> Vec<u8> {
    let legacy_size = 0x1000usize;
    let efi_size = 0x0400usize;
    let e0_size = 0x1000usize;
    let type70_size = if with_type70 { 0x0400usize } else { 0usize };
    let bank_size = legacy_size + efi_size + e0_size + type70_size;

    let mut bank = vec![0u8; bank_size];

    // Legacy image
    bank[0] = 0x55;
    bank[1] = 0xAA;
    put_u16(&mut bank, 0x18, 0x40);
    bank[0x40..0x44].copy_from_slice(b"PCIR");
    put_u16(&mut bank, 0x44, 0x10DE);
    put_u16(&mut bank, 0x46, device);
    put_u16(&mut bank, 0x4A, 0x18);
    put_u16(&mut bank, 0x50, (legacy_size / 512) as u16);
    bank[0x54] = 0x00;
    bank[0x55] = 0x00;
    bank[0x80..0x8E].copy_from_slice(version);

    // BIT header with P and M tokens
    let bit_at = 0x0100usize;
    let bit_p = 0x0200usize;
    let bit_m = 0x0320usize;
    bank[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
    bank[bit_at + 6] = 0x00;
    bank[bit_at + 7] = 0x01;
    bank[bit_at + 8] = 12;
    bank[bit_at + 9] = 6;
    bank[bit_at + 10] = 2;
    let bsum = bank[bit_at..bit_at + 11]
        .iter()
        .fold(0u8, |acc, &x| acc.wrapping_add(x));
    bank[bit_at + 11] = 0u8.wrapping_sub(bsum);
    bank[bit_at + 12] = b'P';
    bank[bit_at + 13] = 2;
    put_u16(&mut bank, bit_at + 14, 0x0100);
    put_u16(&mut bank, bit_at + 16, bit_p as u16);
    bank[bit_at + 18] = b'M';
    bank[bit_at + 19] = 2;
    put_u16(&mut bank, bit_at + 20, 0x0020);
    put_u16(&mut bank, bit_at + 22, bit_m as u16);

    if with_memory {
        // Memory config table at legacy + 0x0500 (version 0x10)
        let cfg = 0x0500usize;
        bank[bit_m] = 4;
        put_u16(&mut bank, bit_m + 3, cfg as u16);
        bank[cfg..cfg + 7].copy_from_slice(&[0x10, 0x07, 0x06, 0x10, 0x00, 0x00, 0x00]);
        for i in 0..16 {
            bank[cfg + 7 + 6 * i] = 0x0F;
        }
        // Strap 0: Samsung (1) GDDR6 (9); Strap 1: SK hynix (6) GDDR6X (0xA)
        bank[cfg + 7] = 0x09;
        bank[cfg + 8] = 0x10;
        bank[cfg + 13] = 0x1A;
        bank[cfg + 14] = 0x61;

        // Memory clock table at legacy + 0x0600 (version 0x11)
        let clk = 0x0600usize;
        put_u32(&mut bank, bit_p + 0x04, clk as u32);
        bank[clk..clk + 6].copy_from_slice(&[0x11, 0x06, 0x08, 0x02, 0x04, 0x01]);
        put_u16(&mut bank, clk + 6, 405);
        put_u16(&mut bank, clk + 8, 7000);
        bank[clk + 14] = 1;
        bank[clk + 16] = 1;
        bank[clk + 18] = 0xFF;
        bank[clk + 20] = 0xFF;

        // Timing table at legacy + 0x0700 (version 0x20, entry_size=16, count=2)
        let tim = 0x0700usize;
        put_u32(&mut bank, bit_p + 0x08, tim as u32);
        bank[tim..tim + 6].copy_from_slice(&[0x20, 0x06, 0x10, 0x0C, 0x00, 0x02]);
        // Entry 1: tRC = 79 in bits 0..8 of word 0
        let e1 = tim + 6 + 16;
        put_u32(&mut bank, e1, 79);
    }

    // EFI image (type 3: mark last on Ada/Turing, non-last on Ampere so host chain walks into E0)
    let efi_start = legacy_size;
    bank[efi_start] = 0x55;
    bank[efi_start + 1] = 0xAA;
    put_u16(&mut bank, efi_start + 0x18, 0x40);
    let efi_pcir = efi_start + 0x40;
    bank[efi_pcir..efi_pcir + 4].copy_from_slice(b"PCIR");
    put_u16(&mut bank, efi_pcir + 4, 0x10DE);
    put_u16(&mut bank, efi_pcir + 6, device);
    put_u16(&mut bank, efi_pcir + 10, 0x18);
    put_u16(&mut bank, efi_pcir + 0x10, (efi_size / 512) as u16);
    bank[efi_pcir + 0x14] = 0x03;
    bank[efi_pcir + 0x15] = if version.starts_with(b"94.") { 0x00 } else { 0x80 };

    // E0 NPDS image
    let e0_start = efi_start + efi_size;
    bank[e0_start] = b'V';
    bank[e0_start + 1] = b'N';
    put_u16(&mut bank, e0_start + 0x18, 0x40);
    let e0_npds = e0_start + 0x40;
    bank[e0_npds..e0_npds + 4].copy_from_slice(b"NPDS");
    put_u16(&mut bank, e0_npds + 4, 0x10DE);
    put_u16(&mut bank, e0_npds + 6, device);
    put_u16(&mut bank, e0_npds + 10, 0x18);
    put_u16(&mut bank, e0_npds + 0x10, (e0_size / 512) as u16);
    bank[e0_npds + 0x14] = 0xE0;
    bank[e0_npds + 0x15] = if with_type70 { 0x00 } else { 0x80 };

    if with_type70 {
        // NPDE header right after NPDS (aligned to 0x10 at +0x60)
        let e0_npde = e0_start + 0x60;
        bank[e0_npde..e0_npde + 4].copy_from_slice(b"NPDE");
        put_u16(&mut bank, e0_npde + 4, 0x0100);
        put_u16(&mut bank, e0_npde + 6, 0x0010);
        put_u16(&mut bank, e0_npde + 8, (e0_size / 512) as u16);
        bank[e0_npde + 10] = 0x00;
        // Reviewed 0xFF checksum padding at end of E0 image
        for b in &mut bank[e0_start + e0_size - 16..e0_start + e0_size - 1] {
            *b = 0xFF;
        }

        // Trailing type-0x70 NPDS image (last)
        let t70_start = e0_start + e0_size;
        bank[t70_start] = b'V';
        bank[t70_start + 1] = b'N';
        put_u16(&mut bank, t70_start + 0x18, 0x40);
        let t70_npds = t70_start + 0x40;
        bank[t70_npds..t70_npds + 4].copy_from_slice(b"NPDS");
        put_u16(&mut bank, t70_npds + 4, 0x10DE);
        put_u16(&mut bank, t70_npds + 6, device);
        put_u16(&mut bank, t70_npds + 10, 0x18);
        put_u16(&mut bank, t70_npds + 0x10, (type70_size / 512) as u16);
        bank[t70_npds + 0x14] = 0x70;
        bank[t70_npds + 0x15] = 0x80;
        fix_checksum(&mut bank[t70_start..t70_start + type70_size]);
    }

    fix_checksum(&mut bank[..legacy_size]);
    fix_checksum(&mut bank[efi_start..efi_start + efi_size]);
    fix_checksum(&mut bank[e0_start..e0_start + e0_size]);

    let mut out = Vec::with_capacity(bank_size * banks);
    for _ in 0..banks {
        out.extend_from_slice(&bank);
    }
    out
}

#[test]
fn version_help_and_rejected_commands() {
    let ver = run_cli(&["--version"]);
    assert_eq!(ver.code, 0);
    assert!(ver.stderr.is_empty());
    let lines: Vec<String> = ver.stdout_str().lines().map(ToString::to_string).collect();
    assert_eq!(lines[0], format!("nvbios {}", env!("CARGO_PKG_VERSION")));
    assert_eq!(lines[1], "Copyright (C) 2026-2027 panchovix");
    assert_eq!(
        lines[2],
        "License GPL-3.0-or-later <https://www.gnu.org/licenses/gpl-3.0.html>"
    );
    assert_eq!(
        lines[lines.len() - 1],
        "There is NO WARRANTY, to the extent permitted by law."
    );

    // Leading --json --version also succeeds
    let ver2 = run_cli(&["--json", "--version"]);
    assert_eq!(ver2.code, 0);
    assert_eq!(ver2.stdout, ver.stdout);

    // Root and subcommand --help / -h exit 0 without mentioning removed commands
    for args in [
        &["--help"][..],
        &["-h"][..],
        &["--json", "--help"][..],
        &["inspect", "--help"][..],
        &["fields", "-h"][..],
        &["verify", "--help"][..],
        &["memory", "--help"][..],
        &["edit", "--help"][..],
        &["import", "--help"][..],
        &["vfe-layout", "--help"][..],
        &["normalize", "--help"][..],
    ] {
        let out = run_cli(args);
        assert_eq!(out.code, 0, "help failed for {args:?}");
        assert!(out.stderr.is_empty());
        let text = out.stdout_str();
        assert!(text.contains("usage: nvbios"));
        assert!(!text.contains("system"), "help must not mention removed commands");
    }

    // Removed commands (`driver`, `system`) and parse errors emit operation=null & INVALID_ARGUMENT
    for argv in [
        &[][..],
        &["--json"][..],
        &["driver", "inspect", "tree"][..],
        &["system", "status"][..],
        &["unknown-command"][..],
        &["inspect"][..],
        &["inspect", "--version"][..],
        &["fields", "a.rom", "extra.rom"][..],
        &["edit"][..],
        &["edit", "a.rom", "--set"][..],
        &["edit", "a.rom", "--dry-run=1"][..],
        &["import", "a.rom", "b.rom", "--dry-run"][..],
        &["normalize", "a.rom", "b.rom", "--representation", "bogus-v9"][..],
        &["vfe-layout"][..],
        &["memory", "a.rom", "--compare", "--raw"][..],
    ] {
        let out = run_cli(argv);
        assert_eq!(out.code, 2, "expected exit 2 for {argv:?}");
        assert!(out.stderr.is_empty(), "stderr must be empty for {argv:?}");
        let doc = out.json();
        assert_eq!(doc["schema_version"], 1);
        assert_eq!(doc["ok"], false);
        assert_eq!(
            doc["operation"],
            Value::Null,
            "parse error operation must be null for {argv:?}"
        );
        assert_eq!(doc["error"]["code"], "INVALID_ARGUMENT");
        // Verify sorted top-level keys matching Python sort_keys=True
        let text = out.stdout_str();
        assert!(text.ends_with('\n'));
        assert!(text.starts_with("{\n  \"error\": {"));
    }
}

#[test]
fn inspect_fields_and_verify_commands() {
    let tmp = TempDir::new("inspect");
    let gb_path = tmp.path().join("gb20x.rom");
    let dummy_path = tmp.path().join("dummy.rom");
    let missing_path = tmp.path().join("missing.rom");
    fs::write(&gb_path, build_synthetic_gb20x(false)).unwrap();
    fs::write(&dummy_path, b"NOT_A_VBIOS_IMAGE".repeat(32)).unwrap();

    // inspect with repeated leading --json and trailing --json
    let out = run_cli(&["--json", "--json", "inspect", gb_path.to_str().unwrap(), "--json"]);
    assert_eq!(out.code, 0);
    assert!(out.stderr.is_empty());
    let doc = out.json();
    assert_eq!(doc["schema_version"], 1);
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["operation"], "inspect");
    assert_eq!(doc["result"]["format"], "gb20x-object-directory-v3");
    assert_eq!(doc["result"]["integrity"]["valid"], true);

    // fields returns exact 7 keys
    let f_out = run_cli(&["fields", gb_path.to_str().unwrap()]);
    assert_eq!(f_out.code, 0);
    let f_doc = f_out.json();
    assert_eq!(f_doc["operation"], "fields");
    let keys: Vec<&str> = f_doc["result"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        vec![
            "architecture",
            "capabilities",
            "diagnostics",
            "fields",
            "format",
            "schema_version",
            "sha256"
        ]
    );

    // verify succeeds on valid ROM
    let v_ok = run_cli(&["verify", gb_path.to_str().unwrap()]);
    assert_eq!(v_ok.code, 0);
    assert_eq!(v_ok.json()["result"]["integrity"]["valid"], true);

    // verify fails on unrecognized bytes with INTEGRITY_NOT_VERIFIED and details=report
    let v_bad = run_cli(&["verify", dummy_path.to_str().unwrap()]);
    assert_eq!(v_bad.code, 2);
    let v_doc = v_bad.json();
    assert_eq!(v_doc["ok"], false);
    assert_eq!(v_doc["operation"], "verify");
    assert_eq!(v_doc["error"]["code"], "INTEGRITY_NOT_VERIFIED");
    assert_eq!(
        v_doc["error"]["message"],
        "full known-format integrity could not be verified"
    );
    assert_eq!(v_doc["error"]["details"]["integrity"]["valid"], Value::Null);
    assert_eq!(v_doc["error"]["details"]["file"], dummy_path.to_str().unwrap());

    // Missing file returns IO_ERROR with operation set
    for cmd in ["inspect", "fields", "verify"] {
        let m = run_cli(&[cmd, missing_path.to_str().unwrap()]);
        assert_eq!(m.code, 2);
        let m_doc = m.json();
        assert_eq!(m_doc["operation"], cmd);
        assert_eq!(m_doc["error"]["code"], "IO_ERROR");
    }
}

#[test]
fn memory_default_raw_and_compare() {
    let tmp = TempDir::new("memory");
    let mem_rom = tmp.path().join("mem.rom");
    let plain_rom = tmp.path().join("plain.rom");
    let missing_rom = tmp.path().join("missing.rom");
    fs::write(
        &mem_rom,
        build_synthetic_table_rom(0x2684, b"95.02.3C.00.01", 1, true, false),
    )
    .unwrap();
    fs::write(
        &plain_rom,
        build_synthetic_table_rom(0x2684, b"95.02.3C.00.01", 1, false, false),
    )
    .unwrap();

    let def = run_cli(&["memory", mem_rom.to_str().unwrap()]);
    assert_eq!(def.code, 0);
    let def_doc = def.json();
    assert_eq!(def_doc["operation"], "memory");
    assert_eq!(def_doc["result"]["board_profile"]["status"], "not-applicable");
    assert_eq!(def_doc["result"]["timings"]["items"][0]["index"], 1);
    assert_eq!(def_doc["result"]["timings"]["items"][0]["decoded"]["tRC"], 79);

    let cmp_self = run_cli(&[
        "memory",
        mem_rom.to_str().unwrap(),
        "--compare",
        mem_rom.to_str().unwrap(),
    ]);
    assert_eq!(cmp_self.code, 0);
    let cmp_doc = cmp_self.json();
    assert!(cmp_doc["result"].get("reports").is_none());
    assert_eq!(cmp_doc["result"]["sections"]["timings"]["status"], "identical");

    let cmp_raw = run_cli(&[
        "memory",
        mem_rom.to_str().unwrap(),
        "--compare",
        plain_rom.to_str().unwrap(),
        "--raw",
    ]);
    assert_eq!(cmp_raw.code, 0);
    let raw_doc = cmp_raw.json();
    assert_eq!(raw_doc["result"]["sections"]["timings"]["status"], "unavailable");
    assert_eq!(raw_doc["result"]["reports"].as_array().unwrap().len(), 2);

    let cmp_missing = run_cli(&[
        "memory",
        mem_rom.to_str().unwrap(),
        "--compare",
        missing_rom.to_str().unwrap(),
    ]);
    assert_eq!(cmp_missing.code, 2);
    assert_eq!(cmp_missing.json()["error"]["code"], "IO_ERROR");
}

#[test]
fn vfe_layout_raw_stdout_atomic_output_mode_and_refusals() {
    let tmp = TempDir::new("vfe");
    let hooked_path = tmp.path().join("hooked.rom");
    let stock_path = tmp.path().join("stock.rom");
    let ada_path = tmp.path().join("ada.rom");
    let hooked_bytes = build_synthetic_gb20x(true);
    fs::write(&hooked_path, &hooked_bytes).unwrap();
    fs::write(&stock_path, build_synthetic_gb20x(false)).unwrap();
    fs::write(
        &ada_path,
        build_synthetic_table_rom(0x2684, b"95.02.3C.00.01", 1, false, false),
    )
    .unwrap();

    // Without --output: exact raw ASCII LF document, NO envelope, even with leading/trailing --json
    let expected = run_cli(&["vfe-layout", hooked_path.to_str().unwrap()]);
    assert_eq!(expected.code, 0);
    assert!(expected.stderr.is_empty());
    assert!(expected.stdout.ends_with(b"\n"));
    assert!(!expected.stdout.windows(2).any(|w| w == b"\r\n"));
    let doc: Value = serde_json::from_slice(&expected.stdout).unwrap();
    assert_eq!(doc["schema_version"], "nvidia-runtime-vfe-layout/v1");
    assert_eq!(doc["image_sha256"], sha256_hex(&hooked_bytes));
    assert_eq!(doc["slots"].as_array().unwrap().len(), 4);
    assert!(doc.get("ok").is_none());

    for argv in [
        &["--json", "vfe-layout", hooked_path.to_str().unwrap()][..],
        &["vfe-layout", hooked_path.to_str().unwrap(), "--json"][..],
    ] {
        let out = run_cli(argv);
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, expected.stdout);
    }

    // With --output: atomically overwrites stale file with mode 0644 and emits JSON envelope
    let out_file = tmp.path().join("layout.json");
    fs::write(&out_file, b"stale").unwrap();
    let written = run_cli(&[
        "vfe-layout",
        hooked_path.to_str().unwrap(),
        "--output",
        out_file.to_str().unwrap(),
    ]);
    assert_eq!(written.code, 0);
    let w_doc = written.json();
    assert_eq!(w_doc["ok"], true);
    assert_eq!(w_doc["operation"], "vfe-layout");
    assert_eq!(
        w_doc["result"],
        json!({
            "output": out_file.to_str().unwrap(),
            "image_sha256": sha256_hex(&hooked_bytes),
            "slots": 4,
        })
    );
    assert_eq!(fs::read(&out_file).unwrap(), expected.stdout);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&out_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
    }

    // Samefile refusal leaves payload bytes intact
    let same = run_cli(&[
        "vfe-layout",
        hooked_path.to_str().unwrap(),
        "--output",
        hooked_path.to_str().unwrap(),
    ]);
    assert_eq!(same.code, 2);
    let same_doc = same.json();
    assert_eq!(same_doc["operation"], "vfe-layout");
    assert_eq!(same_doc["error"]["code"], "INVALID_ARGUMENT");
    assert_eq!(fs::read(&hooked_path).unwrap(), hooked_bytes);

    // Stock GB20x without hooks refuses with NO_RUNTIME_HOOKS and creates no file
    let no_hooks_out = tmp.path().join("should_not_exist.json");
    let no_hooks = run_cli(&[
        "vfe-layout",
        stock_path.to_str().unwrap(),
        "--output",
        no_hooks_out.to_str().unwrap(),
    ]);
    assert_eq!(no_hooks.code, 2);
    assert_eq!(no_hooks.json()["error"]["code"], "NO_RUNTIME_HOOKS");
    assert!(!no_hooks_out.exists());

    // Non-GB20x refuses with UNSUPPORTED_ARCHITECTURE
    let non_bw = run_cli(&["vfe-layout", ada_path.to_str().unwrap()]);
    assert_eq!(non_bw.code, 2);
    assert_eq!(non_bw.json()["error"]["code"], "UNSUPPORTED_ARCHITECTURE");
}

#[test]
fn normalize_representations_manifests_and_loader_sidecars() {
    let tmp = TempDir::new("normalize");

    // 1. Dual-bank Ada -> single-bank default normalize + OUTPUT_EXISTS + v1 pin refusal
    let ada_dual = tmp.path().join("ada_dual.rom");
    let ada_bytes = build_synthetic_table_rom(0x2684, b"95.02.3C.00.01", 2, false, false);
    fs::write(&ada_dual, &ada_bytes).unwrap();
    let ada_out = tmp.path().join("ada_single.bin");
    let res = run_cli(&["normalize", ada_dual.to_str().unwrap(), ada_out.to_str().unwrap()]);
    assert_eq!(res.code, 0);
    let res_doc = res.json();
    assert_eq!(res_doc["operation"], "normalize");
    assert_eq!(fs::read(&ada_out).unwrap().len(), ada_bytes.len() / 2);
    let manifest_text = fs::read_to_string(tmp.path().join("ada_single.bin.json")).unwrap();
    let manifest: Value = serde_json::from_str(&manifest_text).unwrap();
    assert_eq!(manifest["operation"], "normalize");
    assert_eq!(manifest["representation"], Value::Null);
    assert_eq!(manifest["output"], ada_out.to_str().unwrap());

    // Second run refuses OUTPUT_EXISTS
    let exists = run_cli(&["normalize", ada_dual.to_str().unwrap(), ada_out.to_str().unwrap()]);
    assert_eq!(exists.code, 2);
    assert_eq!(exists.json()["error"]["code"], "OUTPUT_EXISTS");

    // Unreviewed ada-relocated-v1 refused
    let v1_refuse = run_cli(&[
        "normalize",
        ada_dual.to_str().unwrap(),
        tmp.path().join("v1.bin").to_str().unwrap(),
        "--representation",
        "ada-relocated-v1",
    ]);
    assert_eq!(v1_refuse.code, 2);
    assert_eq!(v1_refuse.json()["error"]["code"], "UNREVIEWED_RELOCATION_SOURCE");

    // 2. Turing type-0x70 -> turing-e0-end-v1 succeeds + save_with_loaders writes both sidecars
    let turing_rom = tmp.path().join("turing.rom");
    let turing_bytes = build_synthetic_table_rom(0x1E04, b"90.02.30.00.01", 1, false, true);
    fs::write(&turing_rom, &turing_bytes).unwrap();
    let turing_e0 = tmp.path().join("turing_e0.bin");
    let t_res = run_cli(&[
        "normalize",
        turing_rom.to_str().unwrap(),
        turing_e0.to_str().unwrap(),
        "--representation",
        "turing-e0-end-v1",
    ]);
    assert_eq!(t_res.code, 0, "turing-e0-end-v1 failed: {}", t_res.stdout_str());
    assert_eq!(fs::read(&turing_e0).unwrap().len(), turing_bytes.len() - 0x0400);
    let t_manifest: Value =
        serde_json::from_str(&fs::read_to_string(tmp.path().join("turing_e0.bin.json")).unwrap()).unwrap();
    assert_eq!(t_manifest["representation"], "turing-e0-end-v1");
    assert!(t_manifest["note"].as_str().unwrap().contains("type-0x70 image"));

    // Verify save_with_loaders creates both -loader.bin and -loader-e0end.bin for Turing
    let t_img = from_bytes(&turing_bytes, "turing.rom");
    let t_report = inspect_image(&t_img);
    assert_eq!(loader_outputs(&t_report).len(), 2);
    let t_edit = EditResult {
        image: t_img,
        manifest: json!({"schema_version": 1, "operation": "edit"}),
    };
    let t_saved = tmp.path().join("turing_saved.rom");
    let t_pub = save_with_loaders(&t_edit, &t_report, &t_saved).unwrap();
    assert_eq!(t_pub.loaders.len(), 2);
    assert!(tmp.path().join("turing_saved-loader.bin").is_file());
    assert!(tmp.path().join("turing_saved-loader.bin.json").is_file());
    assert!(tmp.path().join("turing_saved-loader-e0end.bin").is_file());
    assert!(tmp.path().join("turing_saved-loader-e0end.bin.json").is_file());

    // 3. Ampere -> ampere-relocated-v1 succeeds (drops EFI) + save_with_loaders creates -loader.bin
    let amp_rom = tmp.path().join("ampere.rom");
    let amp_bytes = build_synthetic_table_rom(0x2204, b"94.02.42.00.01", 1, false, false);
    fs::write(&amp_rom, &amp_bytes).unwrap();
    let amp_rel = tmp.path().join("ampere_rel.bin");
    let a_res = run_cli(&[
        "normalize",
        amp_rom.to_str().unwrap(),
        amp_rel.to_str().unwrap(),
        "--representation",
        "ampere-relocated-v1",
    ]);
    assert_eq!(a_res.code, 0, "ampere-relocated-v1 failed: {}", a_res.stdout_str());
    assert_eq!(fs::read(&amp_rel).unwrap().len(), amp_bytes.len() - 0x0400);

    let a_img = from_bytes(&amp_bytes, "ampere.rom");
    let a_report = inspect_image(&a_img);
    let a_edit = EditResult {
        image: a_img,
        manifest: json!({"schema_version": 1, "operation": "edit"}),
    };
    let a_saved = tmp.path().join("ampere_saved.rom");
    let a_pub = save_with_loaders(&a_edit, &a_report, &a_saved).unwrap();
    assert_eq!(a_pub.loaders.len(), 1);
    assert!(tmp.path().join("ampere_saved-loader.bin").is_file());
    assert!(tmp.path().join("ampere_saved-loader.bin.json").is_file());
}

#[test]
fn edit_and_import_cli_argument_and_validation_edges() {
    let tmp = TempDir::new("edit_import");
    let gb_path = tmp.path().join("gb20x.rom");
    let ada_path = tmp.path().join("ada.rom");
    let dash_path = tmp.path().join("-dash.rom");
    let gb_bytes = build_synthetic_gb20x(false);
    fs::write(&gb_path, &gb_bytes).unwrap();
    fs::write(&dash_path, &gb_bytes).unwrap();
    fs::write(
        &ada_path,
        build_synthetic_table_rom(0x2684, b"95.02.3C.00.01", 1, false, false),
    )
    .unwrap();

    // edit usage checks (operation = "edit")
    let no_changes = run_cli(&["edit", gb_path.to_str().unwrap(), "--dry-run"]);
    assert_eq!(no_changes.code, 2);
    assert_eq!(no_changes.json()["operation"], "edit");
    assert_eq!(no_changes.json()["error"]["code"], "INVALID_ARGUMENT");

    let no_out = run_cli(&["edit", gb_path.to_str().unwrap(), "--set", "power_max_w=500"]);
    assert_eq!(no_out.code, 2);
    assert_eq!(no_out.json()["operation"], "edit");
    assert_eq!(no_out.json()["error"]["code"], "INVALID_ARGUMENT");

    let bad_set = run_cli(&["edit", gb_path.to_str().unwrap(), "--set", "power_max_w", "--dry-run"]);
    assert_eq!(bad_set.code, 2);
    assert_eq!(bad_set.json()["operation"], "edit");
    assert_eq!(bad_set.json()["error"]["code"], "INVALID_ARGUMENT");

    let changes_file = tmp.path().join("changes.json");
    fs::write(&changes_file, r#"{"power_max_w": 500}"#).unwrap();
    let dup = run_cli(&[
        "edit",
        gb_path.to_str().unwrap(),
        "--changes",
        changes_file.to_str().unwrap(),
        "--set",
        "power_max_w=600",
        "--dry-run",
    ]);
    assert_eq!(dup.code, 2);
    assert_eq!(dup.json()["operation"], "edit");
    assert_eq!(dup.json()["error"]["code"], "INVALID_ARGUMENT");

    let bad_json = tmp.path().join("list.json");
    fs::write(&bad_json, "[1, 2, 3]").unwrap();
    let non_obj = run_cli(&[
        "edit",
        gb_path.to_str().unwrap(),
        "--changes",
        bad_json.to_str().unwrap(),
        "--dry-run",
    ]);
    assert_eq!(non_obj.code, 2);
    assert_eq!(non_obj.json()["error"]["code"], "INVALID_ARGUMENT");

    // --expect-sha256 mismatch checked before edit
    let bad_sha = run_cli(&[
        "edit",
        gb_path.to_str().unwrap(),
        "--set",
        "power_max_w=500",
        "--expect-sha256",
        &"0".repeat(64),
        "--dry-run",
    ]);
    assert_eq!(bad_sha.code, 2);
    assert_eq!(bad_sha.json()["operation"], "edit");
    assert_eq!(bad_sha.json()["error"]["code"], "SOURCE_HASH_MISMATCH");

    // Matching uppercase --expect-sha256 + intermixed output + '--' dash filenames reach edit()
    let upper_sha = sha256_hex(&gb_bytes).to_ascii_uppercase();
    let intermixed = run_cli(&[
        "--json",
        "edit",
        gb_path.to_str().unwrap(),
        "--expect-sha256",
        &upper_sha,
        "--set",
        "no_such_field=123",
        tmp.path().join("out.rom").to_str().unwrap(),
    ]);
    assert_eq!(intermixed.code, 2);
    assert_eq!(intermixed.json()["operation"], "edit");
    assert_eq!(intermixed.json()["error"]["code"], "UNKNOWN_FIELD");

    let dash = run_cli_cwd(
        &["edit", "--set", "no_such_field=123", "--", "-dash.rom", "-out.rom"],
        tmp.path(),
    );
    assert_eq!(dash.code, 2);
    assert_eq!(dash.json()["operation"], "edit");
    assert_eq!(dash.json()["error"]["code"], "UNKNOWN_FIELD");

    // import edges: invalid sections, family mismatch, missing output, self dry-run, NOTHING_TO_IMPORT
    let bad_sec = run_cli(&[
        "import",
        gb_path.to_str().unwrap(),
        gb_path.to_str().unwrap(),
        "--sections",
        "advanced",
        "--dry-run",
    ]);
    assert_eq!(bad_sec.code, 2);
    assert_eq!(bad_sec.json()["operation"], "import");
    assert_eq!(bad_sec.json()["error"]["code"], "INVALID_SECTIONS");

    let fam = run_cli(&[
        "import",
        gb_path.to_str().unwrap(),
        ada_path.to_str().unwrap(),
        "--sections",
        "power",
        "--dry-run",
    ]);
    assert_eq!(fam.code, 2);
    assert_eq!(fam.json()["operation"], "import");
    assert_eq!(fam.json()["error"]["code"], "FAMILY_MISMATCH");

    let imp_no_out = run_cli(&[
        "import",
        gb_path.to_str().unwrap(),
        gb_path.to_str().unwrap(),
        "--sections",
        "power",
    ]);
    assert_eq!(imp_no_out.code, 2);
    assert_eq!(imp_no_out.json()["operation"], "import");
    assert_eq!(imp_no_out.json()["error"]["code"], "INVALID_ARGUMENT");

    let self_dry = run_cli(&[
        "import",
        gb_path.to_str().unwrap(),
        gb_path.to_str().unwrap(),
        "--sections",
        "power, fans",
        "--dry-run",
    ]);
    assert_eq!(self_dry.code, 0);
    let sd_doc = self_dry.json();
    assert_eq!(sd_doc["operation"], "import");
    assert_eq!(sd_doc["result"]["manifest"], Value::Null);
    assert_eq!(sd_doc["result"]["sections"], json!(["power", "fans"]));

    let self_write = run_cli(&[
        "--json",
        "import",
        gb_path.to_str().unwrap(),
        gb_path.to_str().unwrap(),
        "--sections",
        "power",
        tmp.path().join("same.rom").to_str().unwrap(),
    ]);
    assert_eq!(self_write.code, 2);
    let sw_doc = self_write.json();
    assert_eq!(sw_doc["operation"], "import");
    assert_eq!(sw_doc["error"]["code"], "NOTHING_TO_IMPORT");
    assert_eq!(sw_doc["error"]["details"]["manifest"], Value::Null);
}

#[cfg(unix)]
#[test]
fn gui_spawns_sibling_binary_forwarding_args_and_exit_code() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let write_exec = |path: &Path, bytes: &[u8]| {
        {
            let mut file = fs::File::create(path).unwrap();
            file.write_all(bytes).unwrap();
            file.sync_all().unwrap();
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };

    let tmp = TempDir::new("gui");
    let cli_copy = tmp.path().join("nvbios");
    let gui_stub = tmp.path().join("nvbios-editor");
    write_exec(&cli_copy, &fs::read(BIN).unwrap());

    // Missing sibling reports IO_ERROR with operation="gui" and exits 2
    let missing = run_cli_in(&cli_copy, &["gui"], None);
    assert_eq!(missing.code, 2);
    let m_doc = missing.json();
    assert_eq!(m_doc["ok"], false);
    assert_eq!(m_doc["operation"], "gui");
    assert_eq!(m_doc["error"]["code"], "IO_ERROR");

    // Present sibling receives every argument verbatim (including --help, --lang, spaces) and forwards exit code
    let script = "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]\\n' \"$a\"; done\nexit ${MOCK_GUI_EXIT:-0}\n";
    write_exec(&gui_stub, script.as_bytes());

    let run_gui_cmd = |extra_env: Option<(&str, &str)>, args: &[&str]| -> std::process::Output {
        for attempt in 0..25u64 {
            let mut cmd = Command::new(&cli_copy);
            if let Some((key, val)) = extra_env {
                cmd.env(key, val);
            }
            cmd.args(args);
            let out = spawn_output_retry_etxtbsy(&mut cmd);
            if out.status.code() == Some(2) && String::from_utf8_lossy(&out.stdout).contains("Text file busy") {
                std::thread::sleep(std::time::Duration::from_millis(5 * (attempt + 1).min(10)));
                continue;
            }
            return out;
        }
        panic!("cli_copy failed to launch gui_stub after ETXTBSY retries");
    };

    let out = run_gui_cmd(None, &["gui", "--help", "--lang", "es", "source with spaces.rom"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "[--help]\n[--lang]\n[es]\n[source with spaces.rom]\n"
    );

    let out_rc = run_gui_cmd(Some(("MOCK_GUI_EXIT", "42")), &["gui", "--lang", "en"]);
    assert_eq!(out_rc.status.code(), Some(42));
    assert_eq!(String::from_utf8(out_rc.stdout).unwrap(), "[--lang]\n[en]\n");
}
