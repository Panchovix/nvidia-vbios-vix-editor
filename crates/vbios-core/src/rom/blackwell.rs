//! Reviewed GB20x object-directory v3 VBIOS parser.
//!
//! Table interpretations retain their evidence gates without dump-size or filename gates.
//! The directory SHA-384 envelope at `metadata + 0x209` (and `legacy + 0x209` for the legacy
//! directory) remains an explicit supported layout constraint.

mod clocks_fans;
mod constants;
mod power;
mod repair;
mod types;
mod voltage;

pub use constants::*;
pub use repair::{BlackwellRepair, RepairOutcome};
pub use types::*;

use crate::errors::{FormatError, FormatResult};
use crate::rom::image::{extract_bios_versions, sha256_hex, sha384_bytes};
use crate::rom::structure::{parse_bit, scan_images, BitToken, ImageEntry};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// Bounded slice helper matching Python `blackwell.unpack` error formatting.
pub(crate) fn unpack_slice(blob: &[u8], at: usize, size: usize) -> FormatResult<&[u8]> {
    let end = at
        .checked_add(size)
        .ok_or_else(|| FormatError::new(format!("read outside ROM: {at:#x}, {size} bytes")))?;
    if end > blob.len() {
        return Err(FormatError::new(format!("read outside ROM: {at:#x}, {size} bytes")));
    }
    Ok(&blob[at..end])
}

