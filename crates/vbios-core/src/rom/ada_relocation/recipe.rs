//! Pure Ada relocation recipe: plan, render, and byte-accounted verification.
//!
//! Layout facts reach [`plan_for`], [`render`], and [`verify_payload`] through [`LayoutPins`].
//! [`reviewed_pins`] returns the reviewed constants (`ada-relocated-v1`). [`derive_pins`]
//! derives the same layout facts from an arbitrary Ada primary bank (`ada-relocated-v2`),
//! reclaiming the unused `FWSEC_DBG` (0x45) falcon ucode slot for `R_TAIL` when `R_TAIL`
//! does not fit in the legacy zero area (as on Ada laptop images).

use crate::rom::image::{hex_encode, sha256_hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Schema identifier for the Ada relocation candidate recipe.
pub const SCHEMA: &str = "nvidia-vbios-ada-relocation-candidate/v1";
/// Expected full archive byte length for reviewed Ada dual-bank dumps.
pub const ARCHIVE_SIZE: usize = 2_048_000;
/// Expected primary bank byte length for reviewed Ada dumps.
pub const BANK_SIZE: usize = 0xE0000;
/// Default legacy image start offset inside the primary bank.
pub const LEGACY_START: usize = 0x9400;
/// Audited AD10x/GA10x GSP override fresh-image capacity (512 KiB).
pub const RECEIVER_LIMIT: usize = 0x80000;
/// Reviewed AD107 PCI ID (`10de:28b0`) in little-endian config dword order.
pub const PCI_ID: u32 = 0x28B0_10DE;
/// VFE 3x equation entry width in bytes.
pub const VFE_ENTRY_SIZE: usize = 0x19;
/// Trailing `0xFF` padding bytes copied after `R_TAIL` when available.
pub const TAIL_PAD_COPY: usize = 0x40;

/// Reviewed source image chain types with EFI: legacy, EFI, two NPDS images.
pub const CHAIN_TYPES: [u8; 4] = [0x00, 0x03, 0xE0, 0xE0];
/// Reviewed source image chain types without EFI: legacy, two NPDS images.
pub const CHAIN_TYPES_NO_EFI: [u8; 3] = [0x00, 0xE0, 0xE0];

/// Reviewed `R_LOW` logical byte range.
pub const REVIEWED_R_LOW: (usize, usize) = (0x78B8F, 0x7A40C);
/// Reviewed `VFE` logical byte range.
pub const REVIEWED_VFE: (usize, usize) = (0x7A40C, 0x81258);
/// Reviewed `R_TAIL` logical byte range.
pub const REVIEWED_R_TAIL: (usize, usize) = (0x81258, 0x8505B);
/// Reviewed zero-filled area between legacy x86 code blocks.
pub const REVIEWED_ZERO_AREA: (usize, usize) = (0x829D, 0xF114);
/// Reviewed BIT `M` zero-table targets inside the legacy zero area.
pub const REVIEWED_RESERVED_ZERO_TABLES: (usize, usize) = (0x829D, 0x82A9);

/// Reviewed destination start for `R_LOW` inside the legacy zero area.
pub const DEST_LOW: usize = 0x9980;
/// Reviewed destination start for `R_TAIL` inside the legacy zero area.
pub const DEST_TAIL: usize = 0xB200;
/// Minimum distance kept between moved tables and the following x86 code block.
pub const DEST_END_MARGIN: usize = 0x80;
/// Free gap retained between the last BIT `M` zero table and `DEST_LOW`.
pub const DEST_GAP: usize = DEST_LOW - REVIEWED_RESERVED_ZERO_TABLES.1;
/// Alignment applied when deriving `DEST_TAIL` after `R_LOW`.
pub const DEST_ALIGN: usize = 0x100;
/// BIT `P` pointer offset set on Ada laptop images and zero on desktop images.
pub const LAPTOP_TABLE: usize = 0xC8;

/// Falcon ucode app ID for `FWSEC_DBG` (debug-fused build, reclaimed when needed).
pub const FWSEC_DBG: u8 = 0x45;
/// Falcon ucode app ID for `FWSEC_PROD` (production build, kept byte-identical).
pub const FWSEC_PROD: u8 = 0x85;
/// Falcon ucode app ID for `FWSEC_APP` (`FIRMWARE_SEC_LIC`, refused when present).
pub const FWSEC_APP: u8 = 0x05;
/// Reviewed falcon ucode table layout `(version, header_size, entry_size)`.
pub const FALCON_TABLE_LAYOUT: (u8, u8, u8) = (1, 6, 6);
/// Maximum accepted falcon ucode table entry count.
pub const FALCON_MAX_ENTRIES: usize = 64;
/// Fixed-size prefix of a v3 falcon ucode descriptor before signatures.
pub const FALCON_V3_FIXED: usize = 0x2C;

const BIT_SIGNATURE: &[u8; 6] = b"\xFF\xB8BIT\x00";

/// Specification of 32-bit pointer offsets within one BIT token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerOffsets {
    /// Every 4-byte aligned offset starting at 0 while `off + 4 <= size`.
    All,
    /// Every 4-byte stride starting at 5 while `off + 4 <= size`.
    From5,
    /// Explicit byte offsets within the token.
    Explicit(&'static [usize]),
}

/// Reviewed BIT pointer-field specification for one token ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerFieldSpec {
    pub token: char,
    pub offsets: PointerOffsets,
    pub version: u8,
    pub size: usize,
}

/// Reviewed BIT pointer fields (`P`, `C`, `M`, `p`, `i`).
pub const POINTER_FIELDS: &[PointerFieldSpec] = &[
    PointerFieldSpec {
        token: 'P',
        offsets: PointerOffsets::All,
        version: 2,
        size: 252,
    },
    PointerFieldSpec {
        token: 'C',
        offsets: PointerOffsets::All,
        version: 2,
        size: 44,
    },
    PointerFieldSpec {
        token: 'M',
        offsets: PointerOffsets::From5,
        version: 2,
        size: 41,
    },
    PointerFieldSpec {
        token: 'p',
        offsets: PointerOffsets::Explicit(&[0]),
        version: 2,
        size: 4,
    },
    PointerFieldSpec {
        token: 'i',
        offsets: PointerOffsets::Explicit(&[0x60, 0x6A]),
        version: 2,
        size: 110,
    },
];

/// Pinned reviewed primary bank metadata for `ada-relocated-v1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReviewedInput {
    pub bank_sha256: &'static str,
    pub label: &'static str,
    pub scan_digest: &'static str,
    pub tgp_expected: u32,
    pub rel_expected: f64,
}

/// Exact reviewed primary banks for `ada-relocated-v1`.
pub const REVIEWED_INPUTS: &[ReviewedInput] = &[
    ReviewedInput {
        bank_sha256: "aaf1abb66575d9e36fdf7955d5d86c9b0cf54e3e78dd0d419e0816411c2cb627",
        label: "persistent-v1 bank: TGP max 100 W, NVVDD REL 1.100 V",
        scan_digest: "3ef887a93a98bb36236ff8ff130acb6eecb674752fb0c7f4c773672c0cb17414",
        tgp_expected: 100_000,
        rel_expected: 1_100_000.0,
    },
    ReviewedInput {
        bank_sha256: "fb20a772e21b292b4714f9c395af68c66c8d374c9a373141c9cb435a1c43a4e1",
        label: "clock-ranges-v2 bank: GPC max +1500, memory min -5000 MHz; booted on hardware",
        scan_digest: "3ef887a93a98bb36236ff8ff130acb6eecb674752fb0c7f4c773672c0cb17414",
        tgp_expected: 100_000,
        rel_expected: 1_100_000.0,
    },
];

/// Recipe failure hierarchy mirroring Python's `RelocationError`, `DoesNotFit`, and `LaptopDoesNotFit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelocationError {
    /// General structural or verification failure.
    Error(String),
    /// The tables that must move do not fit the free legacy area or the GSP receiver.
    DoesNotFit(String),
    /// `DoesNotFit` on an Ada laptop image when neither the zero area nor `FWSEC_DBG` can take `R_TAIL`.
    LaptopDoesNotFit(String),
}

impl RelocationError {
    pub fn new(message: impl Into<String>) -> Self {
        Self::Error(message.into())
    }

    pub fn does_not_fit(message: impl Into<String>) -> Self {
        Self::DoesNotFit(message.into())
    }

    pub fn laptop_does_not_fit(message: impl Into<String>) -> Self {
        Self::LaptopDoesNotFit(message.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Error(m) | Self::DoesNotFit(m) | Self::LaptopDoesNotFit(m) => m,
        }
    }

    pub fn is_does_not_fit(&self) -> bool {
        matches!(self, Self::DoesNotFit(_) | Self::LaptopDoesNotFit(_))
    }

    pub fn is_laptop_does_not_fit(&self) -> bool {
        matches!(self, Self::LaptopDoesNotFit(_))
    }
}

impl fmt::Display for RelocationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for RelocationError {}

/// Result alias for pure relocation recipe steps.
pub type RelocationResult<T> = std::result::Result<T, RelocationError>;

#[inline]
pub(crate) fn read_u8(b: &[u8], at: usize) -> RelocationResult<u8> {
    b.get(at)
        .copied()
        .ok_or_else(|| RelocationError::new(format!("read outside image at {at:#x}")))
}

