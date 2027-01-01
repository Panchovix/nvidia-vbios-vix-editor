//! PCI/BIT/NPDS table parser for Ada, Ampere (GA10x), and Turing ROMs.

mod advanced;
mod clocks;
mod constants;
mod fans;
mod power;
mod profiles;
mod rails;

pub use advanced::{
    FactoryClockOffset, FactoryClockValue, FactoryClocks, LpwrEntry, LpwrTable, PerfCf, PerfCfController,
    PerfCfControllersTable, PerfCfPoliciesTable, PerfCfPolicy, ThermalPolicies, ThermalPolicyEntry,
};
pub use clocks::ClockRange;
pub use constants::{
    ada_policy_spec, ada_profile_field_name, equation_index_layout, factory_clock_headers, lpwr_table_spec,
    thermal_policy_layout, AdaPolicySpec, EquationIndexLayout, FanTableSpec, LpwrTableSpec, ADA_CLOCK_HEADER,
    ADA_CLOCK_ROWS, ADA_CONNECTOR_RAILS, ADA_CONNECTOR_SHAPE, ADA_EDITED_TABLES, ADA_FAN_CHANNELS, ADA_FAN_TABLES,
    ADA_POLICIES, ADA_POWER_ENTRY, ADA_POWER_VARIANTS, ADA_PROFILE_FIELDS, ADA_RAIL_HEADER, ADA_ROLE_OFFSETS,
    ADA_ROW_SELECTOR_BYTES, ADA_SELECTION_HEADERS, ADA_VFE_PREFIX, ADA_VMIN_OFFSET, ADVANCED_TABLES,
    AMPERE_CLOCK_RAIL_TYPES, AMPERE_CONNECTOR_RAILS, AMPERE_POWER_VARIANTS, AMPERE_RAIL_HEADERS, AMPERE_RAIL_NAMES,
    AMPERE_VFE_PREFIX, CHANNEL_12V, CHECKSUM_PADDING, CONNECTOR_16PIN_PARAMETERS, EMPTY_TABLE_TAIL,
    EQUATION_INDEX_POINTERS, FACTORY_CLOCK_ENTRY, INPUT_12V_CHANNEL, LEGACY_LPWR_TABLES,
    LEGACY_PERF_CF_CONTROLLERS_ENTRY_SIZES, LEGACY_PERF_CF_CONTROLLERS_HEADER, LEGACY_PERF_CF_CONTROLLERS_VERSION,
    LEGACY_PERF_CF_POLICIES, NVVDD_CURRENT_CHANNEL, NVVDD_POWER_CHANNEL, PROFILE_BYTES, PROFILE_HEADER,
    RUNTIME_LIMIT_FAMILIES, SELECTION_UNUSED, SLOT_CHANNEL, SOURCE, THERMAL_MAX_TEMP_BYTE, THERMAL_ROLE_BYTES,
    TOP_SENSE_CODE, TURING_BOOT_OFFSET, TURING_CLOCK_HEADER, TURING_CLOCK_ROWS, TURING_CURVE_SHIFT,
    TURING_EDITED_TABLES, TURING_FAN_TABLES, TURING_MARGIN_OFFSET, TURING_POLICY_BYTES, TURING_POWER_VARIANTS,
    TURING_RAIL_HEADER, TURING_ROLE_OFFSETS, TURING_VFE_PREFIX, TURING_VMIN_OFFSET, UNIT_WEIGHT,
    UNREACHED_PROFILE_FACTOR, VFE_FUSE_VARIABLE,
};
pub use fans::{ExtraFanCurve, FanCoolerRow, FanCoolers};
pub use power::{
    AdaConnectorPolicy, AdaPolicy, AmpereNvvddRow, AmperePolicy, NotebookBaseTgp, PowerRow, PowerTable,
    RuntimeLimitSlot, SameChannelRow, SummedCapRow, UnrecognizedConnectorRow,
};
pub use profiles::{PowerProfile, PowerProfileEntry, ProfileBinding, SelectedPowerProfile, TopPowerProfile};
pub use rails::{
    FollowOvEquation, FollowOvResult, RailBootEquation, RailEntryInfo, RailEquation, RailFixed, RailFixedRole,
    RailInputVariable, RailLimit, RailVmin, RailsLayout, VminClone, VminTree,
};

