//! Comprehensive integration tests for the 9 power & current field resolvers in
//! `vbios_core::editor::registry::power_current` and their `editor::api::edit()` round-trips,
//! using self-contained synthetic Blackwell, Ada, Ampere, and Turing ROM fixtures.

use serde_json::{json, Value};
use vbios_core::editor::api::edit;
use vbios_core::editor::registry::power_current::{
    checksum_layout, connector_power, connector_sum_power, input_current, output_ocp, power, power_thresholds,
    slot_power, turing_battery_limits,
};
use vbios_core::editor::types::{Encoding, FieldBinding, FieldChanges, FieldRegistry};
use vbios_core::rom::blackwell::{
    BlackwellRom, CONNECTOR_INPUT_CHANNEL, MSVDD_CHANNEL, MSVDD_POWER_DEVICE, NOTEBOOK_BASE_TGP_OFFSET,
    NOTEBOOK_TGP_ROW_PREFIX, NVVDD_CHANNEL, NVVDD_POWER_DEVICE,
};
use vbios_core::rom::image::{backend, from_bytes, sha384_bytes, BiosImage};
use vbios_core::rom::tables::{
    ADA_SELECTION_HEADERS, CHANNEL_12V, CONNECTOR_16PIN_PARAMETERS, INPUT_12V_CHANNEL, NVVDD_CURRENT_CHANNEL,
    NVVDD_POWER_CHANNEL, PROFILE_HEADER, SELECTION_UNUSED, SLOT_CHANNEL, TOP_SENSE_CODE, UNIT_WEIGHT,
};

fn put_u16(buf: &mut [u8], at: usize, val: u16) {
    buf[at..at + 2].copy_from_slice(&val.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, val: u32) {
    buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
}

fn get_u32(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

fn fix_checksum(slice: &mut [u8]) {
    let last = slice.len() - 1;
    let sum = slice[..last].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    slice[last] = 0u8.wrapping_sub(sum);
}

fn changes(v: Value) -> FieldChanges {
    v.as_object().expect("JSON object for changes").clone()
}

fn power_registry() -> FieldRegistry {
    let mut reg = FieldRegistry::new();
    reg.register("checksum_layout", checksum_layout);
    reg.register("power", power);
    reg.register("turing_battery_limits", turing_battery_limits);
    reg.register("output_ocp", output_ocp);
    reg.register("slot_power", slot_power);
    reg.register("connector_power", connector_power);
    reg.register("connector_sum_power", connector_sum_power);
    reg.register("input_current", input_current);
    reg.register("power_thresholds", power_thresholds);
    reg
}

fn resolve_power(img: &BiosImage) -> (Vec<FieldBinding>, Vec<Value>) {
    let parser = backend(img, true).expect("parse synthetic image");
    power_registry().bindings(img, &parser).expect("resolve power registry")
}

fn find_binding<'a>(bindings: &'a [FieldBinding], key: &str) -> &'a FieldBinding {
    bindings
        .iter()
        .find(|b| b.descriptor.key == key)
        .unwrap_or_else(|| panic!("expected binding {key}"))
}

// ---------------------------------------------------------------------------
// Synthetic Blackwell GB20x ROM builder (power, profiles, channels, devices, rails)
// ---------------------------------------------------------------------------

struct BwFixture {
    blob: Vec<u8>,
    legacy_size: usize,
    efi_size: usize,
    meta_start: usize,
    meta_size: usize,
    npds_start: usize,
    npds_size: usize,
    power_offset: usize,
    profiles_offset: usize,
}