#[inline]
pub(crate) fn read_u16(b: &[u8], at: usize) -> RelocationResult<u16> {
    let end = at
        .checked_add(2)
        .ok_or_else(|| RelocationError::new(format!("read outside image at {at:#x}")))?;
    let slice = b
        .get(at..end)
        .ok_or_else(|| RelocationError::new(format!("read outside image at {at:#x}")))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
pub(crate) fn read_u32(b: &[u8], at: usize) -> RelocationResult<u32> {
    let end = at
        .checked_add(4)
        .ok_or_else(|| RelocationError::new(format!("read outside image at {at:#x}")))?;
    let slice = b
        .get(at..end)
        .ok_or_else(|| RelocationError::new(format!("read outside image at {at:#x}")))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
pub(crate) fn read_f32(b: &[u8], at: usize) -> RelocationResult<f32> {
    let end = at
        .checked_add(4)
        .ok_or_else(|| RelocationError::new(format!("read outside image at {at:#x}")))?;
    let slice = b
        .get(at..end)
        .ok_or_else(|| RelocationError::new(format!("read outside image at {at:#x}")))?;
    Ok(f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// One ROM image walked in host-loader order (`PCIR`/`NPDS` + optional `NPDE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainImage {
    pub start: usize,
    pub length: usize,
    #[serde(rename = "type")]
    pub image_type: u8,
    pub sig: u16,
    pub ds: usize,
    pub npde: Option<usize>,
    pub last: bool,
}

/// BIT token entry parsed in logical-view coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeBitToken {
    pub version: u8,
    pub size: usize,
    pub data: usize,
}

/// Logical `[start, end)` bounds of the three moved/shifted regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Regions {
    pub r_low: (usize, usize),
    pub vfe: (usize, usize),
    pub r_tail: (usize, usize),
}

/// One entry of the falcon ucode table (`BIT p`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FalconUcodeEntry {
    pub index: usize,
    pub at: usize,
    pub app: u8,
    pub target: u8,
    pub desc: usize,
    pub version: Option<u8>,
    pub desc_size: Option<usize>,
    pub stored: Option<usize>,
    pub footprint: Option<(usize, usize)>,
}

/// Parsed falcon ucode table (`BIT p`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FalconTable {
    pub at: usize,
    pub end: usize,
    pub entries: Vec<FalconUcodeEntry>,
}

/// Alternate destination area for `R_TAIL` when it does not fit in the legacy zero area.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TailArea {
    pub kind: String,
    pub slot: (usize, usize),
}

/// Verified `FWSEC_DBG` slot metadata used by planning, rendering, and verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FwsecDbgSlot {
    pub slot: (usize, usize),
    pub table: (usize, usize),
    pub entry_index: usize,
    pub entry: (usize, usize),
    pub prod: (usize, usize),
    pub prod_entry_index: usize,
    pub kept_footprints: Vec<(usize, usize)>,
    pub structure_starts: Vec<usize>,
    pub references_inside_ucode_area: usize,
    pub relative_structure_value_matches: usize,
    pub table_out: Option<(usize, usize)>,
    pub entry_out: Option<(usize, usize)>,
}

/// Layout pins passed to [`plan_for`], [`render`], and [`verify_payload`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutPins {
    pub label: String,
    pub general: bool,
    pub legacy_start: usize,
    pub pci_id: u32,
    pub regions: Regions,
    pub zero_area: (usize, usize),
    pub reserved_zero_tables: (usize, usize),
    pub dest_low: usize,
    pub dest_tail: usize,
    pub tail_pad: usize,
    pub scan_digest: Option<String>,
    pub probes: Option<(u32, f64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail_area: Option<TailArea>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fwsec_refusal: Option<String>,
}

/// Counts emitted by [`classify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanCounts {
    pub ucode_body: usize,
    pub mid_structure: usize,
}

/// One suspicious reference reported by [`classify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteValue {
    pub site: usize,
    pub value: usize,
}

/// Classified reference-scan summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceScan {
    pub counts: ScanCounts,
    pub total: usize,
    pub digest: String,
    pub ucode_area: [usize; 2],
    pub suspicious: Vec<SiteValue>,
    pub note: String,
    pub candidates: Vec<[usize; 2]>,
}

/// Evidence report emitted by [`general_checks`] for derived pins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneralChecksReport {
    pub expansion_relative_directory_entries: usize,
    pub destination_windows: Vec<[usize; 2]>,
}

/// Complete validated relocation plan derived by [`plan_for`].
#[derive(Debug, Clone)]
pub struct RelocationPlan {
    pub digest: String,
    pub label: String,
    pub pins: LayoutPins,
    pub tgp_expected: Option<u32>,
    pub rel_expected: Option<f64>,
    pub images: Vec<ChainImage>,
    pub view: Vec<u8>,
    pub bias: usize,
    pub legacy_length: usize,
    pub bit_at: usize,
    pub tokens: BTreeMap<char, RecipeBitToken>,
    pub sites: BTreeMap<usize, String>,
    pub regions: Regions,
    pub scan: ReferenceScan,
    pub general: Option<GeneralChecksReport>,
    pub tail_copy: (usize, usize),
    pub vfe_end: usize,
    pub last_logical: usize,
    pub new_end: usize,
    pub npds_length: usize,
    pub blocks: usize,
    pub ds: usize,
    pub npde: usize,
    pub updates: BTreeMap<usize, usize>,
    pub labels: BTreeMap<usize, String>,
    pub fwsec: Option<FwsecDbgSlot>,
    pub tail_destination: String,
}

/// Compact chain entry recorded inside verification proofs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofChainImage {
    #[serde(rename = "type")]
    pub image_type: u8,
    pub start: usize,
    pub length: usize,
    pub last: bool,
}

/// Proof details for a relocated `FWSEC_DBG` slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FwsecProof {
    pub slot: [usize; 2],
    pub slot_bytes: usize,
    pub tail_bytes: usize,
    pub spare_bytes: usize,
    pub zeroed_entry_index: usize,
    pub falcon_table: [usize; 2],
    pub fwsec_prod: [usize; 2],
    pub kept_ucodes: usize,
    pub structure_starts: Vec<usize>,
    pub references_inside_ucode_area: usize,
    pub relative_structure_value_matches: usize,
}

/// Complete verification proof returned by [`verify_payload`] and `ada_general::relocate`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyProof {
    pub chain: Vec<ProofChainImage>,
    pub byte_accounting: String,
    pub checksums_zero: bool,
    pub host_parser_skip: usize,
    pub bit_unique: bool,
    pub pointer_fields_checked: usize,
    pub pointer_fields_updated: usize,
    pub tgp_max_mw: Option<u32>,
    pub nvvdd_rel_max_uv: Option<f64>,
    pub gsp_bytes: usize,
    pub preexisting_signatures_tolerated: Vec<usize>,
    pub general: Option<GeneralChecksReport>,
    pub tail_destination: String,
    pub receiver_headroom: usize,
    pub fwsec_dbg_slot: Option<FwsecProof>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic_probes: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Follows `PCIR`/`NPDS` images and `NPDE` lengths/last flags like the host loader.
pub fn walk_chain(bank: &[u8], start: usize) -> RelocationResult<Vec<ChainImage>> {
    let mut images = Vec::new();
    let mut at = start;
    loop {
        if at.checked_add(0x1A).is_none_or(|e| e > bank.len()) {
            return Err(RelocationError::new(format!("image header outside bank at {at:#x}")));
        }
        let sig = read_u16(bank, at)?;
        if sig != 0xAA55 && sig != 0x4E56 {
            return Err(RelocationError::new(format!(
                "unexpected ROM signature {sig:#06x} at {at:#x}"
            )));
        }
        let ds = at
            .checked_add(read_u16(bank, at + 0x18)? as usize)
            .ok_or_else(|| RelocationError::new(format!("missing PCI data structure for image at {at:#x}")))?;
        let magic: &[u8; 4] = if sig == 0xAA55 { b"PCIR" } else { b"NPDS" };
        if bank.get(ds..ds.saturating_add(4)) != Some(magic.as_slice()) {
            return Err(RelocationError::new(format!(
                "missing PCI data structure for image at {at:#x}"
            )));
        }
        let mut blocks = read_u16(bank, ds + 0x10)? as usize;
        let mut last = (read_u8(bank, ds + 0x15)? & 0x80) != 0;
        let ds_len = read_u16(bank, ds + 0x0A)? as usize;
        let npde_cand = ds
            .checked_add(ds_len)
            .and_then(|v| v.checked_add(0xF))
            .map(|v| v & !0xF);
        let npde = match npde_cand {
            Some(off)
                if bank.get(off..off.saturating_add(4)) == Some(b"NPDE".as_slice())
                    && matches!(read_u16(bank, off + 4)?, 0x100 | 0x101) =>
            {
                blocks = read_u16(bank, off + 8)? as usize;
                if read_u16(bank, off + 6)? >= 0x0B {
                    last = (read_u8(bank, off + 0x0A)? & 0x80) != 0;
                }
                Some(off)
            }
            _ => None,
        };
        let length = blocks
            .checked_mul(512)
            .ok_or_else(|| RelocationError::new(format!("invalid image length at {at:#x}")))?;
        if blocks == 0 || at.checked_add(length).is_none_or(|e| e > bank.len()) {
            return Err(RelocationError::new(format!("invalid image length at {at:#x}")));
        }
        let image_type = read_u8(bank, ds + 0x14)?;
        images.push(ChainImage {
            start: at,
            length,
            image_type,
            sig,
            ds,
            npde,
            last,
        });
        at += length;
        if last {
            return Ok(images);
        }
    }
}