use crate::errors::{FormatError, FormatResult};
use crate::families::Family;
use crate::rom::structure::{image_chains, parse_bit, read_u32, scan_images, BitToken, ImageEntry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// Number of reviewed tail bytes before the image checksum byte `blob[end - 1]`, or `None`.
///
/// Accepts 15 `0xff` bytes on every family, or on Ampere and Ada [`EMPTY_TABLE_TAIL`] followed
/// by `0..=14` `0xff` fill bytes.
pub fn checksum_tail(blob: &[u8], end: usize, family: Family) -> Option<usize> {
    if end > blob.len() || end < 2 {
        return None;
    }
    if end > CHECKSUM_PADDING.len() && blob[end - 16..end - 1] == CHECKSUM_PADDING {
        return Some(CHECKSUM_PADDING.len());
    }
    if !matches!(family, Family::Ampere | Family::Ada) {
        return None;
    }
    let mut fill = 0usize;
    while fill < CHECKSUM_PADDING.len() && end >= 2 + fill && blob[end - 2 - fill] == 0xFF {
        fill += 1;
    }
    if fill < CHECKSUM_PADDING.len() && end >= 1 + fill + EMPTY_TABLE_TAIL.len() {
        let header = end - 1 - fill - EMPTY_TABLE_TAIL.len();
        if blob[header..end - 1 - fill] == EMPTY_TABLE_TAIL {
            return Some(EMPTY_TABLE_TAIL.len() + fill);
        }
    }
    None
}

/// Additive checksum entry for one image in [`IntegrityReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageChecksum {
    pub start: usize,
    pub end: usize,
    pub checksum: u8,
}

/// Format-level integrity report for a [`TableRom`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub valid: bool,
    pub image_checksums: Vec<ImageChecksum>,
    pub duplicate_image_chains_identical: bool,
    pub cryptographic_signature: String,
    pub sha384_object_directory: String,
}

#[derive(Debug)]
pub(crate) struct TableRomData {
    pub(crate) name: String,
    pub(crate) pci_images: Vec<ImageEntry>,
    pub(crate) extended_images: Vec<ImageEntry>,
    pub(crate) chains: Vec<Vec<ImageEntry>>,
    pub(crate) legacy: ImageEntry,
    pub(crate) efi: Option<ImageEntry>,
    pub(crate) chain_end: usize,
    pub(crate) tokens: BTreeMap<char, BitToken>,
    pub(crate) image_regions: Vec<(usize, usize)>,
    pub(crate) integrity_cache: OnceLock<IntegrityReport>,
    pub(crate) padding_cache: OnceLock<bool>,
}

/// Parser for Ada, Ampere (GA10x), and Turing PCI/BIT/NPDS table-layout VBIOS images.
#[derive(Debug, Clone)]
pub struct TableRom {
    pub(crate) blob: Arc<[u8]>,
    pub(crate) family: Family,
    pub(crate) data: Arc<TableRomData>,
}

impl TableRom {
    /// Parses a table-layout VBIOS image for the given architecture family, refusing relocated Ada payloads.
    pub fn parse(blob: impl Into<Arc<[u8]>>, name: impl Into<String>, family: Family) -> FormatResult<Self> {
        Self::parse_with_options(blob, name, family, false)
    }

    /// Parses a table-layout VBIOS image, optionally allowing EFI-less relocated Ada payloads.
    pub fn parse_with_options(
        blob: impl Into<Arc<[u8]>>,
        name: impl Into<String>,
        family: Family,
        allow_relocated_payload: bool,
    ) -> FormatResult<Self> {
        let blob: Arc<[u8]> = blob.into();
        let name = name.into();
        let scanned = scan_images(&blob);
        if !scanned.issues.is_empty() {
            return Err(FormatError::with_details(
                "invalid image boundaries",
                json!({ "issues": scanned.issues }),
            ));
        }
        let chains = image_chains(&blob, &scanned.pci, &scanned.extended, Some(family))?;
        if chains.is_empty() {
            return Err(FormatError::new("no complete NVIDIA PCI/NPDS image chain"));
        }
        let identities: BTreeSet<(u16, u16)> = chains.iter().map(|c| (c[0].vendor, c[0].device)).collect();
        if identities.len() != 1 {
            return Err(FormatError::new("archive contains different legacy PCI identities"));
        }
        let legacy = chains[0][0].clone();
        let efi = chains[0].get(1).filter(|img| img.image_type == 3).cloned();
        let chain_end = chains[0].last().unwrap().end;
        let tokens = parse_bit(&blob, &legacy)?;
        if tokens.get(&'P').map(|t| t.version) != Some(2) {
            return Err(FormatError::new("BIT performance token must be version 2"));
        }
        if family == Family::Ada && efi.is_none() && !allow_relocated_payload {
            let token = &tokens[&'P'];
            if token.size >= 0x0C {
                let ptr = read_u32(&blob, token.data + 0x08)? as usize;
                if ptr > 0 && ptr < legacy.size {
                    return Err(FormatError::new(
                        "this is a relocated Ada loader payload, not a source ROM (its memory tweak table lies in the legacy image); open the original ROM",
                    ));
                }
            }
        }
        let image_regions: Vec<(usize, usize)> =
            chains.iter().flat_map(|c| c.iter().map(|p| (p.start, p.end))).collect();
        Ok(Self {
            blob,
            family,
            data: Arc::new(TableRomData {
                name,
                pci_images: scanned.pci,
                extended_images: scanned.extended,
                chains,
                legacy,
                efi,
                chain_end,
                tokens,
                image_regions,
                integrity_cache: OnceLock::new(),
                padding_cache: OnceLock::new(),
            }),
        })
    }