impl BwFixture {
    fn new(device: u16, rail_rows: u8, power_header_size: u8) -> Self {
        let legacy_size = 0x2000usize;
        let efi_size = 0x0400usize;
        let meta_start = legacy_size + efi_size;
        let meta_size = 0x1000usize;
        let npds_start = meta_start + meta_size;
        let npds_size = 0x6000usize;
        let mut blob = vec![0u8; npds_start + npds_size];

        // Legacy PCIR image (type 0)
        let legacy_pcir = 0x0600usize;
        blob[0] = 0x55;
        blob[1] = 0xAA;
        put_u16(&mut blob, 0x18, legacy_pcir as u16);
        blob[legacy_pcir..legacy_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, legacy_pcir + 4, 0x10DE);
        put_u16(&mut blob, legacy_pcir + 6, device);
        put_u16(&mut blob, legacy_pcir + 10, 0x18);
        put_u16(&mut blob, legacy_pcir + 0x10, (legacy_size / 512) as u16);
        blob[legacy_pcir + 0x14] = 0x00;
        blob[legacy_pcir + 0x15] = 0x00;

        // BIOS version string matching GB20x family prefix ("98.")
        blob[0x0640..0x064E].copy_from_slice(b"98.02.2E.00.01");

        // EFI PCIR image (type 3)
        let efi = legacy_size;
        blob[efi] = 0x55;
        blob[efi + 1] = 0xAA;
        put_u16(&mut blob, efi + 0x18, 0x40);
        blob[efi + 0x40..efi + 0x44].copy_from_slice(b"PCIR");
        put_u16(&mut blob, efi + 0x4A, 0x18);
        put_u16(&mut blob, efi + 0x50, (efi_size / 512) as u16);
        blob[efi + 0x54] = 0x03;
        blob[efi + 0x55] = 0x00;

        // Metadata PCIR image (type 0xE0)
        let meta = meta_start;
        let meta_pcir = meta + 0x0D00;
        blob[meta] = 0x55;
        blob[meta + 1] = 0xAA;
        put_u16(&mut blob, meta + 0x18, 0x0D00);
        blob[meta_pcir..meta_pcir + 4].copy_from_slice(b"PCIR");
        put_u16(&mut blob, meta_pcir + 4, 0x10DE);
        put_u16(&mut blob, meta_pcir + 6, device);
        put_u16(&mut blob, meta_pcir + 10, 0x18);
        put_u16(&mut blob, meta_pcir + 0x10, (meta_size / 512) as u16);
        blob[meta_pcir + 0x14] = 0xE0;
        blob[meta_pcir + 0x15] = 0x00;

        // NPDS image (type 0xE0, last)
        let npds = npds_start;
        blob[npds] = b'V';
        blob[npds + 1] = b'N';
        put_u16(&mut blob, npds + 0x18, 0x20);
        let npds_hdr = npds + 0x20;
        blob[npds_hdr..npds_hdr + 4].copy_from_slice(b"NPDS");
        put_u16(&mut blob, npds_hdr + 4, 0x10DE);
        put_u16(&mut blob, npds_hdr + 6, device);
        put_u16(&mut blob, npds_hdr + 10, 0x18);
        put_u16(&mut blob, npds_hdr + 0x10, (npds_size / 512) as u16);
        blob[npds_hdr + 0x14] = 0xE0;
        blob[npds_hdr + 0x15] = 0x80;

        // BIT header inside legacy image with token 'P' (size 0xFC)
        let bit_at = 0x0700usize;
        let p_token_data = 0x0800usize;
        blob[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
        blob[bit_at + 6] = 0;
        blob[bit_at + 7] = 1;
        blob[bit_at + 8] = 12;
        blob[bit_at + 9] = 6;
        blob[bit_at + 10] = 1;
        let bit_sum = blob[bit_at..bit_at + 11]
            .iter()
            .fold(0u8, |acc, &b| acc.wrapping_add(b));
        blob[bit_at + 11] = 0u8.wrapping_sub(bit_sum);
        blob[bit_at + 12] = b'P';
        blob[bit_at + 13] = 2;
        put_u16(&mut blob, bit_at + 14, 0xFC);
        put_u16(&mut blob, bit_at + 16, p_token_data as u16);

        // Rail table inside legacy image at 0x0B00 (header 30/05/41/<rail_rows>/00)
        let rails_offset = 0x0B00usize;
        blob[rails_offset..rails_offset + 5].copy_from_slice(&[0x30, 0x05, 0x41, rail_rows, 0x00]);

        // Layout NPDS tables
        let devices_offset = npds_start + 0x0100;
        let devices_size = 0x18 + 0x19 * 0x0B;
        let channels_offset = npds_start + 0x0300;
        let channels_size = 0x11 + 0x1A * 0x20;
        let power_offset = npds_start + 0x0800;
        let power_obj_size = usize::from(power_header_size) + 20 * 0x66 + 0x100;
        let profiles_offset = npds_start + 0x1400;
        let profiles_size = 0xFE + 16 * 0x49;

        // Wire BIT P pointers (virtual offset excludes EFI)
        let to_vptr = |phys: usize| -> u32 {
            if phys >= legacy_size + efi_size {
                (phys - efi_size) as u32
            } else {
                phys as u32
            }
        };
        put_u32(&mut blob, p_token_data + 0x28, to_vptr(devices_offset));
        put_u32(&mut blob, p_token_data + 0x2C, to_vptr(power_offset));
        put_u32(&mut blob, p_token_data + 0x3C, to_vptr(channels_offset));
        put_u32(&mut blob, p_token_data + 0x68, to_vptr(rails_offset));
        put_u32(&mut blob, p_token_data + 0xF4, to_vptr(profiles_offset));

        // Power devices table header: 30/18/19/0b
        blob[devices_offset..devices_offset + 4].copy_from_slice(&[0x30, 0x18, 0x19, 0x0B]);
        blob[devices_offset + 0x18 + 9 * 0x19..devices_offset + 0x18 + 10 * 0x19].copy_from_slice(&NVVDD_POWER_DEVICE);
        blob[devices_offset + 0x18 + 8 * 0x19..devices_offset + 0x18 + 9 * 0x19].copy_from_slice(&MSVDD_POWER_DEVICE);

        // Power channels table header: 20/11/1a/20
        blob[channels_offset..channels_offset + 4].copy_from_slice(&[0x20, 0x11, 0x1A, 0x20]);
        blob[channels_offset + 0x11 + 2 * 0x1A..channels_offset + 0x11 + 3 * 0x1A]
            .copy_from_slice(&CONNECTOR_INPUT_CHANNEL);
        for ch in [13usize, 26, 27] {
            blob[channels_offset + 0x11 + ch * 0x1A..channels_offset + 0x11 + (ch + 1) * 0x1A]
                .copy_from_slice(&NVVDD_CHANNEL);
        }
        for ch in [12usize, 28] {
            blob[channels_offset + 0x11 + ch * 0x1A..channels_offset + 0x11 + (ch + 1) * 0x1A]
                .copy_from_slice(&MSVDD_CHANNEL);
        }

        // Power policy table header: 40/<hs>/66/14 (20 rows)
        blob[power_offset..power_offset + 4].copy_from_slice(&[0x40, power_header_size, 0x66, 20]);

        // Empty power override profile table header
        blob[profiles_offset..profiles_offset + 10]
            .copy_from_slice(&[0x10, 0x0A, 0x05, 0x04, 0x07, 0x08, 0x01, 0x10, 0x09, 0x08]);

        // Main v3 object directory inside meta at meta_start + 0x300
        let main_dir_at = meta_start + 0x300;
        let main_objs: [(u32, usize, usize); 6] = [
            (0xFB, meta_pcir + 0x40, 0x20),
            (0xBE, meta_pcir, 0x18),
            (0x12, devices_offset, devices_size),
            (0x13, power_offset, power_obj_size),
            (0x16, channels_offset, channels_size),
            (0x23, profiles_offset, profiles_size),
        ];
        let main_base = main_dir_at + 16 + main_objs.len() * 60;
        assert!(main_base <= meta_pcir);
        put_u32(&mut blob, main_dir_at, 3);
        put_u32(&mut blob, main_dir_at + 4, 16);
        put_u32(&mut blob, main_dir_at + 8, main_objs.len() as u32);
        put_u32(&mut blob, main_dir_at + 12, u32::from(device));
        for (i, &(oid, data, size)) in main_objs.iter().enumerate() {
            let hdr = main_dir_at + 16 + i * 60;
            put_u32(&mut blob, hdr, oid);
            put_u32(&mut blob, hdr + 4, (data - main_base) as u32);
            put_u32(&mut blob, hdr + 8, size as u32);
        }

        Self {
            blob,
            legacy_size,
            efi_size,
            meta_start,
            meta_size,
            npds_start,
            npds_size,
            power_offset,
            profiles_offset,
        }
    }

    fn row_offset(&self, row: usize) -> usize {
        let hs = self.blob[self.power_offset + 1] as usize;
        self.power_offset + hs + row * 0x66
    }

    fn set_power_row(&mut self, row: usize, kind: u8, min_raw: u32, def_raw: u32, max_raw: u32) {
        let at = self.row_offset(row);
        self.blob[at] = kind;
        put_u32(&mut self.blob, at + 13, min_raw);
        put_u32(&mut self.blob, at + 17, def_raw);
        put_u32(&mut self.blob, at + 21, max_raw);
    }

    fn write_selection_stages(&mut self, stage1: &[(u8, u32, u8)], stage2: &[(u8, u32, u8)]) {
        let at = self.profiles_offset;
        self.blob[at + 0x0A..at + 0x0F].copy_from_slice(&[0x01, 0x08, 0x00, 0x00, 0x00]);
        for (j, &(prof, power, code)) in stage1.iter().enumerate() {
            let e = at + 0x0F + j * 7;
            self.blob[e] = 1;
            self.blob[e + 1] = prof;
            put_u32(&mut self.blob, e + 2, power);
            self.blob[e + 6] = code;
        }
        self.blob[at + 0x47..at + 0x4C].copy_from_slice(&[0x02, 0x00, 0x00, 0x00, 0x00]);
        for (j, &(prof, power, param)) in stage2.iter().enumerate() {
            let e = at + 0x4C + j * 7;
            self.blob[e] = 1;
            self.blob[e + 1] = prof;
            put_u32(&mut self.blob, e + 2, power);
            self.blob[e + 6] = param;
        }
    }

    fn write_profile(&mut self, index: usize, entries: &[(usize, u32, u32)]) {
        let row = self.profiles_offset + 0xFE + index * 0x49;
        self.blob[row] = 1;
        for (j, &(policy, field_code, value)) in entries.iter().enumerate() {
            let e = row + 1 + j * 9;
            self.blob[e] = 1;
            put_u32(&mut self.blob, e + 1, (policy as u32) | (field_code << 8));
            put_u32(&mut self.blob, e + 5, value);
        }
    }

    fn finalize(&mut self, name: &str) -> BiosImage {
        let parsed = BlackwellRom::parse(self.blob.clone(), name).expect("synthetic Blackwell must parse");
        for obj in &parsed.objects {
            let digest = sha384_bytes(&self.blob[obj.data..obj.data + obj.size]);
            self.blob[obj.hash_offset..obj.hash_offset + 48].copy_from_slice(&digest);
        }
        let d = parsed.directory;
        let dir_digest = sha384_bytes(&self.blob[d.header..d.data_base]);
        self.blob[d.digest_offset..d.digest_offset + 48].copy_from_slice(&dir_digest);

        let legacy_end = self.legacy_size;
        let efi_end = legacy_end + self.efi_size;
        let meta_end = self.meta_start + self.meta_size;
        let npds_end = self.npds_start + self.npds_size;
        fix_checksum(&mut self.blob[0..legacy_end]);
        fix_checksum(&mut self.blob[legacy_end..efi_end]);
        fix_checksum(&mut self.blob[self.meta_start..meta_end]);
        fix_checksum(&mut self.blob[self.npds_start..npds_end]);

        from_bytes(self.blob.clone(), name)
    }
}

// ---------------------------------------------------------------------------
// Synthetic TableRom builder (Ada, Ampere, Turing) with configurable chain copies
// ---------------------------------------------------------------------------

struct TableFixture {
    blob: Vec<u8>,
    chain_len: usize,
    copies: usize,
    power_offset: usize,
    channel_offset: usize,
    rel_offset: usize,
    profile_offset: usize,
    entry_size: usize,
    ch_entry_size: usize,
    ch_count: usize,
}

impl TableFixture {
    fn new(
        device: u16,
        power_header: (u8, u8, u8),
        ch_header: (u8, u8, u8, u8),
        copies: usize,
        tgp_channel: u8,
        reviewed_padding: bool,
    ) -> Self {
        let legacy_size = 0x2000usize;
        let efi_size = 0x0400usize;
        let npds_size = 0x3000usize;
        let chain_len = legacy_size + efi_size + npds_size;
        let mut chain = vec![0u8; chain_len];

        let init_image = |buf: &mut [u8], sig: [u8; 2], tag: &[u8; 4], img_type: u8, last: bool| {
            let sz = buf.len();
            buf[0..2].copy_from_slice(&sig);
            put_u16(buf, 0x18, 0x40);
            buf[0x40..0x44].copy_from_slice(tag);
            put_u16(buf, 0x44, 0x10DE);
            put_u16(buf, 0x46, device);
            put_u16(buf, 0x4A, 0x18);
            put_u16(buf, 0x50, (sz / 512) as u16);
            buf[0x54] = img_type;
            buf[0x55] = if last { 0x80 } else { 0x00 };
            if reviewed_padding {
                buf[sz - 16..sz - 1].fill(0xFF);
            } else {
                buf[sz - 16..sz - 1].fill(0x55);
            }
        };

        init_image(&mut chain[0..legacy_size], [0x55, 0xAA], b"PCIR", 0x00, false);
        init_image(
            &mut chain[legacy_size..legacy_size + efi_size],
            [0x55, 0xAA],
            b"PCIR",
            0x03,
            true,
        );
        let npds_start = legacy_size + efi_size;
        init_image(&mut chain[npds_start..], *b"VN", b"NPDS", 0xE0, true);

        // BIOS version string matching family prefix (Ada 95., Ampere 94., Turing 90.)
        let ver_str: &[u8] = if (0x2600..0x2900).contains(&device) {
            b"Version 95.02.00.00.01"
        } else if (0x2200..0x2600).contains(&device) {
            b"Version 94.02.00.00.01"
        } else {
            b"Version 90.02.00.00.01"
        };
        chain[0x80..0x80 + ver_str.len()].copy_from_slice(ver_str);

        // BIT header inside legacy with token 'P' (size 0xF8)
        let bit_at = 0x100usize;
        chain[bit_at..bit_at + 6].copy_from_slice(b"\xFF\xB8BIT\x00");
        chain[bit_at + 6] = 0;
        chain[bit_at + 7] = 1;
        chain[bit_at + 8] = 12;
        chain[bit_at + 9] = 6;
        chain[bit_at + 10] = 1;
        let bit_sum = chain[bit_at..bit_at + 11]
            .iter()
            .fold(0u8, |acc, &b| acc.wrapping_add(b));
        chain[bit_at + 11] = 0u8.wrapping_sub(bit_sum);
        let p_data = 0x200usize;
        chain[bit_at + 12] = b'P';
        chain[bit_at + 13] = 2;
        put_u16(&mut chain, bit_at + 14, 0xF8);
        put_u16(&mut chain, bit_at + 16, p_data as u16);

        let power_offset = npds_start + 0x100;
        let channel_offset = npds_start + 0xB00;
        let profile_offset = npds_start + 0x1800;

        // Logical BIT pointers map >= legacy_size into the NPDS data image at (ptr - legacy_size)
        let to_logical = |phys: usize| -> u32 { (phys - efi_size) as u32 };
        put_u32(&mut chain, p_data + 0x2C, to_logical(power_offset));
        put_u32(&mut chain, p_data + 0x3C, to_logical(channel_offset));
        put_u32(&mut chain, p_data + 0xF4, to_logical(profile_offset));

        // Power policy table: 20 rows
        let (pv, phs, psz) = power_header;
        chain[power_offset..power_offset + 4].copy_from_slice(&[pv, phs, psz, 20]);
        chain[power_offset + 10] = 2; // TGP row index 2
                                      // Default TGP row 2 (class 1 mW on tgp_channel)
        let row2 = power_offset + usize::from(phs) + 2 * usize::from(psz);
        chain[row2] = 0x01;
        chain[row2 + 1] = tgp_channel;
        put_u32(&mut chain, row2 + 2, 100_000);
        put_u32(&mut chain, row2 + 6, 300_000);
        put_u32(&mut chain, row2 + 10, 350_000);

        // Power channel table + 16 relationship entries of 31 bytes
        let (cv, chs, csz, ccnt) = ch_header;
        chain[channel_offset..channel_offset + 6].copy_from_slice(&[cv, chs, csz, ccnt, 31, 16]);
        let tgp_ch = channel_offset + usize::from(chs) + usize::from(tgp_channel) * usize::from(csz);
        chain[tgp_ch] = 0x02;
        chain[tgp_ch + 1] = 0xF5;
        let rel_offset = channel_offset + usize::from(chs) + usize::from(csz) * usize::from(ccnt);

        // Empty profile table header
        chain[profile_offset..profile_offset + 10].copy_from_slice(&PROFILE_HEADER);

        let mut blob = Vec::with_capacity(chain_len * copies);
        for _ in 0..copies {
            blob.extend_from_slice(&chain);
        }

        Self {
            blob,
            chain_len,
            copies,
            power_offset,
            channel_offset,
            rel_offset,
            profile_offset,
            entry_size: usize::from(psz),
            ch_entry_size: usize::from(csz),
            ch_count: usize::from(ccnt),
        }
    }