/// Builds the GSP logical table address space: legacy image followed by contiguous `E0` images, EFI skipped.
pub fn logical_view(bank: &[u8], images: &[ChainImage]) -> RelocationResult<(Vec<u8>, usize, usize)> {
    let legacy = images
        .first()
        .ok_or_else(|| RelocationError::new("chain does not start with the legacy image"))?;
    if legacy.image_type != 0 || legacy.sig != 0xAA55 {
        return Err(RelocationError::new("chain does not start with the legacy image"));
    }
    let ext: Vec<&ChainImage> = images[1..].iter().filter(|i| i.image_type == 0xE0).collect();
    if ext.is_empty() {
        return Err(RelocationError::new("no NVIDIA E0 expansion image"));
    }
    let bias = ext[0]
        .start
        .checked_sub(legacy.start)
        .and_then(|d| d.checked_sub(legacy.length))
        .ok_or_else(|| RelocationError::new("E0 images are not contiguous"))?;
    if ext.windows(2).any(|w| w[1].start != w[0].start + w[0].length) {
        return Err(RelocationError::new("E0 images are not contiguous"));
    }
    let legacy_end = legacy
        .start
        .checked_add(legacy.length)
        .ok_or_else(|| RelocationError::new("legacy image exceeds bank"))?;
    let ext_start = ext[0].start;
    let ext_last = ext.last().unwrap();
    let ext_end = ext_last
        .start
        .checked_add(ext_last.length)
        .ok_or_else(|| RelocationError::new("E0 image exceeds bank"))?;
    let legacy_slice = bank
        .get(legacy.start..legacy_end)
        .ok_or_else(|| RelocationError::new("legacy image exceeds bank"))?;
    let ext_slice = bank
        .get(ext_start..ext_end)
        .ok_or_else(|| RelocationError::new("E0 image exceeds bank"))?;
    let mut view = Vec::with_capacity(legacy_slice.len() + ext_slice.len());
    view.extend_from_slice(legacy_slice);
    view.extend_from_slice(ext_slice);
    Ok((view, bias, legacy.length))
}

/// Walks a source chain and restricts it to legacy + optional EFI + two NPDS images.
pub fn source_chain(bank: &[u8], legacy_start: usize) -> RelocationResult<Vec<ChainImage>> {
    let images = walk_chain(bank, legacy_start)?;
    let types: Vec<u8> = images.iter().map(|i| i.image_type).collect();
    if types != CHAIN_TYPES && types != CHAIN_TYPES_NO_EFI {
        return Err(RelocationError::new(
            "chain is not legacy + EFI + two NPDS images (or legacy + two NPDS images)",
        ));
    }
    Ok(images)
}

/// Returns `(logical_start, image)` for every non-EFI image in `images`.
pub fn logical_images(images: &[ChainImage]) -> Vec<(usize, ChainImage)> {
    let mut out = Vec::new();
    let mut at = 0usize;
    for &image in images {
        if image.image_type != 3 {
            out.push((at, image));
            at += image.length;
        }
    }
    out
}

/// Returns logical `[body_start, checksum_byte)` for one image in the logical view.
pub fn image_body(view: &[u8], image: &ChainImage, logical_start: usize) -> RelocationResult<(usize, usize)> {
    let ds = image
        .ds
        .checked_sub(image.start)
        .and_then(|d| d.checked_add(logical_start))
        .ok_or_else(|| RelocationError::new("image header offset underflow"))?;
    let ds_len = read_u16(view, ds + 0x0A)? as usize;
    let mut body = (logical_start + 0x1A).max(ds + ds_len.max(0x18));
    if let Some(npde_phys) = image.npde {
        let npde = npde_phys
            .checked_sub(image.start)
            .and_then(|d| d.checked_add(logical_start))
            .ok_or_else(|| RelocationError::new("NPDE offset underflow"))?;
        let npde_len = read_u16(view, npde + 6)? as usize;
        body = body.max(npde + npde_len.max(0x0B));
    }
    let end = logical_start
        .checked_add(image.length)
        .and_then(|v| v.checked_sub(1))
        .ok_or_else(|| RelocationError::new("image body end underflow"))?;
    Ok((body, end))
}

/// Parses the falcon ucode table (`BIT p`) and the descriptor footprint of every used entry.
pub fn falcon_ucodes(view: &[u8], tokens: &BTreeMap<char, RecipeBitToken>) -> RelocationResult<FalconTable> {
    let p_token = tokens
        .get(&'p')
        .ok_or_else(|| RelocationError::new("BIT token p is absent"))?;
    let falcon = read_u32(view, p_token.data)? as usize;
    if falcon == 0 || falcon.checked_add(6).is_none_or(|e| e > view.len()) {
        return Err(RelocationError::new(
            "BIT p does not point at a falcon ucode table inside the image",
        ));
    }
    let version = view[falcon];
    let hs = view[falcon + 1];
    let es = view[falcon + 2];
    let count = view[falcon + 3] as usize;
    if (version, hs, es) != FALCON_TABLE_LAYOUT || count == 0 || count > FALCON_MAX_ENTRIES {
        return Err(RelocationError::new(
            "falcon ucode table header differs from the reviewed v1 6/6 layout",
        ));
    }
    let end = falcon + hs as usize + es as usize * count;
    if end.checked_add(1).is_none_or(|e| e > view.len()) {
        return Err(RelocationError::new("falcon ucode table runs past the image"));
    }
    let mut entries = Vec::with_capacity(count);
    for k in 0..count {
        let at = falcon + hs as usize + k * es as usize;
        let app = view[at];
        let target = view[at + 1];
        let desc = read_u32(view, at + 2)? as usize;
        let mut entry = FalconUcodeEntry {
            index: k,
            at,
            app,
            target,
            desc,
            version: None,
            desc_size: None,
            stored: None,
            footprint: None,
        };
        if desc != 0 {
            if desc.checked_add(8).is_none_or(|e| e > view.len()) {
                return Err(RelocationError::new(format!(
                    "falcon ucode {app:#x} descriptor at {desc:#x} lies outside the image"
                )));
            }
            let hdr = read_u32(view, desc)?;
            let (ver, desc_size, stored) = if (hdr & 1) != 0 {
                (
                    ((hdr >> 8) & 0xFF) as u8,
                    (hdr >> 16) as usize,
                    read_u32(view, desc + 4)? as usize,
                )
            } else {
                (1u8, 48usize, hdr as usize)
            };
            let fp_end = desc.checked_add(desc_size).and_then(|v| v.checked_add(stored));
            if desc_size == 0 || stored == 0 || fp_end.is_none_or(|e| e > view.len()) {
                return Err(RelocationError::new(format!(
                    "falcon ucode {app:#x} descriptor at {desc:#x} has invalid extents"
                )));
            }
            entry.version = Some(ver);
            entry.desc_size = Some(desc_size);
            entry.stored = Some(stored);
            entry.footprint = Some((desc, fp_end.unwrap()));
        }
        entries.push(entry);
    }
    Ok(FalconTable {
        at: falcon,
        end,
        entries,
    })
}