    /// Raw image bytes.
    pub fn blob(&self) -> &[u8] {
        &self.blob
    }

    /// Shared immutable handle to the raw image bytes.
    pub fn arc_blob(&self) -> Arc<[u8]> {
        Arc::clone(&self.blob)
    }

    /// Display name of the source image.
    pub fn name(&self) -> &str {
        &self.data.name
    }

    /// Architecture family (`Family::Ada`, `Family::Ampere`, or `Family::Turing`).
    pub fn family(&self) -> Family {
        self.family
    }

    /// All scanned PCI (`PCIR`) images.
    pub fn pci_images(&self) -> &[ImageEntry] {
        &self.data.pci_images
    }

    /// All scanned extended (`NPDS`) images.
    pub fn extended_images(&self) -> &[ImageEntry] {
        &self.data.extended_images
    }

    /// Complete contiguous PCI/NPDS image chains discovered in the archive.
    pub fn chains(&self) -> &[Vec<ImageEntry>] {
        &self.data.chains
    }

    /// Legacy x86 ROM image starting the primary chain.
    pub fn legacy(&self) -> &ImageEntry {
        &self.data.legacy
    }

    /// EFI image of the primary chain, or `None` on EFI-less dumps.
    pub fn efi(&self) -> Option<&ImageEntry> {
        self.data.efi.as_ref()
    }

    /// Exclusive end offset of the primary image chain.
    pub fn chain_end(&self) -> usize {
        self.data.chain_end
    }

    /// Inclusive start and exclusive end `(legacy.start, chain_end)` of the primary chain.
    pub fn primary_chain_bounds(&self) -> (usize, usize) {
        (self.data.legacy.start, self.data.chain_end)
    }

    /// Parsed BIT tokens from the primary legacy image.
    pub fn tokens(&self) -> &BTreeMap<char, BitToken> {
        &self.data.tokens
    }

    /// `(start, end)` bounds of every image across all chains.
    pub fn image_regions(&self) -> &[(usize, usize)] {
        &self.data.image_regions
    }

    /// Resolves a 32-bit table pointer at `token + offset` into a primary-chain byte offset.
    pub fn pointer(&self, token: char, offset: usize) -> FormatResult<usize> {
        let Some(entry) = self.data.tokens.get(&token) else {
            return Err(FormatError::new("table pointer outside BIT token"));
        };
        if offset.checked_add(4).is_none_or(|end| end > entry.size) {
            return Err(FormatError::new("table pointer outside BIT token"));
        }
        if matches!(token, 'P' | 'C') && entry.version != 2 {
            return Err(FormatError::new("unsupported BIT pointer-token version"));
        }
        let pointer = read_u32(&self.blob, entry.data + offset)? as usize;
        if pointer == 0 {
            return Err(FormatError::new("requested table is absent"));
        }
        let mut at = self
            .data
            .legacy
            .start
            .checked_add(pointer)
            .ok_or_else(|| FormatError::new("table is outside or crosses a primary image boundary"))?;
        if pointer >= self.data.legacy.size {
            if let Some(efi) = &self.data.efi {
                at = at
                    .checked_add(efi.size)
                    .ok_or_else(|| FormatError::new("table is outside or crosses a primary image boundary"))?;
            }
        }
        self.owner(at, 16)?;
        Ok(at)
    }

    /// Returns the unique non-`0x70` primary-chain image containing `[at, at + size)`.
    pub fn owner(&self, at: usize, size: usize) -> FormatResult<&ImageEntry> {
        let end = at
            .checked_add(size)
            .ok_or_else(|| FormatError::new("table is outside or crosses a primary image boundary"))?;
        let mut matched: Option<&ImageEntry> = None;
        for image in &self.data.chains[0] {
            if image.start <= at && end <= image.end && image.image_type != 0x70 {
                if matched.is_some() {
                    return Err(FormatError::new("table is outside or crosses a primary image boundary"));
                }
                matched = Some(image);
            }
        }
        matched.ok_or_else(|| FormatError::new("table is outside or crosses a primary image boundary"))
    }