pub(crate) fn unpack_u16(blob: &[u8], at: usize) -> FormatResult<u16> {
    let s = unpack_slice(blob, at, 2)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

pub(crate) fn unpack_i16(blob: &[u8], at: usize) -> FormatResult<i16> {
    let s = unpack_slice(blob, at, 2)?;
    Ok(i16::from_le_bytes([s[0], s[1]]))
}

pub(crate) fn unpack_u32(blob: &[u8], at: usize) -> FormatResult<u32> {
    let s = unpack_slice(blob, at, 4)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub(crate) fn unpack_i32(blob: &[u8], at: usize) -> FormatResult<i32> {
    let s = unpack_slice(blob, at, 4)?;
    Ok(i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub(crate) fn unpack_f32(blob: &[u8], at: usize) -> FormatResult<f32> {
    let s = unpack_slice(blob, at, 4)?;
    Ok(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Finds every overlapping occurrence of `needle` in `blob[start..end]`.
pub fn positions(blob: &[u8], needle: &[u8], start: usize, end: Option<usize>) -> Vec<usize> {
    let limit = end.unwrap_or(blob.len()).min(blob.len());
    if needle.is_empty() || start >= limit || needle.len() > limit - start {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut cursor = start;
    while cursor + needle.len() <= limit {
        if let Some(rel) = blob[cursor..limit].windows(needle.len()).position(|w| w == needle) {
            let at = cursor + rel;
            found.push(at);
            cursor = at + 1;
        } else {
            break;
        }
    }
    found
}

/// Parsed structural fields of a [`BlackwellRom`], accessible directly via [`std::ops::Deref`].
#[derive(Debug)]
pub struct BlackwellData {
    pub(crate) blob: Arc<[u8]>,
    pub(crate) name: String,
    pub pci_images: Vec<ImageEntry>,
    pub legacy: ImageEntry,
    pub efi: ImageEntry,
    pub meta: ImageEntry,
    pub extended_images: Vec<ImageEntry>,
    pub image_regions: Vec<(usize, usize)>,
    pub directory: ObjectDirectory,
    pub objects: Vec<ObjectEntry>,
    pub legacy_directory: Option<ObjectDirectory>,
    pub legacy_objects: Vec<ObjectEntry>,
    pub tokens: BTreeMap<char, BitToken>,
    integrity_cache: OnceLock<IntegrityReport>,
    pub(crate) hook_cache: OnceLock<FormatResult<RuntimeHooksReport>>,
}

/// Parser for Blackwell GB20x object-directory v3 VBIOS images.
#[derive(Debug, Clone)]
pub struct BlackwellRom {
    inner: Arc<BlackwellData>,
}

impl std::ops::Deref for BlackwellRom {
    type Target = BlackwellData;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl BlackwellRom {
    /// Parses a Blackwell GB20x VBIOS image from immutable bytes.
    pub fn parse(blob: impl Into<Arc<[u8]>>, name: impl Into<String>) -> FormatResult<Self> {
        let blob: Arc<[u8]> = blob.into();
        let name = name.into();
        let scanned = scan_images(&blob);
        let pci_images = scanned.pci;

        let legacy_matches: Vec<&ImageEntry> = pci_images
            .iter()
            .filter(|p| p.image_type == 0 && p.vendor == 0x10DE)
            .collect();
        if legacy_matches.len() != 1 {
            return Err(FormatError::new("expected one NVIDIA legacy PCI image"));
        }
        let legacy = legacy_matches[0].clone();

        let efi_matches: Vec<&ImageEntry> = pci_images
            .iter()
            .filter(|p| p.start == legacy.end && p.image_type == 3)
            .collect();
        if efi_matches.len() != 1 {
            return Err(FormatError::new(
                "expected an EFI image immediately after the legacy image",
            ));
        }
        let efi = efi_matches[0].clone();

        if !matches!((efi.vendor, efi.device), (0, 0) | (0x10DE, 0))
            && !(efi.vendor == 0x10DE && efi.device == legacy.device)
        {
            return Err(FormatError::new("EFI PCI identity disagrees with the legacy image"));
        }

        let meta_matches: Vec<&ImageEntry> = pci_images
            .iter()
            .filter(|p| p.start == efi.end && p.image_type == 0xE0)
            .collect();
        if meta_matches.len() != 1 {
            return Err(FormatError::new("expected the signed data image after EFI"));
        }
        let meta = meta_matches[0].clone();

        if meta.vendor != 0x10DE || (meta.device & 0xFF80) != (legacy.device & 0xFF80) {
            return Err(FormatError::new(
                "metadata chip identity disagrees with the legacy image",
            ));
        }

        let extended_images: Vec<ImageEntry> = scanned
            .extended
            .into_iter()
            .filter(|p| p.start == meta.end && p.image_type == 0xE0)
            .collect();
        if extended_images.len() != 1 || extended_images[0].vendor != 0x10DE {
            return Err(FormatError::new(
                "expected one bounded NPDS data image after signed metadata",
            ));
        }
        if !extended_images[0].last || extended_images[0].device != meta.device {
            return Err(FormatError::new("NPDS identity or last-image flag is inconsistent"));
        }

        let image_regions = vec![
            (meta.start, meta.end),
            (extended_images[0].start, extended_images[0].end),
        ];

        let (directory, objects) = parse_main_directory(&blob, &legacy, &meta, image_regions[1].1)?;
        let (legacy_directory, legacy_objects) = parse_legacy_directory(&blob, &legacy)?;
        let tokens = parse_bit(&blob, &legacy)?;

        Ok(Self {
            inner: Arc::new(BlackwellData {
                blob,
                name,
                pci_images,
                legacy,
                efi,
                meta,
                extended_images,
                image_regions,
                directory,
                objects,
                legacy_directory,
                legacy_objects,
                tokens,
                integrity_cache: OnceLock::new(),
                hook_cache: OnceLock::new(),
            }),
        })
    }

    /// Raw image bytes.
    pub fn blob(&self) -> &[u8] {
        &self.blob
    }

    /// Shared immutable handle to the underlying image bytes.
    pub fn arc_blob(&self) -> Arc<[u8]> {
        Arc::clone(&self.blob)
    }

    /// Display name of the source image.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Hash and digest check of the legacy object directory, or `None` when not recognized.
    pub fn legacy_integrity(&self) -> Option<LegacyDirectoryIntegrity> {
        let d = self.legacy_directory?;
        let b = &self.blob;
        let bad_object_ids = self
            .legacy_objects
            .iter()
            .filter(|o| sha384_bytes(&b[o.data..o.data + o.size]) != b[o.hash_offset..o.hash_offset + 48])
            .map(|o| o.id)
            .collect();
        let directory_sha384_valid =
            sha384_bytes(&b[d.header..d.data_base]) == b[d.digest_offset..d.digest_offset + 48];
        Some(LegacyDirectoryIntegrity {
            object_count: self.legacy_objects.len(),
            bad_object_ids,
            directory_sha384_valid,
        })
    }

    /// Returns `true` when the legacy directory is recognized and every hash and digest match.
    pub fn legacy_valid(&self) -> bool {
        self.legacy_integrity()
            .is_some_and(|r| r.bad_object_ids.is_empty() && r.directory_sha384_valid)
    }

    /// Returns the smallest legacy object holding `at..at+size`; every intersecting legacy object
    /// must hold the range whole.
    pub fn legacy_owner(&self, at: usize, size: usize) -> FormatResult<&ObjectEntry> {
        if !self.legacy_valid() {
            return Err(FormatError::new(
                "no valid legacy object directory owns legacy-image bytes",
            ));
        }
        let end = at
            .checked_add(size)
            .ok_or_else(|| FormatError::new(format!("expected legacy objects holding {at:#x}+{size}")))?;
        let touched: Vec<&ObjectEntry> = self
            .legacy_objects
            .iter()
            .filter(|o| o.data < end && at < o.data + o.size)
            .collect();
        if touched.is_empty() || touched.iter().any(|o| !(o.data <= at && end <= o.data + o.size)) {
            return Err(FormatError::new(format!(
                "expected legacy objects holding {at:#x}+{size}"
            )));
        }
        Ok(touched.into_iter().min_by_key(|o| o.size).unwrap())
    }

    /// Returns the hashed object an edit of `at..at+size` changes.
    /// Inside the legacy image, only the rail table is editable.
    pub fn write_owner(&self, at: usize, size: usize) -> FormatResult<&ObjectEntry> {
        if self.legacy.start <= at && at < self.legacy.end {
            let (rail, length) = self.rail_table()?;
            if at
                .checked_add(size)
                .is_none_or(|end| !(rail <= at && end <= rail + length))
            {
                return Err(FormatError::new("legacy-image edits are limited to the rail table"));
            }
            return self.legacy_owner(at, size);
        }
        self.object_for(at, size)
    }

    /// Resolves a u32 virtual BIOS pointer stored at `byte_offset` inside BIT `token`.
    pub fn pointer(&self, token: char, byte_offset: usize) -> FormatResult<usize> {
        let Some(t) = self.tokens.get(&token) else {
            return Err(FormatError::new(format!("BIT token '{token}' is absent")));
        };
        if matches!(token, 'P' | 'C') && t.version != 2 {
            return Err(FormatError::new("unsupported BIT pointer-token version"));
        }
        if byte_offset.checked_add(4).is_none_or(|end| end > t.size) {
            return Err(FormatError::new("BIT pointer is outside token"));
        }
        let ptr = unpack_u32(&self.blob, t.data + byte_offset)? as usize;
        if ptr == 0 {
            return Err(FormatError::new("requested table is absent"));
        }
        let mut at = self
            .legacy
            .start
            .checked_add(ptr)
            .ok_or_else(|| FormatError::new("table pointer is outside BIOS data"))?;
        if ptr >= self.legacy.size {
            at = at
                .checked_add(self.efi.size)
                .ok_or_else(|| FormatError::new("table pointer is outside BIOS data"))?;
        }
        if at < self.legacy.start || at.checked_add(16).is_none_or(|e| e > self.image_regions[1].1) {
            return Err(FormatError::new("table pointer is outside BIOS data"));
        }
        Ok(at)
    }

    /// Resolves [`Self::pointer`], returning `Ok(None)` when the token is absent, too short, or
    /// holds a zero pointer.
    pub fn optional_pointer(&self, token: char, byte_offset: usize) -> FormatResult<Option<usize>> {
        let Some(entry) = self.tokens.get(&token) else {
            return Ok(None);
        };
        if byte_offset.checked_add(4).is_none_or(|end| end > entry.size) {
            return Ok(None);
        }
        if unpack_u32(&self.blob, entry.data + byte_offset)? == 0 {
            return Ok(None);
        }
        self.pointer(token, byte_offset).map(Some)
    }

    /// Returns the unique main-directory object covering `at..at+size`.
    pub fn object_for(&self, at: usize, size: usize) -> FormatResult<&ObjectEntry> {
        let end = at
            .checked_add(size)
            .ok_or_else(|| FormatError::new(format!("expected one object for {at:#x}+{size}")))?;
        let owners: Vec<&ObjectEntry> = self
            .objects
            .iter()
            .filter(|o| o.data <= at && end <= o.data + o.size)
            .collect();
        if owners.len() != 1 {
            return Err(FormatError::new(format!("expected one object for {at:#x}+{size}")));
        }
        Ok(owners[0])
    }

    /// Alias for [`Self::object_for`] matching `TableRom::owner` naming ergonomics.
    pub fn owner(&self, at: usize, size: usize) -> FormatResult<&ObjectEntry> {
        self.object_for(at, size)
    }

    /// Typed format-level integrity report, cached per immutable ROM instance.
    pub fn integrity_report(&self) -> IntegrityReport {
        self.integrity_cache
            .get_or_init(|| self.compute_integrity_report())
            .clone()
    }

    /// Format-level integrity report as JSON [`Value`], matching Python `BlackwellRom.integrity()`.
    pub fn integrity(&self) -> Value {
        serde_json::to_value(self.integrity_report()).expect("IntegrityReport serialization cannot fail")
    }

    fn compute_integrity_report(&self) -> IntegrityReport {
        let b = &self.blob;
        let d = self.directory;
        let bad_object_ids: Vec<u32> = self
            .objects
            .iter()
            .filter(|o| sha384_bytes(&b[o.data..o.data + o.size]) != b[o.hash_offset..o.hash_offset + 48])
            .map(|o| o.id)
            .collect();
        let directory_sha384_valid =
            sha384_bytes(&b[d.header..d.data_base]) == b[d.digest_offset..d.digest_offset + 48];
        let image_checksums: Vec<u8> = self
            .image_regions
            .iter()
            .map(|&(start, end)| b[start..end].iter().fold(0u8, |acc, &x| acc.wrapping_add(x)))
            .collect();
        let pci_image_checksums: Vec<PciImageChecksum> = self
            .pci_images
            .iter()
            .map(|p| PciImageChecksum {
                start: p.start,
                checksum: b[p.start..p.end].iter().fold(0u8, |acc, &x| acc.wrapping_add(x)),
            })
            .collect();
        let legacy_directory = self.legacy_integrity();
        let valid = bad_object_ids.is_empty()
            && directory_sha384_valid
            && image_checksums == [0, 0]
            && pci_image_checksums.iter().all(|p| p.checksum == 0);
        IntegrityReport {
            object_count: self.objects.len(),
            bad_object_ids,
            directory_sha384_valid,
            image_checksums,
            pci_image_checksums,
            legacy_directory,
            valid,
            cryptographic_signature: "not verified".to_string(),
        }
    }

    /// Full standalone inspection report matching Python `BlackwellRom.report()`.
    pub fn report(&self) -> FormatResult<Value> {
        let power = self.power_rows()?;
        let versions = extract_bios_versions(&self.blob);
        let matching_indices: Vec<usize> = self.matching_power_profiles()?.into_iter().map(|p| p.index).collect();
        Ok(json!({
            "file": self.name,
            "size": self.blob.len(),
            "sha256": sha256_hex(&self.blob),
            "versions": versions,
            "pci_device": format!("10de:{:04x}", self.legacy.device),
            "integrity": self.integrity(),
            "directory": self.directory,
            "clock_ranges": self.clock_ranges()?,
            "power_policy_rows": power,
            "power_override_profiles": self.power_profiles()?,
            "profiles_matching_base_bounds": matching_indices,
            "board_budget_candidate_watts": {
                "minimum": (power[8].minimum_raw as f64) / 1000.0,
                "default": (power[8].default_raw as f64) / 1000.0,
                "maximum": (power[8].maximum_raw as f64) / 1000.0,
            },
            "rail_equation_limits": self.rail_limits()?,
            "interpretation": "Rail v0x30 field names and board row 8 are static inferences cross-checked with the supplied images; no runtime validation.",
        }))
    }
}

fn parse_main_directory(
    blob: &[u8],
    legacy: &ImageEntry,
    meta: &ImageEntry,
    data_limit: usize,
) -> FormatResult<(ObjectDirectory, Vec<ObjectEntry>)> {
    let meta_pcir = meta
        .pcir
        .ok_or_else(|| FormatError::new("expected the signed data image after EFI"))?;
    let marker: [u8; 8] = [3, 0, 0, 0, 16, 0, 0, 0];
    let mut candidates = Vec::new();
    for at in positions(blob, &marker, meta.start, Some(meta_pcir)) {
        let header_size = unpack_u32(blob, at + 4)? as usize;
        let count = unpack_u32(blob, at + 8)? as usize;
        let device = unpack_u32(blob, at + 12)?;
        if !(2..=1024).contains(&count) || device != legacy.device as u32 {
            continue;
        }
        let Some(base) = at
            .checked_add(header_size)
            .and_then(|v| v.checked_add(count.checked_mul(60)?))
        else {
            continue;
        };
        if !(at < base && base <= meta_pcir) {
            continue;
        }
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let header = at + header_size + index * 60;
            let oid = unpack_u32(blob, header)?;
            let offset = unpack_u32(blob, header + 4)? as usize;
            let size = unpack_u32(blob, header + 8)? as usize;
            let Some(data) = base.checked_add(offset) else {
                break;
            };
            let Some(end) = data.checked_add(size) else {
                break;
            };
            if size == 0 || data < base || end > data_limit {
                break;
            }
            entries.push(ObjectEntry {
                index,
                id: oid,
                header,
                data,
                size,
                hash_offset: header + 12,
            });
        }
        if entries.len() != count || entries[0].id != 0xFB || entries[1].id != 0xBE {
            continue;
        }
        if entries[1].data != meta_pcir {
            continue;
        }
        candidates.push((
            ObjectDirectory {
                header: at,
                header_size,
                count,
                data_base: base,
                digest_offset: meta.start + 0x209,
            },
            entries,
        ));
    }

    if candidates.len() != 1 {
        return Err(FormatError::new(format!(
            "expected one object directory, found {}",
            candidates.len()
        )));
    }
    let (directory, entries) = candidates.pop().unwrap();
    if directory.digest_offset + 48 > directory.header {
        return Err(FormatError::new("object directory digest overlaps directory"));
    }
    let unique_ids: BTreeSet<u32> = entries.iter().map(|o| o.id).collect();
    if unique_ids.len() != entries.len() {
        return Err(FormatError::new("duplicate object IDs"));
    }
    Ok((directory, entries))
}

fn parse_legacy_directory(
    blob: &[u8],
    legacy: &ImageEntry,
) -> FormatResult<(Option<ObjectDirectory>, Vec<ObjectEntry>)> {
    let Some(legacy_pcir) = legacy.pcir else {
        return Ok((None, Vec::new()));
    };
    let marker: [u8; 8] = [3, 0, 0, 0, 16, 0, 0, 0];
    let mut candidates = Vec::new();
    for at in positions(blob, &marker, legacy.start, Some(legacy_pcir)) {
        let header_size = unpack_u32(blob, at + 4)? as usize;
        let count = unpack_u32(blob, at + 8)? as usize;
        let device = unpack_u32(blob, at + 12)?;
        let Some(base) = at
            .checked_add(header_size)
            .and_then(|v| v.checked_add(count.checked_mul(60)?))
        else {
            continue;
        };
        if !(2..=1024).contains(&count) || device != legacy.device as u32 || !(at < base && base <= legacy_pcir) {
            continue;
        }
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let header = at + header_size + index * 60;
            let oid = unpack_u32(blob, header)?;
            let offset = unpack_u32(blob, header + 4)? as usize;
            let size = unpack_u32(blob, header + 8)? as usize;
            let Some(data) = base.checked_add(offset) else {
                break;
            };
            let Some(end) = data.checked_add(size) else {
                break;
            };
            if size == 0 || end > legacy.end {
                break;
            }
            entries.push(ObjectEntry {
                index,
                id: oid,
                header,
                data,
                size,
                hash_offset: header + 12,
            });
        }
        if entries.len() != count || entries[0].id != 0xFA || entries[1].id != 0xBD {
            continue;
        }
        if entries[1].data != legacy_pcir {
            continue;
        }
        let unique_ids: BTreeSet<u32> = entries.iter().map(|o| o.id).collect();
        if unique_ids.len() != count {
            continue;
        }
        candidates.push((
            ObjectDirectory {
                header: at,
                header_size,
                count,
                data_base: base,
                digest_offset: legacy.start + 0x209,
            },
            entries,
        ));
    }
    if candidates.len() != 1 || candidates[0].0.digest_offset + 48 > candidates[0].0.header {
        return Ok((None, Vec::new()));
    }
    let (dir, objs) = candidates.pop().unwrap();
    Ok((Some(dir), objs))
}