/// Validates and returns the `FWSEC_DBG` (0x45) falcon ucode footprint as a destination for `R_TAIL`.
pub fn fwsec_dbg_slot(
    view: &[u8],
    tokens: &BTreeMap<char, RecipeBitToken>,
    sites: &BTreeMap<usize, String>,
    regions: &Regions,
    images: &[ChainImage],
    legacy_length: usize,
    pointer_starts: &BTreeSet<usize>,
) -> RelocationResult<FwsecDbgSlot> {
    let table = falcon_ucodes(view, tokens)?;
    let used: Vec<&FalconUcodeEntry> = table.entries.iter().filter(|e| e.desc != 0).collect();
    if used.iter().any(|e| e.app == FWSEC_APP) {
        return Err(RelocationError::new(
            "the falcon table carries an FWSEC (0x05, FIRMWARE_SEC_LIC) ucode, which the driver also takes as its FWSEC ucode",
        ));
    }
    let dbg_list: Vec<&FalconUcodeEntry> = used.iter().copied().filter(|e| e.app == FWSEC_DBG).collect();
    let prod_list: Vec<&FalconUcodeEntry> = used.iter().copied().filter(|e| e.app == FWSEC_PROD).collect();
    if dbg_list.len() != 1 || prod_list.len() != 1 {
        return Err(RelocationError::new(
            "expected exactly one FWSEC_DBG and one FWSEC_PROD falcon ucode",
        ));
    }
    let dbg = dbg_list[0];
    let prod = prod_list[0];
    if dbg.version != Some(3)
        || prod.version != Some(3)
        || dbg.desc_size != prod.desc_size
        || dbg.stored != prod.stored
        || dbg.desc_size.unwrap_or(0) < FALCON_V3_FIXED
    {
        return Err(RelocationError::new(
            "FWSEC_DBG is not a same-size v3 twin of FWSEC_PROD",
        ));
    }
    if used.iter().filter(|e| e.desc == dbg.desc).count() != 1 {
        return Err(RelocationError::new(
            "another falcon ucode entry shares the FWSEC_DBG descriptor",
        ));
    }
    let mut spans: Vec<(usize, usize)> = used.iter().map(|e| e.footprint.unwrap()).collect();
    spans.sort_unstable();
    if spans.windows(2).any(|w| w[1].0 < w[0].1) {
        return Err(RelocationError::new("falcon ucode descriptors or bodies overlap"));
    }
    let slot = dbg.footprint.unwrap();
    let logical = logical_images(images);
    let (last_start, last) = logical
        .last()
        .ok_or_else(|| RelocationError::new("no logical images"))?;
    let body = image_body(view, last, *last_start)?;
    if !(body.0 <= slot.0 && slot.1 <= body.1.min(regions.r_low.0)) {
        return Err(RelocationError::new(
            "the FWSEC_DBG ucode is not inside the final NPDS image below the moved range",
        ));
    }
    if used.iter().any(|e| e.footprint.unwrap().1 > regions.r_low.0) {
        return Err(RelocationError::new("a falcon ucode reaches into the moved range"));
    }
    let inside = |t: usize| slot.0 <= t && t < slot.1;

    let mut touched = Vec::new();
    for &s in sites.keys() {
        if s.saturating_add(3) >= slot.0 && s < slot.1 {
            touched.push(format!("site {s:#x}"));
        }
    }
    for &t in pointer_starts {
        if inside(t) {
            touched.push(format!("target {t:#x}"));
        }
    }
    for t in tokens.values() {
        if inside(t.data) {
            touched.push(format!("token {:#x}", t.data));
        }
    }
    if table.at < slot.1 && slot.0 < table.end {
        touched.push("falcon table".to_string());
    }
    for e in &used {
        let fp = e.footprint.unwrap();
        if e.index != dbg.index && fp.0 < slot.1 && slot.0 < fp.1 {
            touched.push(format!("ucode {:#x}", e.app));
        }
    }
    if !touched.is_empty() {
        let sample = format_py_str_list(&touched[..touched.len().min(8)]);
        return Err(RelocationError::new(format!(
            "the FWSEC_DBG slot holds data that stays referenced: {sample}"
        )));
    }

    let stored = slot.0 + dbg.desc_size.unwrap();
    let dmem = stored + read_u32(view, dbg.desc + 0x14)? as usize;
    let iface = dmem + read_u32(view, dbg.desc + 0x0C)? as usize;
    let pkc = dmem + read_u32(view, dbg.desc + 0x08)? as usize;

    let mut starts_set = BTreeSet::new();
    starts_set.insert(slot.0);
    starts_set.insert(stored);
    let mut relative_set = BTreeSet::new();
    for t in [dmem, iface, pkc] {
        if inside(t) && !starts_set.contains(&t) {
            relative_set.insert(t);
        }
    }

    let starts_u64: Vec<u64> = starts_set.iter().map(|&v| v as u64).collect();
    let relative_u64: Vec<u64> = relative_set.iter().map(|&v| v as u64).collect();
    let legacy_u64 = legacy_length as u64;

    let mut refs = Vec::new();
    let mut inside_ucode = 0usize;
    let mut relative_hits = 0usize;
    let entry_desc = table.entries[dbg.index].at + 2;
    let scan_end = view.len().saturating_sub(3);
    for at in 0..scan_end {
        if at == entry_desc {
            continue;
        }
        let value = u32::from_le_bytes([view[at], view[at + 1], view[at + 2], view[at + 3]]) as u64;
        let exp = value + legacy_u64;
        if starts_u64.contains(&value) || starts_u64.contains(&exp) {
            if spans.iter().any(|&(a, b)| a <= at && at < b) {
                inside_ucode += 1;
            } else {
                refs.push(format!("{at:#x}={value:#x}"));
            }
        } else if relative_u64.contains(&value) || relative_u64.contains(&exp) {
            relative_hits += 1;
        }
    }
    if !refs.is_empty() {
        let sample = format_py_str_list(&refs[..refs.len().min(8)]);
        return Err(RelocationError::new(format!(
            "words outside the ucode area reference FWSEC_DBG structures: {sample}"
        )));
    }

    let mut kept_footprints: Vec<(usize, usize)> = used
        .iter()
        .filter(|e| e.index != dbg.index)
        .map(|e| e.footprint.unwrap())
        .collect();
    kept_footprints.sort_unstable();

    Ok(FwsecDbgSlot {
        slot,
        table: (table.at, table.end),
        entry_index: dbg.index,
        entry: (dbg.at, dbg.at + FALCON_TABLE_LAYOUT.2 as usize),
        prod: prod.footprint.unwrap(),
        prod_entry_index: prod.index,
        kept_footprints,
        structure_starts: starts_set.into_iter().collect(),
        references_inside_ucode_area: inside_ucode,
        relative_structure_value_matches: relative_hits,
        table_out: None,
        entry_out: None,
    })
}

/// Parses the unique BIT header inside `[0, legacy_length)` of a logical view.
pub fn parse_bit(view: &[u8], legacy_length: usize) -> RelocationResult<(usize, BTreeMap<char, RecipeBitToken>)> {
    let limit = legacy_length.min(view.len());
    let legacy = &view[..limit];
    let at = legacy
        .windows(BIT_SIGNATURE.len())
        .position(|w| w == BIT_SIGNATURE)
        .ok_or_else(|| RelocationError::new("expected exactly one BIT header in the legacy image"))?;
    if at + 1 < limit
        && legacy[at + 1..]
            .windows(BIT_SIGNATURE.len())
            .any(|w| w == BIT_SIGNATURE)
    {
        return Err(RelocationError::new(
            "expected exactly one BIT header in the legacy image",
        ));
    }
    let hs = read_u8(view, at + 8)? as usize;
    let ts = read_u8(view, at + 9)? as usize;
    let count = read_u8(view, at + 10)? as usize;
    let mut tokens = BTreeMap::new();
    for k in 0..count {
        let entry_at = at
            .checked_add(hs)
            .and_then(|v| v.checked_add(k.checked_mul(ts)?))
            .ok_or_else(|| RelocationError::new("BIT token entry outside image"))?;
        let tid = read_u8(view, entry_at)?;
        let version = read_u8(view, entry_at + 1)?;
        let size = read_u16(view, entry_at + 2)? as usize;
        let ptr = read_u16(view, entry_at + 4)? as usize;
        tokens.insert(
            tid as char,
            RecipeBitToken {
                version,
                size,
                data: ptr,
            },
        );
    }
    Ok((at, tokens))
}

/// Collects every reviewed 32-bit BIT pointer field offset and its `"{token}+{off:#x}"` label.
pub fn pointer_sites(tokens: &BTreeMap<char, RecipeBitToken>) -> RelocationResult<BTreeMap<usize, String>> {
    let mut sites = BTreeMap::new();
    for spec in POINTER_FIELDS {
        let Some(token) = tokens.get(&spec.token) else {
            return Err(RelocationError::new(format!(
                "BIT token {} differs from the reviewed layout",
                spec.token
            )));
        };
        if token.version != spec.version || token.size != spec.size {
            return Err(RelocationError::new(format!(
                "BIT token {} differs from the reviewed layout",
                spec.token
            )));
        }
        match spec.offsets {
            PointerOffsets::All => {
                let mut off = 0usize;
                while off + 4 <= spec.size {
                    sites.insert(token.data + off, format!("{}+{off:#x}", spec.token));
                    off += 4;
                }
            }
            PointerOffsets::From5 => {
                let mut off = 5usize;
                while off + 4 <= spec.size {
                    sites.insert(token.data + off, format!("{}+{off:#x}", spec.token));
                    off += 4;
                }
            }
            PointerOffsets::Explicit(list) => {
                for &off in list {
                    sites.insert(token.data + off, format!("{}+{off:#x}", spec.token));
                }
            }
        }
    }
    Ok(sites)
}

/// Re-derives `R_LOW`, `VFE`, and `R_TAIL` from table headers and BIT pointers.
pub fn derive_regions(
    view: &[u8],
    tokens: &BTreeMap<char, RecipeBitToken>,
    expected: Option<&Regions>,
) -> RelocationResult<Regions> {
    let p = tokens
        .get(&'P')
        .ok_or_else(|| RelocationError::new("BIT token P is absent"))?
        .data;
    let ptr = |off: usize| -> RelocationResult<usize> { Ok(read_u32(view, p + off)? as usize) };

    let rammap = ptr(0x04)?;
    let tweak = ptr(0x08)?;
    let vfe = ptr(0x20)?;
    let after_vfe = ptr(0x28)?;
    let before_vfe = ptr(0xE8)?;

    if read_u8(view, rammap)? != 0x11 {
        return Err(RelocationError::new("memory clock table version differs"));
    }
    let hdr = read_u8(view, rammap + 1)? as usize;
    let length = read_u8(view, rammap + 2)? as usize;
    let ssz = read_u8(view, rammap + 3)? as usize;
    let snr = read_u8(view, rammap + 4)? as usize;
    let cnt = read_u8(view, rammap + 5)? as usize;
    if rammap + hdr + cnt * (length + snr * ssz) != tweak {
        return Err(RelocationError::new(
            "memory clock table does not end at the memory tweak table",
        ));
    }

    let hs = read_u8(view, before_vfe + 1)? as usize;
    let es = read_u8(view, before_vfe + 2)? as usize;
    let bcnt = read_u8(view, before_vfe + 3)? as usize;
    if before_vfe + hs + es * bcnt != vfe {
        return Err(RelocationError::new(
            "the table before VFE does not end at the VFE table",
        ));
    }

    if read_u8(view, vfe)? != 0x30
        || read_u8(view, vfe + 2)? as usize != VFE_ENTRY_SIZE
        || read_u8(view, vfe + 4)? as usize != VFE_ENTRY_SIZE
    {
        return Err(RelocationError::new("VFE header differs from the reviewed 3x layout"));
    }
    let vfe_hdr = read_u8(view, vfe + 1)? as i64;
    if (after_vfe as i64 - vfe as i64 - vfe_hdr).rem_euclid(VFE_ENTRY_SIZE as i64) != 0 {
        return Err(RelocationError::new("VFE region is not a whole number of entries"));
    }

    let end = view
        .len()
        .checked_sub(1)
        .ok_or_else(|| RelocationError::new("logical view is empty"))?;
    let mut content_end = end;
    while content_end > 0 && view[content_end - 1] == 0xFF {
        content_end -= 1;
    }

    let regions = Regions {
        r_low: (tweak, vfe),
        vfe: (vfe, after_vfe),
        r_tail: (after_vfe, content_end),
    };
    if let Some(exp) = expected {
        if regions.r_low != exp.r_low {
            return Err(RelocationError::new(format!(
                "derived r_low {:?} differs from the reviewed layout",
                regions.r_low
            )));
        }
        if regions.vfe != exp.vfe {
            return Err(RelocationError::new(format!(
                "derived vfe {:?} differs from the reviewed layout",
                regions.vfe
            )));
        }
        if regions.r_tail != exp.r_tail {
            return Err(RelocationError::new(format!(
                "derived r_tail {:?} differs from the reviewed layout",
                regions.r_tail
            )));
        }
    }
    Ok(regions)
}