    fn write_all(&mut self, rel_offset: usize, bytes: &[u8]) {
        for c in 0..self.copies {
            let at = c * self.chain_len + rel_offset;
            self.blob[at..at + bytes.len()].copy_from_slice(bytes);
        }
    }

    fn power_row_offset(&self, row: usize) -> usize {
        let hs = self.blob[self.power_offset + 1] as usize;
        self.power_offset + hs + row * self.entry_size
    }

    fn set_power_row(&mut self, row: usize, flags: u8, ch: u8, min_raw: u32, def_raw: u32, max_raw: u32) {
        let at = self.power_row_offset(row);
        let mut buf = [0u8; 14];
        buf[0] = flags;
        buf[1] = ch;
        put_u32(&mut buf, 2, min_raw);
        put_u32(&mut buf, 6, def_raw);
        put_u32(&mut buf, 10, max_raw);
        self.write_all(at, &buf);
    }

    fn set_channel(&mut self, index: usize, data: &[u8]) {
        assert!(index < self.ch_count);
        let hs = self.blob[self.channel_offset + 1] as usize;
        let at = self.channel_offset + hs + index * self.ch_entry_size;
        let len = data.len().min(self.ch_entry_size);
        self.write_all(at, &data[..len]);
    }

    fn set_relationship(&mut self, index: usize, channel: u8) {
        let at = self.rel_offset + index * 31;
        let mut entry = [0u8; 31];
        entry[0] = 1;
        entry[1] = channel;
        entry[2..6].copy_from_slice(&UNIT_WEIGHT);
        self.write_all(at, &entry);
    }

    fn set_tgp_relationships(&mut self, first: u8, last: u8, tgp_channel: usize) {
        let hs = self.blob[self.channel_offset + 1] as usize;
        let at = self.channel_offset + hs + tgp_channel * self.ch_entry_size;
        self.write_all(at + 14, &[first, last]);
    }