    /// Strongly-typed format-level integrity report (cached).
    pub fn integrity_report(&self) -> &IntegrityReport {
        self.data.integrity_cache.get_or_init(|| {
            let sums: Vec<ImageChecksum> = self
                .data
                .chains
                .iter()
                .flat_map(|c| c.iter())
                .map(|p| {
                    let checksum = self.blob[p.start..p.end]
                        .iter()
                        .fold(0u8, |acc, &b| acc.wrapping_add(b));
                    ImageChecksum {
                        start: p.start,
                        end: p.end,
                        checksum,
                    }
                })
                .collect();
            let primary = &self.blob[self.data.legacy.start..self.data.chain_end];
            let same = self
                .data
                .chains
                .iter()
                .all(|c| &self.blob[c[0].start..c.last().unwrap().end] == primary);
            let valid = sums.iter().all(|p| p.checksum == 0) && same;
            IntegrityReport {
                valid,
                image_checksums: sums,
                duplicate_image_chains_identical: same,
                cryptographic_signature: "not verified".to_string(),
                sha384_object_directory: "not recognized in this table layout".to_string(),
            }
        })
    }

    /// Format-level integrity report as schema-v1 JSON.
    pub fn integrity(&self) -> Value {
        serde_json::to_value(self.integrity_report()).expect("IntegrityReport serialization is infallible")
    }

    /// Returns `true` when every data image holding an edited table ends with a reviewed checksum tail.
    pub fn checksum_padding_reviewed(&self) -> bool {
        *self.data.padding_cache.get_or_init(|| self.compute_checksum_padding())
    }

    fn compute_checksum_padding(&self) -> bool {
        let mut tables: Vec<(char, usize)> = if self.family == Family::Turing {
            TURING_EDITED_TABLES.to_vec()
        } else {
            let mut list = ADA_EDITED_TABLES.to_vec();
            if self.family == Family::Ada {
                list.push(('P', 0x68));
            }
            list
        };
        for (token, offset) in tables.drain(..) {
            let Ok(at) = self.pointer(token, offset) else {
                continue;
            };
            if !self.padded(at).unwrap_or(false) {
                return false;
            }
        }
        true
    }

    /// Returns `true` when the data image holding `at` ends with a reviewed checksum tail in every chain.
    pub fn padded(&self, at: usize) -> FormatResult<bool> {
        let image = self.owner(at, 1)?;
        let copies = self.copy_offsets(image.start, image.size)?;
        Ok(copies
            .into_iter()
            .all(|copy| checksum_tail(&self.blob, copy + image.size, self.family).is_some()))
    }

    /// Returns the offset corresponding to primary-chain `[at, at + size)` in every image chain.
    pub fn copy_offsets(&self, at: usize, size: usize) -> FormatResult<Vec<usize>> {
        self.owner(at, size)?;
        let relative = at
            .checked_sub(self.data.legacy.start)
            .ok_or_else(|| FormatError::new("table is outside or crosses a primary image boundary"))?;
        Ok(self.data.chains.iter().map(|c| c[0].start + relative).collect())
    }

    /// Normalizes multi-bank containers (NVGI or wrapperless duplicate chains) to the single primary bank.
    pub fn override_blob(&self) -> FormatResult<&[u8]> {
        if !self.integrity_report().valid {
            return Err(FormatError::new("source integrity failed before normalization"));
        }
        if self.data.chains.len() == 1 {
            return Ok(&self.blob);
        }
        let stride = self.data.chains[1][0]
            .start
            .checked_sub(self.data.legacy.start)
            .ok_or_else(|| FormatError::new("duplicate NVGI banks do not have a consistent boundary"))?;
        if self.blob.get(..4) == Some(b"NVGI") {
            let bad_boundary = self.data.chains.iter().enumerate().any(|(i, c)| {
                let bank_start = match i.checked_mul(stride) {
                    Some(v) => v,
                    None => return true,
                };
                let expected_legacy = match self.data.legacy.start.checked_add(bank_start) {
                    Some(v) => v,
                    None => return true,
                };
                let bank_end = match (i + 1).checked_mul(stride) {
                    Some(v) => v,
                    None => return true,
                };
                c[0].start != expected_legacy
                    || self.blob.get(bank_start..bank_start + 4) != Some(b"NVGI")
                    || c.last().unwrap().end > bank_end
            });
            if bad_boundary || stride > self.blob.len() {
                return Err(FormatError::new(
                    "duplicate NVGI banks do not have a consistent boundary",
                ));
            }
            if self.blob[self.data.chain_end..stride].iter().any(|&b| b != 0xFF) {
                return Err(FormatError::new("unrecognized primary-bank padding; cannot normalize"));
            }
            return Ok(&self.blob[..stride]);
        }
        Ok(&self.blob[self.data.legacy.start..self.data.chain_end])
    }
}