/// Scans every 32-bit little-endian value in `[lo, hi)` that is not a known BIT pointer field.
pub fn scan_references(view: &[u8], sites: &BTreeMap<usize, String>, lo: usize, hi: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let limit = view.len().saturating_sub(3);
    for at in 0..limit {
        let value = u32::from_le_bytes([view[at], view[at + 1], view[at + 2], view[at + 3]]) as usize;
        if lo <= value && value < hi && !sites.contains_key(&at) {
            found.push((at, value));
        }
    }
    found
}

/// Classifies non-pointer references in the moved range and computes the scan SHA-256 digest.
pub fn classify(
    view: &[u8],
    sites: &BTreeMap<usize, String>,
    tokens: &BTreeMap<char, RecipeBitToken>,
    found: &[(usize, usize)],
    regions: &Regions,
) -> RelocationResult<ReferenceScan> {
    let mut starts = BTreeSet::new();
    for &s in sites.keys() {
        let v = read_u32(view, s)? as usize;
        if v != 0 {
            starts.insert(v);
        }
    }
    let boundaries: BTreeSet<usize> = [
        regions.r_low.0,
        regions.r_low.1,
        regions.vfe.0,
        regions.vfe.1,
        regions.r_tail.0,
        regions.r_tail.1,
    ]
    .into_iter()
    .collect();

    let p_token = tokens
        .get(&'p')
        .ok_or_else(|| RelocationError::new("BIT token p is absent"))?;
    let falcon = read_u32(view, p_token.data)? as usize;
    let count = read_u8(view, falcon + 3)? as usize;
    let mut descriptors = Vec::with_capacity(count);
    for k in 0..count {
        descriptors.push(read_u32(view, falcon + 6 + k * 6 + 2)? as usize);
    }
    let ucode_lo = descriptors
        .iter()
        .copied()
        .filter(|&d| d != 0)
        .min()
        .ok_or_else(|| RelocationError::new("no nonzero falcon ucode descriptors"))?;
    let max_desc = descriptors
        .iter()
        .copied()
        .max()
        .ok_or_else(|| RelocationError::new("no falcon ucode descriptors"))?;
    let ucode_hi = starts
        .iter()
        .copied()
        .filter(|&s| s > max_desc)
        .min()
        .ok_or_else(|| RelocationError::new("no BIT pointer above falcon descriptors"))?;

    let mut suspicious = Vec::new();
    let mut counts = ScanCounts {
        ucode_body: 0,
        mid_structure: 0,
    };
    let mut hasher = Sha256::new();
    let mut candidates = Vec::with_capacity(found.len());
    for &(at, value) in found {
        if ucode_lo <= at && at < ucode_hi {
            counts.ucode_body += 1;
        } else if starts.contains(&value) || boundaries.contains(&value) {
            suspicious.push(SiteValue { site: at, value });
        } else {
            counts.mid_structure += 1;
        }
        hasher.update((at as u32).to_le_bytes());
        hasher.update((value as u32).to_le_bytes());
        candidates.push([at, value]);
    }
    let digest = hex_encode(hasher.finalize().as_ref());
    Ok(ReferenceScan {
        counts,
        total: found.len(),
        digest,
        ucode_area: [ucode_lo, ucode_hi],
        suspicious,
        note: "classified by location only; values inside structures were reviewed manually as data".to_string(),
        candidates,
    })
}

/// Maps one logical address through the `R_LOW`, `VFE`, and `R_TAIL` relocation rules.
pub fn relocate_address(value: usize, regions: &Regions, dest_low: usize, dest_tail: usize) -> usize {
    let (low0, low1) = regions.r_low;
    let (vfe0, vfe1) = regions.vfe;
    let (tail0, tail1) = regions.r_tail;
    if low0 <= value && value < low1 {
        value - low0 + dest_low
    } else if vfe0 <= value && value < vfe1 {
        value - vfe0 + low0
    } else if tail0 <= value && value < tail1 {
        value - tail0 + dest_tail
    } else {
        value
    }
}

/// Host loader legacy-image finder (`kgspVbiosOverrideFindLegacy`).
pub fn host_parser(image: &[u8], pci_id: u32) -> Option<usize> {
    let mut found = 0usize;
    let mut selected = None;
    let mut off = 0usize;
    while off + 0x200 <= image.len() {
        if image[off] != 0x55 || image[off + 1] != 0xAA {
            off += 0x200;
            continue;
        }
        let rel = u16::from_le_bytes([image[off + 0x18], image[off + 0x19]]) as usize;
        if rel > image.len() - off - 0x18 {
            off += 0x200;
            continue;
        }
        let pcir = off + rel;
        if &image[pcir..pcir + 4] != b"PCIR" || image[pcir + 0x14] != 0 {
            off += 0x200;
            continue;
        }
        let length = (u16::from_le_bytes([image[pcir + 0x10], image[pcir + 0x11]]) as usize) * 512;
        let dev_id = u32::from_le_bytes([image[pcir + 4], image[pcir + 5], image[pcir + 6], image[pcir + 7]]);
        if dev_id != pci_id || length == 0 || length > image.len() - off || rel > length || length - rel < 0x18 {
            return None;
        }
        found += 1;
        let sum = image[off..off + length].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        if sum != 0 || found != 1 {
            return None;
        }
        selected = Some(off);
        off += 0x200;
    }
    if found == 1 {
        selected
    } else {
        None
    }
}

/// Returns the pinned `REVIEWED` layout facts for one reviewed `ada-relocated-v1` primary bank.
pub fn reviewed_pins(bank: &[u8]) -> RelocationResult<LayoutPins> {
    if bank.len() != BANK_SIZE {
        return Err(RelocationError::new("expected the 917,504-byte primary bank"));
    }
    let digest = sha256_hex(bank);
    let entry = REVIEWED_INPUTS
        .iter()
        .find(|item| item.bank_sha256 == digest)
        .ok_or_else(|| RelocationError::new(format!("primary bank {digest} is not a reviewed input")))?;
    Ok(LayoutPins {
        label: entry.label.to_string(),
        general: false,
        legacy_start: LEGACY_START,
        pci_id: PCI_ID,
        regions: Regions {
            r_low: REVIEWED_R_LOW,
            vfe: REVIEWED_VFE,
            r_tail: REVIEWED_R_TAIL,
        },
        zero_area: REVIEWED_ZERO_AREA,
        reserved_zero_tables: REVIEWED_RESERVED_ZERO_TABLES,
        dest_low: DEST_LOW,
        dest_tail: DEST_TAIL,
        tail_pad: TAIL_PAD_COPY,
        scan_digest: Some(entry.scan_digest.to_string()),
        probes: Some((entry.tgp_expected, entry.rel_expected)),
        tail_area: None,
        fwsec_refusal: None,
    })
}

/// Derives all relocation layout pins directly from `bank` (`ada-relocated-v2`).
pub fn derive_pins(bank: &[u8], legacy_start: usize) -> RelocationResult<LayoutPins> {
    let images = source_chain(bank, legacy_start)?;
    let (view, _, legacy_length) = logical_view(bank, &images)?;
    let (_, tokens) = parse_bit(&view, legacy_length)?;
    let sites = pointer_sites(&tokens)?;
    let tweak_ptr = read_u32(&view, tokens[&'P'].data + 0x08)? as usize;
    if tweak_ptr > 0 && tweak_ptr < legacy_length {
        return Err(RelocationError::new(
            "the memory tweak table already lies in the legacy image: this is a relocated payload, not a source ROM; use the original ROM",
        ));
    }
    let regions = derive_regions(&view, &tokens, None)?;
    let mut m_targets = BTreeSet::new();
    for (&site, name) in &sites {
        if name.starts_with("M+") {
            m_targets.insert(read_u32(&view, site)? as usize);
        }
    }
    let zero_tables: Vec<usize> = m_targets
        .into_iter()
        .filter(|&t| t > 0 && t < legacy_length && view[t] == 0)
        .collect();
    if zero_tables.is_empty() {
        return Err(RelocationError::new("no BIT M zero table anchors a legacy zero area"));
    }
    let mut zero0 = zero_tables[0];
    let mut zero1 = zero_tables[0];
    while zero0 > 0 && view[zero0 - 1] == 0 {
        zero0 -= 1;
    }
    while zero1 < legacy_length && view[zero1] == 0 {
        zero1 += 1;
    }
    let reserved: Vec<usize> = zero_tables.into_iter().filter(|&t| t < zero1).collect();
    let dest_low = *reserved.last().unwrap() + DEST_GAP;
    let low_size = regions
        .r_low
        .1
        .checked_sub(regions.r_low.0)
        .ok_or_else(|| RelocationError::new("invalid R_LOW region bounds"))?;
    let dest_tail = (dest_low + low_size).div_ceil(DEST_ALIGN) * DEST_ALIGN;
    let pci_id = read_u32(bank, images[0].ds + 4)?;
    if (pci_id & 0xFFFF) != 0x10DE {
        return Err(RelocationError::new("legacy image is not an NVIDIA image"));
    }
    let max_pad = view
        .len()
        .checked_sub(1)
        .and_then(|end| end.checked_sub(regions.r_tail.1))
        .ok_or_else(|| RelocationError::new("invalid R_TAIL region bounds"))?;
    let tail_pad = TAIL_PAD_COPY.min(max_pad);

    let mut pins = LayoutPins {
        label: "layout derived from this image (experimental)".to_string(),
        general: true,
        legacy_start,
        pci_id,
        regions,
        zero_area: (zero0, zero1),
        reserved_zero_tables: (reserved[0], *reserved.last().unwrap()),
        dest_low,
        dest_tail,
        tail_pad,
        scan_digest: None,
        probes: None,
        tail_area: None,
        fwsec_refusal: None,
    };

    let tail_size = regions
        .r_tail
        .1
        .checked_sub(regions.r_tail.0)
        .ok_or_else(|| RelocationError::new("invalid R_TAIL region bounds"))?
        + pins.tail_pad;
    if dest_tail + tail_size + DEST_END_MARGIN > zero1 {
        let mut pointer_starts = BTreeSet::new();
        for &s in sites.keys() {
            let v = read_u32(&view, s)? as usize;
            if v != 0 {
                pointer_starts.insert(v);
            }
        }
        match fwsec_dbg_slot(
            &view,
            &tokens,
            &sites,
            &regions,
            &images,
            legacy_length,
            &pointer_starts,
        ) {
            Err(exc) => {
                pins.fwsec_refusal = Some(exc.message().to_string());
            }
            Ok(slot) => {
                pins.label = "layout derived from this image, R_TAIL in the FWSEC_DBG slot (experimental)".to_string();
                pins.dest_tail = slot.slot.0;
                pins.tail_area = Some(TailArea {
                    kind: "fwsec-dbg-slot".to_string(),
                    slot: slot.slot,
                });
            }
        }
    }
    Ok(pins)
}