    fn finalize(&mut self, name: &str) -> BiosImage {
        for c in 0..self.copies {
            let base = c * self.chain_len;
            fix_checksum(&mut self.blob[base..base + 0x2000]);
            fix_checksum(&mut self.blob[base + 0x2000..base + 0x2400]);
            fix_checksum(&mut self.blob[base + 0x2400..base + self.chain_len]);
        }
        from_bytes(self.blob.clone(), name)
    }
}

// ---------------------------------------------------------------------------
// 1. checksum_layout diagnostic & unreviewed padding read-only lock
// ---------------------------------------------------------------------------

#[test]
fn checksum_layout_flags_unreviewed_padding_and_locks_fields() {
    let mut padded = TableFixture::new(0x2684, (0x30, 0x32, 0x53), (0x20, 0x0A, 0x1A, 0x20), 1, 0, true);
    let img_ok = padded.finalize("ada_padded.rom");
    let (bindings_ok, diags_ok) = resolve_power(&img_ok);
    assert!(diags_ok.is_empty());
    assert!(find_binding(&bindings_ok, "power_max_w").descriptor.editable);

    let mut unpadded = TableFixture::new(0x2684, (0x30, 0x32, 0x53), (0x20, 0x0A, 0x1A, 0x20), 1, 0, false);
    let img_bad = unpadded.finalize("ada_unpadded.rom");
    let (bindings_bad, diags_bad) = resolve_power(&img_bad);
    assert_eq!(diags_bad.len(), 1);
    assert_eq!(diags_bad[0]["code"], "UNSUPPORTED_FORMAT");
    assert_eq!(diags_bad[0]["resolver"], "checksum_layout");
    assert_eq!(
        diags_bad[0]["message"],
        "a data image holding edited tables lacks the reviewed checksum padding; fields are read-only"
    );
    assert!(!find_binding(&bindings_bad, "power_max_w").descriptor.editable);
    assert!(!find_binding(&bindings_bad, "power_default_w").descriptor.editable);
    assert!(!find_binding(&bindings_bad, "power_min_w").descriptor.editable);
}

// ---------------------------------------------------------------------------
// 2. Blackwell desktop/Max-Q power, coupled rated 2/7, sense-level followers/capped,
//    uncoupled rows, unknown row 9 fallback, and full edit() round-trips
// ---------------------------------------------------------------------------

#[test]
fn blackwell_desktop_power_coupled_sense_levels_and_edit_roundtrip() {
    let mut fx = BwFixture::new(0x2BB4, 2, 0x3D);
    // Rows 2, 7, 8, 9 with valid desktop kinds & bounds (coupled: row2.default == row7.default == 325W)
    fx.set_power_row(2, 1, 1, 325_000, 325_000);
    fx.set_power_row(7, 13, 1, 325_000, 325_000);
    fx.set_power_row(8, 12, 100_000, 300_000, 325_000);
    fx.set_power_row(9, 11, 1, 32_500, 32_500);

    // Selection stages: codes 0..3 -> 150/300/450/600 W -> profiles 4, 5, 6, 7
    fx.write_selection_stages(
        &[
            (0xFF, 150_000, 0),
            (0xFF, 300_000, 1),
            (0xFF, 450_000, 2),
            (0xFF, 600_000, 3),
        ],
        &[
            (4, 150_000, 0xFF),
            (5, 300_000, 0xFF),
            (6, 450_000, 0xFF),
            (7, 600_000, 0xFF),
        ],
    );
    // Profile 4 (lowest end): 150W; Profile 5 (intermediate sense level!): 300W; Profiles 6 & 7 match base (325W)
    let make_entries = |pmax: u32, pdef: u32, r27_def: u32, imax: u32, idef: u32| -> [(usize, u32, u32); 8] {
        [
            (2, 0, pmax),
            (2, 1, r27_def),
            (7, 0, pmax),
            (7, 1, r27_def),
            (8, 0, pmax),
            (8, 1, pdef),
            (9, 0, imax),
            (9, 1, idef),
        ]
    };
    fx.write_profile(4, &make_entries(150_000, 150_000, 150_000, 15_000, 15_000));
    fx.write_profile(5, &make_entries(300_000, 290_000, 300_000, 30_000, 30_000));
    fx.write_profile(6, &make_entries(325_000, 300_000, 325_000, 32_500, 32_500));
    fx.write_profile(7, &make_entries(325_000, 300_000, 325_000, 32_500, 32_500));

    let img = fx.finalize("bw_maxq.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let pmax = find_binding(&bindings, "power_max_w");
    assert!(pmax.descriptor.editable);
    assert_eq!(pmax.descriptor.current, Some(json!(325.0)));
    assert_eq!(pmax.descriptor.experimental, None);
    assert_eq!(pmax.descriptor.extra_get("rated_policy_indices"), Some(&json!([2, 7])));
    assert_eq!(pmax.descriptor.extra_get("sense_level_profiles"), Some(&json!([5])));
    // Followers = profile 5 (rows 2/7/8 max + rows 2/7 default) = 5 offsets; Capped = profile 5 row 8 default = 1 offset
    assert_eq!(pmax.followers.len(), 5);
    assert_eq!(pmax.capped.len(), 1);

    // Row 9 does not match real SHA template -> falls back to input_policy_9_max_raw
    let row9 = find_binding(&bindings, "input_policy_9_max_raw");
    assert!(!row9.descriptor.editable);
    assert_eq!(row9.descriptor.current, Some(json!(32500)));
    assert_eq!(row9.descriptor.capability.vbios.writable, "unknown");

    // Raise power_max_w to 400 W: updates rows 2/7/8 max, rows 2/7 default, profiles 6/7, AND profile 5 followers!
    let raised = edit(&img, &changes(json!({ "power_max_w": 400 })), false).expect("raise power_max_w");
    for &off in &pmax.offsets {
        assert_eq!(get_u32(raised.blob(), off), 400_000);
    }
    for &off in &pmax.followers {
        assert_eq!(get_u32(raised.blob(), off), 400_000);
    }
    // Capped offset (profile 5 row 8 default = 290W) is untouched on raise
    assert_eq!(get_u32(raised.blob(), pmax.capped[0]), 290_000);

    // Lower power_max_w + power_default_w + power_min_w to 260/250/100 W: caps BOTH followers and capped offset!
    let lowered = edit(
        &img,
        &changes(json!({ "power_max_w": 260, "power_default_w": 250, "power_min_w": 100 })),
        false,
    )
    .expect("lower board power");
    for &off in &pmax.followers {
        assert_eq!(get_u32(lowered.blob(), off), 260_000);
    }
    assert_eq!(get_u32(lowered.blob(), pmax.capped[0]), 260_000);

    // Uncoupled rows 2/7 default (row 2 default = 310W != row 7 default = 325W): drops rated_policy_indices
    let mut fx_uncoupled = BwFixture::new(0x2BB4, 2, 0x3D);
    fx_uncoupled.set_power_row(2, 1, 1, 310_000, 325_000);
    fx_uncoupled.set_power_row(7, 13, 1, 325_000, 325_000);
    fx_uncoupled.set_power_row(8, 12, 100_000, 300_000, 325_000);
    fx_uncoupled.set_power_row(9, 11, 1, 32_500, 32_500);
    let img_unc = fx_uncoupled.finalize("bw_uncoupled.rom");
    let (b_unc, _) = resolve_power(&img_unc);
    let pmax_unc = find_binding(&b_unc, "power_max_w");
    assert!(pmax_unc.descriptor.extra_get("rated_policy_indices").is_none());
    assert_eq!(pmax_unc.descriptor.bounds.minimum, Some(json!(325.0)));

    // Coupled rows 2/7 holding stale lower rated value (310W != 325W ceiling) -> fixed_policy_rated_w metadata
    let mut fx_stale = BwFixture::new(0x2BB4, 2, 0x3D);
    fx_stale.set_power_row(2, 1, 1, 310_000, 325_000);
    fx_stale.set_power_row(7, 13, 1, 310_000, 325_000);
    fx_stale.set_power_row(8, 12, 100_000, 300_000, 325_000);
    fx_stale.set_power_row(9, 11, 1, 32_500, 32_500);
    let img_stale = fx_stale.finalize("bw_stale_rated.rom");
    let (b_stale, _) = resolve_power(&img_stale);
    let pmax_stale = find_binding(&b_stale, "power_max_w");
    assert_eq!(
        pmax_stale.descriptor.extra_get("fixed_policy_rated_w"),
        Some(&json!(310.0))
    );
    assert!(pmax_stale
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("still hold 310 W"));
}

// ---------------------------------------------------------------------------
// 3. Blackwell XOC bound top override profile (base 2001 W preserved, profile 7 edited)
// ---------------------------------------------------------------------------

#[test]
fn blackwell_xoc_top_override_profile_binding_and_edit() {
    let mut fx = BwFixture::new(0x2B85, 2, 0x38);
    fx.set_power_row(2, 1, 1, 2_001_000, 2_001_000);
    fx.set_power_row(7, 13, 1, 2_001_000, 2_001_000);
    fx.set_power_row(8, 12, 100_000, 2_001_000, 2_001_000);
    fx.set_power_row(9, 11, 1, 5_001_000, 5_001_000);
    fx.write_selection_stages(
        &[
            (0xFF, 150_000, 0),
            (0xFF, 300_000, 1),
            (0xFF, 450_000, 2),
            (0xFF, 600_000, 3),
        ],
        &[
            (4, 150_000, 0xFF),
            (5, 300_000, 0xFF),
            (6, 450_000, 0xFF),
            (7, 600_000, 0xFF),
        ],
    );
    let make_entries = |pmax: u32, pdef: u32, imax: u32| -> [(usize, u32, u32); 8] {
        [
            (2, 0, pmax),
            (2, 1, pmax),
            (7, 0, pmax),
            (7, 1, pmax),
            (8, 0, pmax),
            (8, 1, pdef),
            (9, 0, imax),
            (9, 1, imax),
        ]
    };
    fx.write_profile(4, &make_entries(150_000, 150_000, 15_000));
    fx.write_profile(5, &make_entries(300_000, 300_000, 30_000));
    fx.write_profile(6, &make_entries(450_000, 450_000, 45_000));
    fx.write_profile(7, &make_entries(1_200_000, 1_000_000, 120_000));

    let img = fx.finalize("bw_xoc.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let pmax = find_binding(&bindings, "power_max_w");
    let pdef = find_binding(&bindings, "power_default_w");
    let pmin = find_binding(&bindings, "power_min_w");
    assert_eq!(pmax.descriptor.current, Some(json!(1200.0)));
    assert_eq!(pmax.descriptor.bounds.maximum, Some(json!(2001.0)));
    assert_eq!(pmax.descriptor.experimental, Some(true));
    assert_eq!(pmax.descriptor.extra_get("bound_profile"), Some(&json!(7)));
    assert_eq!(pdef.descriptor.current, Some(json!(1000.0)));
    assert_eq!(pdef.descriptor.experimental, Some(true));
    // power_min_w is NOT bound to profile 7 and stays non-experimental
    assert_eq!(pmin.descriptor.experimental, None);

    let edited = edit(
        &img,
        &changes(json!({ "power_max_w": 1500, "power_default_w": 1100 })),
        false,
    )
    .expect("edit XOC bound profile");
    // Base row 8 maximum stays 2001 W while profile 7 moves to 1500 / 1100 W
    assert_eq!(get_u32(edited.blob(), fx.row_offset(8) + 21), 2_001_000);
    let (after, _) = resolve_power(&edited.image);
    assert_eq!(
        find_binding(&after, "power_max_w").descriptor.current,
        Some(json!(1500.0))
    );
    assert_eq!(
        find_binding(&after, "power_default_w").descriptor.current,
        Some(json!(1100.0))
    );
}

// ---------------------------------------------------------------------------
// 4. Blackwell notebook layout: power, notebook_base_tgp_w, runtime_power_limit_unlock
// ---------------------------------------------------------------------------

#[test]
fn blackwell_notebook_base_tgp_and_runtime_unlock_roundtrip() {
    let mut fx = BwFixture::new(0x2C18, 2, 0x3D);
    // Notebook header bytes 21..23 = ff ff 02
    let p_hdr = fx.power_offset;
    fx.blob[p_hdr + 21..p_hdr + 24].copy_from_slice(&[0xFF, 0xFF, 0x02]);
    let row2 = fx.row_offset(2);
    fx.blob[row2..row2 + NOTEBOOK_TGP_ROW_PREFIX.len()].copy_from_slice(&NOTEBOOK_TGP_ROW_PREFIX);
    fx.set_power_row(2, 1, 5_000, 95_000, 175_000);
    put_u32(&mut fx.blob, row2 + NOTEBOOK_BASE_TGP_OFFSET, 150_000);

    let img = fx.finalize("bw_notebook.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let pmax = find_binding(&bindings, "power_max_w");
    let base_tgp = find_binding(&bindings, "notebook_base_tgp_w");
    let unlock = find_binding(&bindings, "runtime_power_limit_unlock");
    assert_eq!(pmax.descriptor.extra_get("notebook_tgp"), Some(&json!(true)));
    assert_eq!(base_tgp.descriptor.current, Some(json!(150.0)));
    assert_eq!(base_tgp.descriptor.opt_in, Some(true));
    assert_eq!(base_tgp.descriptor.experimental, None); // hardware-tested on gb20x
    assert_eq!(unlock.descriptor.current, Some(json!(0)));
    assert_eq!(unlock.descriptor.opt_in, Some(true));
    assert_eq!(unlock.descriptor.experimental, Some(true));
    assert_eq!(unlock.encoding, Encoding::U8);

    // Joint raise of ceiling + default + base TGP + unlock=1
    let edited = edit(
        &img,
        &changes(json!({
            "power_max_w": 190,
            "power_default_w": 110,
            "notebook_base_tgp_w": 165,
            "runtime_power_limit_unlock": 1
        })),
        false,
    )
    .expect("edit Blackwell notebook");
    assert_eq!(edited.blob()[p_hdr + 22], 2);
    assert_eq!(get_u32(edited.blob(), row2 + NOTEBOOK_BASE_TGP_OFFSET), 165_000);

    // Round-trip runtime_power_limit_unlock 0 -> 1 -> 0 restores exact stock bytes
    let on = edit(&img, &changes(json!({ "runtime_power_limit_unlock": 1 })), false).expect("unlock on");
    let off = edit(&on.image, &changes(json!({ "runtime_power_limit_unlock": 0 })), false).expect("unlock off");
    assert_eq!(off.blob(), img.blob());

    // Reject notebook_base_tgp_w above power_max_w
    let err = edit(
        &img,
        &changes(json!({ "power_max_w": 190, "notebook_base_tgp_w": 200 })),
        false,
    )
    .expect_err("base TGP above ceiling must fail");
    assert_eq!(err.code, "OUT_OF_BOUNDS");
}

// ---------------------------------------------------------------------------
// 5. Ada desktop: multi-chain copies, override profiles + direct profile,
//    connector_power (threshold_rows & current_limit_rows), nvvdd_power same_channel_rows
// ---------------------------------------------------------------------------

#[test]
fn ada_override_profiles_direct_profile_and_multi_chain_edit() {
    let mut fx = TableFixture::new(0x2684, (0x30, 0x32, 0x53), (0x20, 0x0A, 0x1A, 0x20), 2, 0, true);
    // TGP row 2: 150 / 450 / 600 W
    fx.set_power_row(2, 0x01, 0, 150_000, 450_000, 600_000);

    // Channel 5 = 16-pin auxiliary connector input (rail 0xda, curr_corr_offset = 200)
    let mut ch5 = [0u8; 26];
    ch5[0] = 5;
    ch5[1] = 0xDA;
    ch5[2..8].copy_from_slice(&CHANNEL_12V);
    ch5[8..15].copy_from_slice(&CONNECTOR_16PIN_PARAMETERS);
    ch5[15] = 1;
    fx.set_channel(5, &ch5);
    fx.set_relationship(0, 5);
    fx.set_tgp_relationships(0, 0, 0);

    // Channel 9 = 12 V input current channel, channel 18 = NVVDD power, channel 19 = NVVDD current
    fx.set_channel(9, &INPUT_12V_CHANNEL);
    fx.set_channel(18, &NVVDD_POWER_CHANNEL);
    fx.set_channel(19, &NVVDD_CURRENT_CHANNEL);

    // Configure Ada override profiles (P+0xF4):
    // Row 0 (sense): codes 0..3; code 2 -> direct 2, vote 450W; code 3 -> direct 3, vote 600W
    let p_at = fx.profile_offset;
    let s0 = p_at + 0x0A;
    let s1 = s0 + 0x3D;
    let s2 = s1 + 0x3D;
    let s3 = s2 + 0x3D;
    fx.write_all(s0, &ADA_SELECTION_HEADERS[0]);
    fx.write_all(s1, &ADA_SELECTION_HEADERS[1]);
    for row_start in [s0, s1, s2, s3] {
        for j in 0..8 {
            fx.write_all(row_start + 5 + j * 7, &SELECTION_UNUSED);
        }
    }
    let write_sel = |fx: &mut TableFixture, start: usize, j: usize, prof: u8, val: u32, param: u8| {
        let mut e = [0u8; 7];
        e[0] = 1;
        e[1] = prof;
        put_u32(&mut e, 2, val);
        e[6] = param;
        fx.write_all(start + 5 + j * 7, &e);
    };
    write_sel(&mut fx, s0, 0, 0xFF, 0, 0);
    write_sel(&mut fx, s0, 1, 0xFF, 300_000, 1);
    write_sel(&mut fx, s0, 2, 2, 450_000, 2);
    write_sel(&mut fx, s0, 3, 3, 600_000, 3);
    write_sel(&mut fx, s1, 0, 4, 300_000, 0xFF);
    write_sel(&mut fx, s1, 1, 5, 450_000, 0xFF);
    write_sel(&mut fx, s1, 2, 6, 600_000, 0xFF);

    let write_prof = |fx: &mut TableFixture, idx: usize, entries: &[(usize, u32, u32)]| {
        let row = p_at + 0xFE + idx * 0x49;
        fx.write_all(row, &[1]);
        for (j, &(pol, fld, val)) in entries.iter().enumerate() {
            let mut e = [0u8; 9];
            e[0] = 1;
            put_u32(&mut e, 1, (pol as u32) | (fld << 8));
            put_u32(&mut e, 5, val);
            fx.write_all(row + 1 + j * 9, &e);
        }
    };
    // Direct profiles 2 & 3 set row 6 (unmatched row -> kept as stored in direct_profile_note)
    write_prof(&mut fx, 2, &[(6, 0, 450_000)]);
    write_prof(&mut fx, 3, &[(6, 0, 600_000)]);
    // Threshold profiles 4 (300W), 5 (450W), 6 (600W matches base TGP!)
    write_prof(&mut fx, 4, &[(2, 0, 300_000), (2, 1, 300_000)]);
    write_prof(&mut fx, 5, &[(2, 0, 450_000)]);
    write_prof(&mut fx, 6, &[(2, 0, 600_000), (2, 1, 450_000)]);

    let img = fx.finalize("ada_profiles.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let pmax = find_binding(&bindings, "power_max_w");
    let pdef = find_binding(&bindings, "power_default_w");
    assert!(pmax.descriptor.editable);
    assert_eq!(pmax.descriptor.experimental, Some(true)); // bound to override profiles
    assert_eq!(pmax.descriptor.bounds.minimum, Some(json!(450.0)));
    assert_eq!(pmax.offsets.len(), 4); // 2 duplicate chains x (base row 2 + profile 6)
    let op = pmax.descriptor.extra_get("override_profiles").unwrap();
    assert_eq!(op["top_profile"], json!(6));
    assert_eq!(op["top_direct_profile"], json!(3));
    assert_eq!(op["top_sense_code"], json!(TOP_SENSE_CODE));
    assert!(pmax.descriptor.reason.as_deref().unwrap().contains("direct profile 3"));
    assert!(pdef
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("sets the TGP maximum to 450 W"));

    // Edit across both duplicate chains and profile 6
    let edited = edit(
        &img,
        &changes(json!({ "power_max_w": 650, "power_default_w": 500 })),
        false,
    )
    .expect("edit Ada profiled power");
    for &off in &pmax.offsets {
        assert_eq!(get_u32(edited.blob(), off), 650_000);
    }
    for &off in &pdef.offsets {
        assert_eq!(get_u32(edited.blob(), off), 500_000);
    }
}

// ---------------------------------------------------------------------------
// 6. Ada notebook base TGP (commit 2a7267f, 91-byte row 2 +87)
// ---------------------------------------------------------------------------

#[test]
fn ada_notebook_base_tgp_edit_across_chains() {
    let mut fx = TableFixture::new(0x2717, (0x30, 0x34, 0x5B), (0x20, 0x0A, 0x1A, 0x20), 2, 0, true);
    // Notebook header: bytes 10..13 = ff ff ff 02, byte 38 = 2
    fx.write_all(fx.power_offset + 10, &[0xFF, 0xFF, 0xFF, 0x02]);
    fx.write_all(fx.power_offset + 38, &[2]);
    // Row 2: flags=1, min=5W, def=80W, max=175W, params at +34..+42, base_tgp=105W at +87
    fx.set_power_row(2, 0x01, 0, 5_000, 80_000, 175_000);
    let r2 = fx.power_row_offset(2);
    fx.write_all(r2 + 34, &[0x02, 0x2B, 0x07, 0x85, 0x0F, 0x80, 0x10, 0x01]);
    fx.write_all(r2 + 87, &105_000_u32.to_le_bytes());

    let img = fx.finalize("ada_notebook.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let pmax = find_binding(&bindings, "power_max_w");
    let base = find_binding(&bindings, "notebook_base_tgp_w");
    assert_eq!(pmax.descriptor.experimental, Some(true));
    assert_eq!(base.descriptor.current, Some(json!(105.0)));
    assert_eq!(base.descriptor.opt_in, Some(true));
    assert_eq!(base.descriptor.experimental, Some(true)); // untested on Ada
    assert_eq!(base.offsets.len(), 2); // written in both duplicate chains

    let edited = edit(
        &img,
        &changes(json!({ "power_max_w": 185, "power_default_w": 95, "notebook_base_tgp_w": 130 })),
        false,
    )
    .expect("edit Ada notebook base TGP");
    for &off in &base.offsets {
        assert_eq!(get_u32(edited.blob(), off), 130_000);
    }
}

// ---------------------------------------------------------------------------
// 7. Ampere desktop: slot_power, connector_power + connector_sum_power,
//    input_current, output_ocp (5001 A unlimited ignored + other_nvvdd_rows),
//    power_thresholds (slot_current, connector_current, nvvdd_power_threshold)
// ---------------------------------------------------------------------------

#[test]
fn ampere_desktop_limits_sum_channels_unlimited_ocp_and_thresholds() {
    let mut fx = TableFixture::new(0x2204, (0x30, 0x2C, 0x47), (0x20, 0x0A, 0x1A, 0x20), 1, 0, true);
    // TGP row 2: 100 / 350 / 400 W
    fx.set_power_row(2, 0x01, 0, 100_000, 350_000, 400_000);

    // Channel 4 = PCIe slot (rail 0xff)
    fx.set_channel(4, &SLOT_CHANNEL);
    // Channels 5 & 6 = external 12V connector sense channels (rails 0xfa, 0xfb)
    let make_12v = |rail: u8, prov: u8| -> [u8; 26] {
        let mut ch = [0u8; 26];
        ch[0] = 5;
        ch[1] = rail;
        ch[2..8].copy_from_slice(&CHANNEL_12V);
        ch[15] = prov;
        ch
    };
    fx.set_channel(5, &make_12v(0xFA, 1));
    fx.set_channel(6, &make_12v(0xFB, 2));
    // Channel 7 = class-2 sum of channels 5 & 6 (connector_sum)
    let mut ch7 = [0u8; 26];
    ch7[0] = 2;
    ch7[1] = 0xE0;
    ch7[2..8].copy_from_slice(&CHANNEL_12V);
    ch7[14] = 0;
    ch7[15] = 1;
    fx.set_channel(7, &ch7);
    fx.set_relationship(0, 5);
    fx.set_relationship(1, 6);
    // Channel 9 = 12 V input current (rail 0xe0)
    fx.set_channel(9, &make_12v(0xE0, 0x0E));
    // Channel 18 = NVVDD power (class 1, rail 1, sensor 5), channel 19 = NVVDD current (sensor 6)
    fx.set_channel(18, &NVVDD_POWER_CHANNEL);
    fx.set_channel(19, &NVVDD_CURRENT_CHANNEL);

    // Row 5: slot_power (class 4 mW, ch 4)
    fx.set_power_row(5, 0x04, 4, 1_000, 66_000, 66_000);
    // Row 6 & 7: connector_1 & connector_2 power (class 4 mW, ch 5 & 6)
    fx.set_power_row(6, 0x04, 5, 1_000, 162_000, 175_000);
    fx.set_power_row(7, 0x04, 6, 1_000, 162_000, 175_000);
    // Row 8: slot_current (class 5 mA, ch 4, param0 = 0)
    fx.set_power_row(8, 0x15, 4, 1_000, 8_500, 10_000);
    // Row 9 & 10: connector_1 & connector_2 current thresholds (class 5 mA, ch 5/6, param0 = 1/2)
    fx.set_power_row(9, 0x15, 5, 1_000, 18_000, 22_000);
    fx.write_all(fx.power_row_offset(9) + 14, &[1]);
    fx.set_power_row(10, 0x15, 6, 1_000, 18_000, 22_000);
    fx.write_all(fx.power_row_offset(10) + 14, &[2]);
    // Row 11: connector_sum_power (class 4 mW, ch 7)
    fx.set_power_row(11, 0x04, 7, 1_000, 300_000, 350_000);
    // Row 13: nvvdd_output_ocp (class 0 mA, ch 19) + Row 18: 5001 A unlimited row (must NOT block row 13!)
    fx.set_power_row(13, 0x10, 19, 1_000, 350_000, 400_000);
    fx.set_power_row(18, 0x10, 19, 1_000, 5_001_000, 5_001_000);
    // Row 14: input_current (class 5 mA, ch 9)
    fx.set_power_row(14, 0x15, 9, 1_000, 35_000, 40_000);
    // Row 16: nvvdd_power_threshold (class 5 mW, ch 18, param0 = 0) + Row 17: other threshold (param0 = 7)
    fx.set_power_row(16, 0x05, 18, 1_000, 93_750, 125_000);
    fx.write_all(fx.power_row_offset(16) + 14, &[0]);
    fx.set_power_row(17, 0x05, 18, 1_000, 80_000, 80_000);
    fx.write_all(fx.power_row_offset(17) + 14, &[7]);

    let img = fx.finalize("ampere_desktop.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    // Slot power is hardware-tested on Ampere -> non-experimental
    let slot = find_binding(&bindings, "slot_power_max_w");
    assert!(slot.descriptor.editable);
    assert_eq!(slot.descriptor.experimental, None);

    // Connector 1 references connector_sum_power in summed_cap_rows and reason
    let c1 = find_binding(&bindings, "connector_1_power_max_w");
    assert!(c1.descriptor.editable);
    assert!(c1.descriptor.extra_get("summed_cap_rows").is_some());
    assert!(c1
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("connector_sum_power_rated_w and connector_sum_power_max_w too"));

    let csum = find_binding(&bindings, "connector_sum_power_rated_w");
    assert!(csum.descriptor.editable);
    assert_eq!(csum.descriptor.extra_get("summed_channels"), Some(&json!([5, 6])));

    // NVVDD output OCP ignores 5001 A row 18 and caps upper_raw at 5000999
    let ocp = find_binding(&bindings, "nvvdd_output_ocp_max_ma");
    assert!(ocp.descriptor.editable);
    assert_eq!(ocp.descriptor.bounds.maximum, Some(json!(5000999.0)));
    assert!(ocp.descriptor.extra_get("unlimited_rows").is_some());
    assert!(ocp.descriptor.extra_get("other_nvvdd_rows").is_some());

    // NVVDD power threshold ignores param0=7 row 17 and lists it in other_threshold_rows
    let npwr = find_binding(&bindings, "nvvdd_power_threshold_rated_w");
    assert!(npwr.descriptor.editable);
    assert_eq!(npwr.descriptor.current, Some(json!(93.75)));
    assert!(npwr.descriptor.extra_get("other_threshold_rows").is_some());

    // Connector current thresholds 1 & 2 and slot current threshold and input current all editable
    assert!(
        find_binding(&bindings, "slot_current_threshold_rated_ma")
            .descriptor
            .editable
    );
    assert!(
        find_binding(&bindings, "connector_1_current_threshold_rated_ma")
            .descriptor
            .editable
    );
    assert!(
        find_binding(&bindings, "connector_2_current_threshold_rated_ma")
            .descriptor
            .editable
    );
    assert!(find_binding(&bindings, "input_current_rated_ma").descriptor.editable);

    // Edit several fields together
    let edited = edit(
        &img,
        &changes(json!({
            "power_max_w": 450,
            "slot_power_max_w": 75,
            "slot_power_rated_w": 70,
            "connector_sum_power_max_w": 420,
            "connector_sum_power_rated_w": 400,
            "nvvdd_output_ocp_max_ma": 450000,
            "nvvdd_output_ocp_rated_ma": 400000,
            "nvvdd_power_threshold_max_w": 150,
            "nvvdd_power_threshold_rated_w": 120
        })),
        false,
    )
    .expect("edit Ampere desktop limits");
    let (after, _) = resolve_power(&edited.image);
    assert_eq!(
        find_binding(&after, "connector_sum_power_rated_w").descriptor.current,
        Some(json!(400.0))
    );
    assert_eq!(
        find_binding(&after, "nvvdd_power_threshold_rated_w").descriptor.current,
        Some(json!(120.0))
    );
}

// ---------------------------------------------------------------------------
// 8. Turing notebook: turing_battery_limits (battery + D2..D5 + non-falling guard)
//    & runtime_power_limit_unlock (non-experimental on Turing, 0 -> 1 -> 0 round-trip)
// ---------------------------------------------------------------------------

#[test]
fn turing_notebook_battery_dnotifier_and_runtime_unlock() {
    let mut fx = TableFixture::new(0x1F14, (0x30, 0x2C, 0x42), (0x20, 0x06, 0x16, 0x14), 2, 0, true);
    // Notebook header bytes 10..13 = ff ff ff 02; D2..D5 = 40/30/20/10 W at header +14..+30
    fx.write_all(fx.power_offset + 10, &[0xFF, 0xFF, 0xFF, 0x02]);
    for (i, &mw) in [40_000_u32, 30_000, 20_000, 10_000].iter().enumerate() {
        fx.write_all(fx.power_offset + 14 + 4 * i, &mw.to_le_bytes());
    }
    // TGP row 2: 5 / 115 / 115 W, battery limit = 41 W at row +30
    fx.set_power_row(2, 0x01, 0, 5_000, 115_000, 115_000);
    fx.write_all(fx.power_row_offset(2) + 30, &41_000_u32.to_le_bytes());

    let img = fx.finalize("turing_laptop.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    // runtime_power_limit_unlock is hardware-tested on Turing -> experimental is None
    let unlock = find_binding(&bindings, "runtime_power_limit_unlock");
    assert!(unlock.descriptor.editable);
    assert_eq!(unlock.descriptor.experimental, None);
    assert_eq!(unlock.descriptor.opt_in, Some(true));
    assert_eq!(unlock.offsets.len(), 2);

    // Battery & D2..D5 are opt-in and experimental
    let bat = find_binding(&bindings, "power_battery_w");
    assert!(bat.descriptor.editable);
    assert_eq!(bat.descriptor.current, Some(json!(41.0)));
    assert_eq!(bat.descriptor.opt_in, Some(true));
    assert_eq!(bat.descriptor.experimental, Some(true));
    let d2 = find_binding(&bindings, "power_dnotifier_d2_w");
    let d5 = find_binding(&bindings, "power_dnotifier_d5_w");
    assert_eq!(d2.descriptor.ordering_group.as_deref(), Some("notebook-dnotifier"));
    assert_eq!(d2.descriptor.extra_get("dnotifier_level"), Some(&json!(2)));
    assert_eq!(d5.descriptor.bounds.minimum, Some(json!(5.0)));

    // Joint edit of battery + D2..D5 + runtime_power_limit_unlock across both chains
    let edited = edit(
        &img,
        &changes(json!({
            "power_battery_w": 50,
            "power_dnotifier_d2_w": 45,
            "power_dnotifier_d3_w": 40,
            "power_dnotifier_d4_w": 25,
            "power_dnotifier_d5_w": 15,
            "runtime_power_limit_unlock": 1
        })),
        false,
    )
    .expect("edit Turing notebook limits");
    let (after, _) = resolve_power(&edited.image);
    assert_eq!(
        find_binding(&after, "power_battery_w").descriptor.current,
        Some(json!(50.0))
    );
    assert_eq!(
        find_binding(&after, "power_dnotifier_d2_w").descriptor.current,
        Some(json!(45.0))
    );
    assert_eq!(
        find_binding(&after, "runtime_power_limit_unlock").descriptor.current,
        Some(json!(1))
    );

    // Round-trip unlock 0 -> 1 -> 0 restores exact stock bytes across both chains
    let on = edit(&img, &changes(json!({ "runtime_power_limit_unlock": 1 })), false).expect("unlock on");
    let off = edit(&on.image, &changes(json!({ "runtime_power_limit_unlock": 0 })), false).expect("unlock off");
    assert_eq!(off.blob(), img.blob());

    // Reject non-falling D-notifier edit (D2 < D3)
    let err = edit(
        &img,
        &changes(json!({ "power_dnotifier_d2_w": 20, "power_dnotifier_d3_w": 30 })),
        false,
    )
    .expect_err("non-falling D-notifier must fail");
    assert_eq!(err.code, "OUT_OF_BOUNDS");

    // Stored non-falling D-notifier levels become read-only
    fx.write_all(fx.power_offset + 14, &15_000_u32.to_le_bytes()); // D2 = 15W < D3 = 30W
    let bad_img = fx.finalize("turing_nonfalling.rom");
    let (bad_bindings, _) = resolve_power(&bad_img);
    let bad_d2 = find_binding(&bad_bindings, "power_dnotifier_d2_w");
    assert!(!bad_d2.descriptor.editable);
    assert_eq!(
        bad_d2.descriptor.reason.as_deref(),
        Some("read-only: the stored D-notifier levels do not fall from D2 to D5")
    );
}

// ---------------------------------------------------------------------------
// 9. Turing desktop: class-1 slot power, hardware-tested connector power,
//    class-10 NVVDD current limit with nvvdd_threshold_rows
// ---------------------------------------------------------------------------

#[test]
fn turing_desktop_class1_slot_connectors_and_nvvdd_limit() {
    let mut fx = TableFixture::new(0x1E07, (0x30, 0x2C, 0x42), (0x20, 0x06, 0x16, 0x14), 1, 9, true);
    fx.set_power_row(2, 0x01, 9, 100_000, 260_000, 300_000);

    // Channel 3 = PCIe slot (22-byte Turing prefix of SLOT_CHANNEL)
    fx.set_channel(3, &SLOT_CHANNEL[..22]);
    // Channel 4 = external connector (rail 0xfa, with Turing curr_corr_offset = 200)
    let mut ch4 = [0u8; 22];
    ch4[0] = 5;
    ch4[1] = 0xFA;
    ch4[2..8].copy_from_slice(&CHANNEL_12V);
    put_u32(&mut ch4, 10, 200);
    ch4[15] = 1;
    fx.set_channel(4, &ch4);
    // Channel 18 = NVVDD threshold (sensor 5), Channel 19 = NVVDD current limit (sensor 6)
    fx.set_channel(18, &NVVDD_POWER_CHANNEL[..22]);
    fx.set_channel(19, &NVVDD_CURRENT_CHANNEL[..22]);

    // Row 3: class-1 mW slot power (like MSI GTX 1650)
    fx.set_power_row(3, 0x01, 3, 30_000, 63_000, 74_000);
    // Row 4: class-4 mW connector power (hardware-tested on Turing -> non-experimental!)
    fx.set_power_row(4, 0x04, 4, 1_000, 143_000, 167_000);
    // Row 12: class-5 mA NVVDD threshold on channel 18
    fx.set_power_row(12, 0x15, 18, 1_000, 200_000, 250_000);
    // Row 13: class-10 mA NVVDD output current limit on channel 19
    fx.set_power_row(13, 0x1A, 19, 1_000, 300_000, 350_000);

    let img = fx.finalize("turing_desktop.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let slot = find_binding(&bindings, "slot_power_max_w");
    assert!(slot.descriptor.editable);
    assert_eq!(slot.descriptor.experimental, Some(true));
    assert!(slot
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("class-1 policy like the TGP"));

    let conn = find_binding(&bindings, "connector_1_power_max_w");
    assert!(conn.descriptor.editable);
    assert_eq!(conn.descriptor.experimental, None); // hardware-tested on Turing!

    let ocp = find_binding(&bindings, "nvvdd_output_ocp_rated_ma");
    assert!(ocp.descriptor.editable);
    assert_eq!(ocp.descriptor.opt_in, Some(true));
    assert!(ocp.descriptor.extra_get("nvvdd_threshold_rows").is_some());
    assert!(ocp
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("row 12 is a class-5 mA threshold"));
}

// ---------------------------------------------------------------------------
// 10. Ampere read-only conflict guards (same_channel_rows, disagreeing input_current,
//     rival class-0 NVVDD output current channel)
// ---------------------------------------------------------------------------

#[test]
fn ampere_conflict_guards_keep_ambiguous_policies_read_only() {
    let mut fx = TableFixture::new(0x2204, (0x30, 0x2C, 0x47), (0x20, 0x0A, 0x1A, 0x20), 1, 0, true);
    fx.set_power_row(2, 0x01, 0, 100_000, 350_000, 400_000);

    // Channel 9 = 12 V input current with TWO rows holding differing maxima -> max read-only, rated editable
    let mut ch9 = [0u8; 26];
    ch9[0] = 5;
    ch9[1] = 0xE0;
    ch9[2..8].copy_from_slice(&CHANNEL_12V);
    ch9[15] = 0x0E;
    fx.set_channel(9, &ch9);
    fx.set_power_row(14, 0x15, 9, 1_000, 45_000, 48_000);
    fx.set_power_row(15, 0x15, 9, 1_000, 45_000, 50_000);

    // Two distinct NVVDD current channels (19 and 20) both carrying real class-0 mA limits -> rival blocks edit
    fx.set_channel(19, &NVVDD_CURRENT_CHANNEL);
    fx.set_channel(20, &NVVDD_CURRENT_CHANNEL);
    fx.set_power_row(13, 0x10, 19, 1_000, 300_000, 350_000);
    fx.set_power_row(18, 0x10, 20, 1_000, 320_000, 360_000);

    // Two class-5 mW NVVDD power rows on channel 18 BOTH with param0=0 -> same_channel_rows blocks edit
    fx.set_channel(18, &NVVDD_POWER_CHANNEL);
    fx.set_power_row(16, 0x05, 18, 1_000, 90_000, 120_000);
    fx.set_power_row(17, 0x05, 18, 1_000, 95_000, 125_000);

    let img = fx.finalize("ampere_conflicts.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let ic_max = find_binding(&bindings, "input_current_max_ma");
    let ic_rated = find_binding(&bindings, "input_current_rated_ma");
    assert!(!ic_max.descriptor.editable);
    assert_eq!(ic_max.descriptor.current, None);
    assert!(ic_rated.descriptor.editable);
    assert_eq!(ic_rated.descriptor.current, Some(json!(45000.0)));

    let ocp = find_binding(&bindings, "nvvdd_output_ocp_rated_ma");
    assert!(!ocp.descriptor.editable);
    assert!(
        ocp.descriptor.reason.as_deref().unwrap().contains("same_channel")
            || ocp.descriptor.reason.as_deref().unwrap().contains("another policy row")
    );

    let npwr = find_binding(&bindings, "nvvdd_power_threshold_rated_w");
    assert!(!npwr.descriptor.editable);
    assert!(npwr.descriptor.extra_get("same_channel_rows").is_some());
    assert!(npwr
        .descriptor
        .reason
        .as_deref()
        .unwrap()
        .contains("another hardware threshold"));
}

// ---------------------------------------------------------------------------
// 11. Ampere notebook: runtime_power_limit_unlock (experimental) + round-trip
// ---------------------------------------------------------------------------

#[test]
fn ampere_notebook_runtime_unlock_roundtrip() {
    let mut fx = TableFixture::new(0x249D, (0x30, 0x2C, 0x47), (0x20, 0x0A, 0x1A, 0x20), 2, 0, true);
    fx.write_all(fx.power_offset + 10, &[0xFF, 0xFF, 0xFF, 0x02]);
    fx.set_power_row(2, 0x01, 0, 5_000, 115_000, 140_000);

    let img = fx.finalize("ampere_laptop.rom");
    let (bindings, diags) = resolve_power(&img);
    assert!(diags.is_empty());

    let pmax = find_binding(&bindings, "power_max_w");
    assert_eq!(pmax.descriptor.extra_get("notebook_tgp"), Some(&json!(true)));
    assert_eq!(pmax.descriptor.experimental, None); // hardware-tested on Ampere

    let unlock = find_binding(&bindings, "runtime_power_limit_unlock");
    assert!(unlock.descriptor.editable);
    assert_eq!(unlock.descriptor.experimental, Some(true));
    assert_eq!(unlock.offsets.len(), 2);

    let on = edit(&img, &changes(json!({ "runtime_power_limit_unlock": 1 })), false).expect("unlock on");
    let off = edit(&on.image, &changes(json!({ "runtime_power_limit_unlock": 0 })), false).expect("unlock off");
    assert_eq!(off.blob(), img.blob());
}

// ---------------------------------------------------------------------------
// 12. Blackwell structural diagnostics (disagreeing board maxima & undecoded profiles)
// ---------------------------------------------------------------------------

#[test]
fn blackwell_structural_diagnostics_on_disagreeing_maxima_and_bad_profiles() {
    // Disagreeing board maxima between rows 2 and 8
    let mut fx1 = BwFixture::new(0x2BB4, 2, 0x3D);
    fx1.set_power_row(2, 1, 1, 325_000, 330_000);
    fx1.set_power_row(7, 13, 1, 325_000, 325_000);
    fx1.set_power_row(8, 12, 100_000, 300_000, 325_000);
    fx1.set_power_row(9, 11, 1, 32_500, 32_500);
    let img1 = fx1.finalize("bw_disagree.rom");
    let (_, diags1) = resolve_power(&img1);
    assert_eq!(diags1.len(), 1);
    assert_eq!(diags1[0]["resolver"], "power");
    assert_eq!(diags1[0]["message"], "board policy maximum values disagree");

    // Undecoded power override profile table header
    let mut fx2 = BwFixture::new(0x2BB4, 2, 0x3D);
    fx2.set_power_row(2, 1, 1, 325_000, 325_000);
    fx2.set_power_row(7, 13, 1, 325_000, 325_000);
    fx2.set_power_row(8, 12, 100_000, 300_000, 325_000);
    fx2.set_power_row(9, 11, 1, 32_500, 32_500);
    fx2.blob[fx2.profiles_offset] = 0x99;
    let img2 = fx2.finalize("bw_bad_profiles.rom");
    let (_, diags2) = resolve_power(&img2);
    assert!(diags2
        .iter()
        .any(|d| d["resolver"] == "power" && d["message"] == "unsupported power override profile table"));
}