/// Stricter safety checks replacing the reviewed scan digest when layout pins are derived.
#[allow(clippy::too_many_arguments)]
pub fn general_checks(
    view: &[u8],
    tokens: &BTreeMap<char, RecipeBitToken>,
    sites: &BTreeMap<usize, String>,
    regions: &Regions,
    ucode: [usize; 2],
    legacy_length: usize,
    npds_length: usize,
    windows: &[(usize, usize)],
    extra_referenced: &BTreeSet<usize>,
) -> RelocationResult<GeneralChecksReport> {
    let (lo, hi) = (regions.r_low.0, regions.r_tail.1);
    let mut pointers = BTreeSet::new();
    for &s in sites.keys() {
        let v = read_u32(view, s)? as usize;
        if v != 0 {
            pointers.insert(v);
        }
    }
    let mut referenced = pointers.clone();
    for t in tokens.values() {
        referenced.insert(t.data);
    }
    referenced.extend(extra_referenced.iter().copied());

    let inside: Vec<usize> = referenced
        .into_iter()
        .filter(|&t| windows.iter().any(|&(a, b)| a <= t && t < b))
        .collect();
    if !inside.is_empty() {
        let hexes: Vec<String> = inside.iter().map(|t| format!("{t:#x}")).collect();
        return Err(RelocationError::new(format!(
            "destination windows hold referenced data at {}",
            format_py_str_list(&hexes)
        )));
    }

    let falcon = read_u32(view, tokens[&'p'].data)? as usize;
    let count = read_u8(view, falcon + 3)? as usize;
    for k in 0..count {
        let desc = read_u32(view, falcon + 6 + k * 6 + 2)? as usize;
        if lo <= desc && desc < hi {
            return Err(RelocationError::new(
                "a falcon ucode descriptor points into a moved region",
            ));
        }
    }

    let starts: BTreeSet<u64> = pointers
        .iter()
        .copied()
        .chain([
            regions.r_low.0,
            regions.r_low.1,
            regions.vfe.0,
            regions.vfe.1,
            regions.r_tail.0,
            regions.r_tail.1,
        ])
        .filter(|&t| lo <= t && t < hi)
        .map(|t| t as u64)
        .collect();

    let legacy_u64 = legacy_length as u64;
    let mut directory = 0usize;
    let mut unexplained = Vec::new();
    let scan_end = view.len().saturating_sub(3);
    for at in 0..scan_end {
        let raw = u32::from_le_bytes([view[at], view[at + 1], view[at + 2], view[at + 3]]) as u64;
        if starts.contains(&(raw + legacy_u64)) && !sites.contains_key(&at) && !(ucode[0] <= at && at < ucode[1]) {
            if legacy_length <= at && at < legacy_length + npds_length {
                directory += 1;
            } else {
                unexplained.push(SiteValue {
                    site: at,
                    value: raw as usize,
                });
            }
        }
    }
    if !unexplained.is_empty() {
        let sample: Vec<&SiteValue> = unexplained.iter().take(8).collect();
        return Err(RelocationError::new(format!(
            "unexplained expansion-relative references to moved structures: {sample:?}"
        )));
    }
    Ok(GeneralChecksReport {
        expansion_relative_directory_entries: directory,
        destination_windows: windows.iter().map(|&(a, b)| [a, b]).collect(),
    })
}

/// Scans 512-byte aligned `55AA`/`VN` signatures in `new` that do not start a chain image.
pub fn unexpected_signatures(
    view: &[u8],
    new: &[u8],
    image_starts: &[usize],
    tolerate_preexisting: bool,
) -> (Vec<usize>, Vec<usize>) {
    fn has_header(blob: &[u8], at: usize, names: &[&[u8; 4]]) -> bool {
        if at.checked_add(0x1A).is_none_or(|e| e > blob.len()) {
            return false;
        }
        let rel = u16::from_le_bytes([blob[at + 0x18], blob[at + 0x19]]) as usize;
        let Some(hdr) = at.checked_add(rel) else {
            return false;
        };
        let Some(slice) = blob.get(hdr..hdr.saturating_add(4)) else {
            return false;
        };
        names.iter().any(|n| slice == n.as_slice())
    }

    let legacy_end = image_starts.iter().copied().min().unwrap_or(0);
    let mut found = Vec::new();
    let mut tolerated = Vec::new();
    let mut o = 0x200usize;
    while o < new.len() {
        let sig = new.get(o..o + 2);
        let is_55aa = sig == Some(&[0x55, 0xAA][..]);
        let is_vn = sig == Some(b"VN".as_slice());
        if (!is_55aa && !is_vn) || image_starts.contains(&o) {
            o += 0x200;
            continue;
        }
        let names: &[&[u8; 4]] = if is_55aa { &[b"PCIR"] } else { &[b"PCIR", b"NPDS"] };
        let same_in_view = view.get(o..o + 2) == sig;
        if tolerate_preexisting
            && same_in_view
            && (is_55aa || o < legacy_end)
            && !has_header(view, o, names)
            && !has_header(new, o, names)
        {
            tolerated.push(o);
        } else {
            found.push(o);
        }
        o += 0x200;
    }
    (found, tolerated)
}

/// Validates a primary bank against `pins` (or [`reviewed_pins`] when `None`) and derives the relocation plan.
pub fn plan_for(bank: &[u8], pins: Option<&LayoutPins>) -> RelocationResult<RelocationPlan> {
    plan_for_with_margin(bank, pins, DEST_END_MARGIN)
}

/// Variant of [`plan_for`] accepting an explicit `dest_end_margin` (for deterministic fit-failure tests).
pub fn plan_for_with_margin(
    bank: &[u8],
    pins: Option<&LayoutPins>,
    dest_end_margin: usize,
) -> RelocationResult<RelocationPlan> {
    let pins = match pins {
        Some(p) => p.clone(),
        None => reviewed_pins(bank)?,
    };
    let images = source_chain(bank, pins.legacy_start)?;
    let (view, bias, legacy_length) = logical_view(bank, &images)?;
    let (bit_at, tokens) = parse_bit(&view, legacy_length)?;
    let sites = pointer_sites(&tokens)?;
    let regions = derive_regions(&view, &tokens, Some(&pins.regions))?;
    let npds_length = images
        .iter()
        .find(|i| i.image_type == 0xE0)
        .ok_or_else(|| RelocationError::new("no NVIDIA E0 expansion image"))?
        .length;

    let low = regions.r_low;
    let vfe = regions.vfe;
    let tail = (regions.r_tail.0, regions.r_tail.1 + pins.tail_pad);
    let (zero0, zero1) = pins.zero_area;
    let dest_low = pins.dest_low;
    let dest_tail = pins.dest_tail;
    let low_len = low
        .1
        .checked_sub(low.0)
        .ok_or_else(|| RelocationError::new("invalid R_LOW region bounds"))?;
    let tail_len = tail
        .1
        .checked_sub(tail.0)
        .ok_or_else(|| RelocationError::new("invalid R_TAIL region bounds"))?;
    let vfe_len = vfe
        .1
        .checked_sub(vfe.0)
        .ok_or_else(|| RelocationError::new("invalid VFE region bounds"))?;
    let windows = [(dest_low, dest_low + low_len), (dest_tail, dest_tail + tail_len)];
    let is_laptop = read_u32(&view, tokens[&'P'].data + LAPTOP_TABLE)? != 0;
    let make_fit_error = |msg: String| {
        if is_laptop {
            RelocationError::laptop_does_not_fit(msg)
        } else {
            RelocationError::does_not_fit(msg)
        }
    };

    let fwsec = match &pins.tail_area {
        None => {
            if !(pins.reserved_zero_tables.1 < dest_low
                && windows[0].1 <= dest_tail
                && windows[1].1 + dest_end_margin <= zero1)
            {
                let available = zero1 as isize - dest_end_margin as isize - dest_low as isize;
                let suffix = match &pins.fwsec_refusal {
                    Some(reason) => format!("; the FWSEC_DBG slot cannot be used: {reason}"),
                    None => String::new(),
                };
                return Err(make_fit_error(format!(
                    "destinations do not fit the zero area: {} bytes of tables must move, {available} free bytes are available{suffix}",
                    low_len + tail_len
                )));
            }
            None
        }
        Some(area) => {
            if !pins.general {
                return Err(RelocationError::new(
                    "the FWSEC_DBG slot requires derived pins and the general checks",
                ));
            }
            let mut pointer_starts = BTreeSet::new();
            for &s in sites.keys() {
                let v = read_u32(&view, s)? as usize;
                if v != 0 {
                    pointer_starts.insert(v);
                }
            }
            let mut slot = fwsec_dbg_slot(
                &view,
                &tokens,
                &sites,
                &regions,
                &images,
                legacy_length,
                &pointer_starts,
            )?;
            if area.kind != "fwsec-dbg-slot" || area.slot != slot.slot || dest_tail != slot.slot.0 {
                return Err(RelocationError::new("the FWSEC_DBG slot differs from the derived pins"));
            }
            if !(pins.reserved_zero_tables.1 < dest_low && windows[0].1 + dest_end_margin <= zero1) {
                let available = zero1 as isize - dest_end_margin as isize - dest_low as isize;
                return Err(make_fit_error(format!(
                    "R_LOW does not fit the zero area: {low_len} bytes must move, {available} free bytes are available"
                )));
            }
            if windows[1].1 > slot.slot.1 {
                return Err(make_fit_error(format!(
                    "R_TAIL does not fit the FWSEC_DBG slot: {tail_len} bytes must move, {} bytes are available",
                    slot.slot.1 - slot.slot.0
                )));
            }
            let (t0, t1) = slot.table;
            let out0 = relocate_address(t0, &regions, dest_low, dest_tail);
            let out_last = relocate_address(t1 - 1, &regions, dest_low, dest_tail);
            if out_last.checked_sub(out0) != Some(t1 - 1 - t0) {
                return Err(RelocationError::new(
                    "the falcon table crosses a relocation region boundary",
                ));
            }
            let (e0, e1) = slot.entry;
            slot.table_out = Some((out0, out0 + (t1 - t0)));
            slot.entry_out = Some((out0 + (e0 - t0), out0 + (e1 - t0)));
            Some(slot)
        }
    };

    if view
        .get(zero0..zero1)
        .ok_or_else(|| RelocationError::new("legacy zero area outside view"))?
        .iter()
        .any(|&b| b != 0)
    {
        return Err(RelocationError::new("legacy data area is not zero-filled"));
    }
    if view
        .get(regions.r_tail.1..tail.1)
        .ok_or_else(|| RelocationError::new("copied tail padding outside view"))?
        .iter()
        .any(|&b| b != 0xFF)
    {
        return Err(RelocationError::new("copied tail padding is not 0xFF"));
    }

    let last = *images.last().unwrap();
    let last_npde = last
        .npde
        .ok_or_else(|| RelocationError::new("the final NPDS image has no NPDE header to carry its new length"))?;
    let last_logical = view
        .len()
        .checked_sub(last.length)
        .ok_or_else(|| RelocationError::new("final NPDS image exceeds view"))?;
    let vfe_end = low.0 + vfe_len;
    let rel_end = vfe_end
        .checked_add(1)
        .and_then(|v| v.checked_sub(last_logical))
        .ok_or_else(|| RelocationError::new("relocated VFE ends before the final NPDS image"))?;
    let new_end = last_logical + rel_end.div_ceil(512) * 512;
    if new_end > RECEIVER_LIMIT {
        return Err(RelocationError::does_not_fit(format!(
            "relocated chain still exceeds the receiver: {new_end:#x}"
        )));
    }
    if let Some(ref fw) = fwsec {
        let table_out = fw.table_out.unwrap();
        if !(fw.slot.1 <= low.0 && table_out.1 < new_end) {
            return Err(RelocationError::new(
                "the FWSEC_DBG slot or the relocated falcon table lies outside the output",
            ));
        }
    }

    let found = scan_references(&view, &sites, low.0, regions.r_tail.1);
    let scan = classify(&view, &sites, &tokens, &found, &regions)?;
    if !scan.suspicious.is_empty() {
        return Err(RelocationError::new(format!(
            "unexplained references to moved structures: {:?}",
            scan.suspicious
        )));
    }
    if let Some(ref pinned_digest) = pins.scan_digest {
        if scan.digest != *pinned_digest {
            return Err(RelocationError::new("reference scan differs from the reviewed result"));
        }
    }

    let general = if pins.general {
        let (general_windows, extra) = match &fwsec {
            None => (windows, BTreeSet::new()),
            Some(fw) => {
                let mut set = BTreeSet::new();
                set.insert(fw.table.0);
                for &(start, _) in &fw.kept_footprints {
                    set.insert(start);
                }
                ([windows[0], fw.slot], set)
            }
        };
        Some(general_checks(
            &view,
            &tokens,
            &sites,
            &regions,
            scan.ucode_area,
            legacy_length,
            npds_length,
            &general_windows,
            &extra,
        )?)
    } else {
        None
    };

    let mut updates = BTreeMap::new();
    let mut labels = BTreeMap::new();
    for (&site, name) in &sites {
        let old = read_u32(&view, site)? as usize;
        let moved_to = relocate_address(old, &regions, dest_low, dest_tail);
        if old != 0 && moved_to != old {
            updates.insert(site, moved_to);
            labels.insert(site, name.clone());
        }
    }

    let (tgp_expected, rel_expected) = match pins.probes {
        Some((t, r)) => (Some(t), Some(r)),
        None => (None, None),
    };
    let tail_destination = if fwsec.is_none() {
        "legacy-zero-area".to_string()
    } else {
        "fwsec-dbg-slot".to_string()
    };

    Ok(RelocationPlan {
        digest: sha256_hex(bank),
        label: pins.label.clone(),
        pins,
        tgp_expected,
        rel_expected,
        images,
        view,
        bias,
        legacy_length,
        bit_at,
        tokens,
        sites,
        regions,
        scan,
        general,
        tail_copy: tail,
        vfe_end,
        last_logical,
        new_end,
        npds_length,
        blocks: (new_end - last_logical) / 512,
        ds: last.ds - last.start + last_logical,
        npde: last_npde - last.start + last_logical,
        updates,
        labels,
        fwsec,
        tail_destination,
    })
}

/// Renders the relocated payload: IFR prefix + relocated legacy/NPDS chain.
pub fn render(plan: &RelocationPlan, bank: &[u8]) -> RelocationResult<Vec<u8>> {
    let view = &plan.view;
    let pins = &plan.pins;
    let low = plan.regions.r_low;
    let vfe = plan.regions.vfe;
    let tail = plan.tail_copy;
    let dest_low = pins.dest_low;
    let dest_tail = pins.dest_tail;

    let mut new = view.clone();
    if let Some(ref fw) = plan.fwsec {
        let (s0, s1) = fw.slot;
        new[s0..s1].fill(0xFF);
    }
    let low_len = low.1 - low.0;
    let tail_len = tail.1 - tail.0;
    new[dest_low..dest_low + low_len].copy_from_slice(&view[low.0..low.1]);
    new[dest_tail..dest_tail + tail_len].copy_from_slice(&view[tail.0..tail.1]);
    new[low.0..plan.vfe_end].copy_from_slice(&view[vfe.0..vfe.1]);
    new.truncate(plan.new_end);
    if new.len() < plan.new_end {
        new.resize(plan.new_end, 0xFF);
    }
    new[plan.vfe_end..plan.new_end].fill(0xFF);

    for (&site, &value) in &plan.updates {
        new[site..site + 4].copy_from_slice(&(value as u32).to_le_bytes());
    }
    if let Some(ref fw) = plan.fwsec {
        let (e0, e1) = fw.entry_out.unwrap();
        if new[e0..e1] != view[fw.entry.0..fw.entry.1] {
            return Err(RelocationError::new(
                "the relocated FWSEC_DBG entry is not where the plan expects it",
            ));
        }
        new[e0..e1].fill(0);
    }

    let blocks_bytes = (plan.blocks as u16).to_le_bytes();
    new[plan.ds + 0x10..plan.ds + 0x12].copy_from_slice(&blocks_bytes);
    new[plan.npde + 0x08..plan.npde + 0x0A].copy_from_slice(&blocks_bytes);

    for (start, end) in [(0usize, plan.legacy_length), (plan.last_logical, plan.new_end)] {
        new[end - 1] = 0;
        let sum = new[start..end].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        new[end - 1] = 0u8.wrapping_sub(sum);
    }

    let prefix = bank
        .get(..pins.legacy_start)
        .ok_or_else(|| RelocationError::new("IFR prefix outside source bank"))?;
    let mut out = Vec::with_capacity(prefix.len() + new.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(&new);
    Ok(out)
}

/// Checks `payload` against a freshly derived plan, accounting for every output byte.
pub fn verify_payload(bank: &[u8], payload: &[u8], pins: Option<&LayoutPins>) -> RelocationResult<VerifyProof> {
    let plan = plan_for(bank, pins)?;
    let pins = &plan.pins;
    let legacy_start = pins.legacy_start;
    let view = &plan.view;
    let legacy_length = plan.legacy_length;
    let low = plan.regions.r_low;
    let vfe = plan.regions.vfe;
    let tail = plan.tail_copy;
    let vfe_end = plan.vfe_end;
    let new_end = plan.new_end;
    let fwsec = &plan.fwsec;

    if payload.len() != legacy_start + new_end {
        return Err(RelocationError::new("payload size differs from the plan"));
    }
    if payload[..legacy_start] != bank[..legacy_start] {
        return Err(RelocationError::new("IFR prefix differs from the source bank"));
    }
    let new = &payload[legacy_start..];

    let mut fixed: BTreeMap<usize, u8> = BTreeMap::new();
    for (&site, &value) in &plan.updates {
        for (k, byte) in (value as u32).to_le_bytes().into_iter().enumerate() {
            fixed.insert(site + k, byte);
        }
    }
    let blocks_lo = (plan.blocks & 0xFF) as u8;
    let blocks_hi = ((plan.blocks >> 8) & 0xFF) as u8;
    for field in [plan.ds + 0x10, plan.npde + 0x08] {
        fixed.insert(field, blocks_lo);
        fixed.insert(field + 1, blocks_hi);
    }
    let mut changed = fixed.clone();
    if let Some(fw) = fwsec {
        let (eo0, eo1) = fw.entry_out.unwrap();
        for i in eo0..eo1 {
            fixed.insert(i, 0);
        }
        for i in fw.entry.0..fw.entry.1 {
            changed.insert(i, 0);
        }
    }

    let low_dest = (pins.dest_low, pins.dest_low + (low.1 - low.0));
    let tail_dest = (pins.dest_tail, pins.dest_tail + (tail.1 - tail.0));
    let slot = fwsec.as_ref().map_or((0, 0), |fw| fw.slot);

    let mut bad = Vec::new();
    for (i, &value) in new.iter().enumerate() {
        if let Some(&expected) = fixed.get(&i) {
            if value != expected {
                bad.push(i);
            }
            continue;
        }
        if i == legacy_length - 1 || i == new_end - 1 {
            continue;
        }
        let expected = if low_dest.0 <= i && i < low_dest.1 {
            view[low.0 + i - low_dest.0]
        } else if tail_dest.0 <= i && i < tail_dest.1 {
            view[tail.0 + i - tail_dest.0]
        } else if slot.0 <= i && i < slot.1 {
            0xFF
        } else if low.0 <= i && i < vfe_end {
            view[vfe.0 + i - low.0]
        } else if i >= vfe_end {
            0xFF
        } else {
            view[i]
        };
        if value != expected {
            bad.push(i);
        }
    }
    if !bad.is_empty() {
        let sample: Vec<String> = bad.iter().take(8).map(|i| format!("{i:#x}")).collect();
        return Err(RelocationError::new(format!(
            "{} bytes differ from the plan, first at logical {}",
            bad.len(),
            format_py_str_list(&sample)
        )));
    }

    let images = walk_chain(payload, legacy_start)?;
    let npds_length = plan.npds_length;
    let source_npds: Vec<usize> = plan
        .images
        .iter()
        .filter(|i| i.image_type == 0xE0)
        .map(|i| i.length)
        .collect();
    let mut expected_chain = Vec::with_capacity(source_npds.len() + 1);
    expected_chain.push((0x00u8, legacy_length));
    for &length in &source_npds[..source_npds.len() - 1] {
        expected_chain.push((0xE0u8, length));
    }
    expected_chain.push((0xE0u8, new_end - plan.last_logical));
    let actual_chain: Vec<(u8, usize)> = images.iter().map(|i| (i.image_type, i.length)).collect();
    if actual_chain != expected_chain {
        return Err(RelocationError::new("relocated chain shape is wrong"));
    }

    let (view2, bias, _) = logical_view(payload, &images)?;
    if bias != 0 || view2.as_slice() != new {
        return Err(RelocationError::new("relocated logical view or bias is wrong"));
    }

    let sums: Vec<u8> = images
        .iter()
        .map(|i| {
            payload[i.start..i.start + i.length]
                .iter()
                .fold(0u8, |acc, &b| acc.wrapping_add(b))
        })
        .collect();
    if sums.iter().any(|&s| s != 0) {
        return Err(RelocationError::new(format!("image checksums are not zero: {sums:?}")));
    }
    if host_parser(payload, pins.pci_id) != Some(legacy_start) {
        return Err(RelocationError::new("host loader parser rejects the payload"));
    }
    if count_nonoverlapping(new, BIT_SIGNATURE) != 1 {
        return Err(RelocationError::new("BIT signature is not unique"));
    }

    let image_starts = [legacy_length, legacy_length + npds_length];
    let (fake, tolerated) = unexpected_signatures(view, new, &image_starts, pins.general);
    if !fake.is_empty() {
        return Err(RelocationError::new(format!("unexpected image signatures at {fake:?}")));
    }

    let moved_lo = low.0;
    let moved_hi = plan.regions.r_tail.1;
    let ends: Vec<usize> = BTreeSet::from([
        plan.regions.r_low.0,
        plan.regions.r_low.1,
        plan.regions.vfe.0,
        plan.regions.vfe.1,
        plan.regions.r_tail.0,
        plan.regions.r_tail.1,
    ])
    .into_iter()
    .collect();
    let skip = [legacy_length - 1, view.len() - 1];
    let mut checked = 0usize;
    for &site in plan.sites.keys() {
        let old = read_u32(view, site)? as usize;
        if old == 0 {
            continue;
        }
        let target = read_u32(new, site)? as usize;
        let planned = plan.updates.get(&site).copied().unwrap_or(old);
        if target != planned {
            return Err(RelocationError::new(format!(
                "pointer at {site:#x} does not hold its planned address"
            )));
        }
        let span = if moved_lo <= old && old < moved_hi {
            let next_end = *ends
                .iter()
                .find(|&&e| e > old)
                .ok_or_else(|| RelocationError::new("no region boundary above moved pointer"))?;
            next_end - old
        } else {
            0x100
        };
        let exp_start = old.min(view.len());
        let exp_end = old.saturating_add(span).min(view.len());
        let mut expected = view[exp_start..exp_end].to_vec();
        let act_start = target.min(new.len());
        let act_end = target.saturating_add(span).min(new.len());
        let actual = &new[act_start..act_end];
        for (&at, &val) in changed.range(old..old + expected.len()) {
            expected[at - old] = val;
        }
        let common = expected.len().min(actual.len());
        for &at in &skip {
            if old <= at && at < old + common {
                expected[at - old] = actual[at - old];
            }
        }
        if actual != expected.as_slice() {
            return Err(RelocationError::new(format!(
                "pointer at {site:#x} does not resolve to the same bytes"
            )));
        }
        checked += 1;
    }

    let fwsec_proof = if let Some(fw) = fwsec {
        let table = falcon_ucodes(new, &plan.tokens)?;
        let source = falcon_ucodes(view, &plan.tokens)?;
        let table_out = fw.table_out.unwrap();
        if (table.at, table.end) != table_out {
            return Err(RelocationError::new(
                "BIT p does not address the relocated falcon table",
            ));
        }
        if table.entries.len() != source.entries.len() {
            return Err(RelocationError::new(
                "falcon ucode entries changed beyond the zeroed FWSEC_DBG entry",
            ));
        }
        for (actual_e, source_e) in table.entries.iter().zip(source.entries.iter()) {
            let mut want = *source_e;
            if source_e.index == fw.entry_index {
                want.app = 0;
                want.target = 0;
                want.desc = 0;
                want.version = None;
                want.desc_size = None;
                want.stored = None;
                want.footprint = None;
            }
            if (
                actual_e.index,
                actual_e.app,
                actual_e.target,
                actual_e.desc,
                actual_e.version,
                actual_e.desc_size,
                actual_e.stored,
                actual_e.footprint,
            ) != (
                want.index,
                want.app,
                want.target,
                want.desc,
                want.version,
                want.desc_size,
                want.stored,
                want.footprint,
            ) {
                return Err(RelocationError::new(
                    "falcon ucode entries changed beyond the zeroed FWSEC_DBG entry",
                ));
            }
        }
        if fw.kept_footprints.iter().any(|&(a, b)| new[a..b] != view[a..b]) {
            return Err(RelocationError::new(
                "a kept falcon ucode (FWSEC_PROD included) changed",
            ));
        }
        Some(FwsecProof {
            slot: [fw.slot.0, fw.slot.1],
            slot_bytes: fw.slot.1 - fw.slot.0,
            tail_bytes: tail.1 - tail.0,
            spare_bytes: fw.slot.1 - tail_dest.1,
            zeroed_entry_index: fw.entry_index,
            falcon_table: [table_out.0, table_out.1],
            fwsec_prod: [fw.prod.0, fw.prod.1],
            kept_ucodes: fw.kept_footprints.len(),
            structure_starts: fw.structure_starts.clone(),
            references_inside_ucode_area: fw.references_inside_ucode_area,
            relative_structure_value_matches: fw.relative_structure_value_matches,
        })
    } else {
        None
    };

    let (tgp, rel) = if pins.probes.is_some() {
        let p = plan.tokens[&'P'].data;
        let tgp_val = read_u32(new, read_u32(new, p + 0x2C)? as usize + 0xF4)?;
        let rel_val = read_f32(new, read_u32(new, p + 0x20)? as usize + 0x51F + 7)? as f64;
        if Some(tgp_val) != plan.tgp_expected || Some(rel_val) != plan.rel_expected {
            return Err(RelocationError::new(format!(
                "edited values not preserved: TGP {tgp_val} REL {rel_val}"
            )));
        }
        (Some(tgp_val), Some(rel_val))
    } else {
        (None, None)
    };

    Ok(VerifyProof {
        chain: images
            .iter()
            .map(|i| ProofChainImage {
                image_type: i.image_type,
                start: i.start,
                length: i.length,
                last: i.last,
            })
            .collect(),
        byte_accounting: "every output byte matched the re-derived plan".to_string(),
        checksums_zero: true,
        host_parser_skip: legacy_start,
        bit_unique: true,
        pointer_fields_checked: checked,
        pointer_fields_updated: plan.updates.len(),
        tgp_max_mw: tgp,
        nvvdd_rel_max_uv: rel,
        gsp_bytes: new_end,
        preexisting_signatures_tolerated: tolerated,
        general: plan.general.clone(),
        tail_destination: plan.tail_destination.clone(),
        receiver_headroom: RECEIVER_LIMIT - new_end,
        fwsec_dbg_slot: fwsec_proof,
        semantic_probes: None,
    })
}

pub(crate) fn format_py_str_list<S: AsRef<str>>(items: &[S]) -> String {
    let inner: Vec<String> = items.iter().map(|s| format!("'{}'", s.as_ref())).collect();
    format!("[{}]", inner.join(", "))
}

fn count_nonoverlapping(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    let mut count = 0usize;
    let mut i = 0usize;
    while i + needle.len() <= haystack.len() {
        if &haystack[i..i + needle.len()] == needle {
            count += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    count
}
