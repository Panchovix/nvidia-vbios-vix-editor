//! Immutable VBIOS image container, hashing helpers, metadata extraction, and backend dispatch.

use crate::errors::{FormatError, VbiosError, VbiosResult};
use crate::families::{architecture, ArchitectureReport, Family};
use crate::rom::blackwell::BlackwellRom;
use crate::rom::structure::{scan_images, ImageEntry, ScanIssue};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256, Sha384};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// Encodes `bytes` as lowercase hexadecimal text.
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

/// Computes the raw 32-byte SHA-256 digest of `data`.
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

/// Computes the lowercase 64-character SHA-256 hex digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&sha256_bytes(data))
}

/// Computes the raw 48-byte SHA-384 digest of `data`.
pub fn sha384_bytes(data: &[u8]) -> [u8; 48] {
    let digest = Sha384::digest(data);
    let mut out = [0u8; 48];
    out.copy_from_slice(digest.as_ref());
    out
}

/// Scans `blob` for unique sorted ASCII BIOS version strings matching
/// `9[0-9].[0-9A-Fa-f]{2}.[0-9A-Fa-f]{2}.[0-9A-Fa-f]{2}.[0-9A-Fa-f]{2}`.
pub fn extract_bios_versions(blob: &[u8]) -> Vec<String> {
    const LEN: usize = 14;
    let mut found = BTreeSet::new();
    let mut i = 0usize;
    while i + LEN <= blob.len() {
        let s = &blob[i..i + LEN];
        if s[0] == b'9'
            && s[1].is_ascii_digit()
            && s[2] == b'.'
            && s[3].is_ascii_hexdigit()
            && s[4].is_ascii_hexdigit()
            && s[5] == b'.'
            && s[6].is_ascii_hexdigit()
            && s[7].is_ascii_hexdigit()
            && s[8] == b'.'
            && s[9].is_ascii_hexdigit()
            && s[10].is_ascii_hexdigit()
            && s[11] == b'.'
            && s[12].is_ascii_hexdigit()
            && s[13].is_ascii_hexdigit()
        {
            if let Ok(text) = std::str::from_utf8(s) {
                found.insert(text.to_string());
            }
            i += LEN;
        } else {
            i += 1;
        }
    }
    found.into_iter().collect()
}

/// Immutable VBIOS image with cached SHA-256 identity and original-source provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BiosImage {
    blob: Arc<[u8]>,
    name: String,
    sha256: String,
    source_sha256: String,
    source_path: Option<String>,
}

impl BiosImage {
    /// Constructs a new immutable [`BiosImage`], defaulting `source_sha256` to `sha256` when `None`.
    pub fn new(
        blob: impl Into<Arc<[u8]>>,
        name: impl Into<String>,
        source_sha256: Option<String>,
        source_path: Option<String>,
    ) -> Self {
        let blob: Arc<[u8]> = blob.into();
        let sha256 = sha256_hex(&blob);
        let source_sha256 = source_sha256.unwrap_or_else(|| sha256.clone());
        Self {
            blob,
            name: name.into(),
            sha256,
            source_sha256,
            source_path,
        }
    }

    /// Creates an in-memory [`BiosImage`] from raw bytes and a display `name`.
    pub fn from_bytes(blob: impl AsRef<[u8]>, name: impl Into<String>) -> Self {
        Self::new(Arc::<[u8]>::from(blob.as_ref()), name, None, None)
    }

    /// Creates an in-memory [`BiosImage`] named `"<memory>"`.
    pub fn from_bytes_default(blob: impl AsRef<[u8]>) -> Self {
        Self::from_bytes(blob, "<memory>")
    }

    /// Loads an immutable [`BiosImage`] from disk, recording the canonicalized `source_path`.
    pub fn load(path: impl AsRef<Path>) -> VbiosResult<Self> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|err| VbiosError::io(format!("cannot read ROM: {err}")))?;
        let resolved = fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .into_owned();
        Ok(Self::new(
            Arc::<[u8]>::from(bytes),
            path.to_string_lossy().into_owned(),
            None,
            Some(resolved),
        ))
    }

    /// Produces a derived [`BiosImage`] keeping `source_sha256` and `source_path` provenance.
    pub fn with_bytes(&self, blob: impl Into<Arc<[u8]>>, name: impl Into<String>) -> Self {
        Self::new(blob, name, Some(self.source_sha256.clone()), self.source_path.clone())
    }

    /// Raw image bytes.
    pub fn blob(&self) -> &[u8] {
        &self.blob
    }

    /// Shared immutable handle to the underlying bytes.
    pub fn arc_blob(&self) -> Arc<[u8]> {
        Arc::clone(&self.blob)
    }

    /// Byte length of the image.
    pub fn len(&self) -> usize {
        self.blob.len()
    }

    /// Returns `true` if the image has zero bytes.
    pub fn is_empty(&self) -> bool {
        self.blob.is_empty()
    }

    /// Display name (file path or synthetic label like `"<memory>"`).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Lowercase SHA-256 hex digest of this image's bytes.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Lowercase SHA-256 hex digest of the original source image before edits or normalization.
    pub fn source_sha256(&self) -> &str {
        &self.source_sha256
    }

    /// Alias for [`BiosImage::source_sha256`].
    pub fn original_source_sha256(&self) -> &str {
        &self.source_sha256
    }

    /// Canonical path of the original loaded file, if loaded from disk.
    pub fn source_path(&self) -> Option<&str> {
        self.source_path.as_deref()
    }
}

/// Creates an immutable [`BiosImage`] from raw bytes and a display `name`.
pub fn from_bytes(blob: impl AsRef<[u8]>, name: impl Into<String>) -> BiosImage {
    BiosImage::from_bytes(blob, name)
}

/// Loads an immutable [`BiosImage`] from `path`.
pub fn load(path: impl AsRef<Path>) -> VbiosResult<BiosImage> {
    BiosImage::load(path)
}

/// Structural metadata extracted from a [`BiosImage`] without parsing family-specific tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageMetadata {
    pub schema_version: u32,
    pub file: String,
    pub size: usize,
    pub sha256: String,
    pub source_sha256: String,
    pub versions: Vec<String>,
    pub pci_device: Option<String>,
    pub pci_images: Vec<ImageEntry>,
    pub npds_images: Vec<ImageEntry>,
    pub architecture: ArchitectureReport,
    pub diagnostics: Vec<ScanIssue>,
}

/// Extracts schema-v1 image metadata: scanned PCI/NPDS images, BIOS versions, and architecture gate.
pub fn metadata(image: &BiosImage) -> ImageMetadata {
    let scanned = scan_images(image.blob());
    let devices: Vec<u16> = scanned
        .pci
        .iter()
        .filter(|p| p.vendor == 0x10DE && p.image_type == 0)
        .map(|p| p.device)
        .collect::<BTreeSet<u16>>()
        .into_iter()
        .collect();
    let versions = extract_bios_versions(image.blob());
    let (pci_device, arch) = if devices.len() == 1 {
        let dev = devices[0];
        (Some(format!("10de:{dev:04x}")), architecture(dev, &versions, true))
    } else {
        (None, ArchitectureReport::ambiguous_or_missing())
    };
    ImageMetadata {
        schema_version: 1,
        file: image.name().to_string(),
        size: image.len(),
        sha256: image.sha256().to_string(),
        source_sha256: image.source_sha256().to_string(),
        versions,
        pci_device,
        pci_images: scanned.pci,
        npds_images: scanned.extended,
        architecture: arch,
        diagnostics: scanned.issues,
    }
}

/// Dispatched ROM parser backend for recognized architectures.
#[derive(Debug, Clone)]
pub enum RomBackend {
    Blackwell(BlackwellRom),
    Table(TableRom),
}

impl RomBackend {
    /// Raw image bytes.
    pub fn blob(&self) -> &[u8] {
        match self {
            RomBackend::Blackwell(rom) => rom.blob(),
            RomBackend::Table(rom) => rom.blob(),
        }
    }

    /// Display name of the image.
    pub fn name(&self) -> &str {
        match self {
            RomBackend::Blackwell(rom) => rom.name(),
            RomBackend::Table(rom) => rom.name(),
        }
    }

    /// Schema-v1 format identifier.
    pub fn format_name(&self) -> &'static str {
        match self {
            RomBackend::Blackwell(_) => "gb20x-object-directory-v3",
            RomBackend::Table(_) => "pci-bit-npds-v3x",
        }
    }

    /// Format-level integrity report.
    pub fn integrity(&self) -> serde_json::Value {
        match self {
            RomBackend::Blackwell(rom) => rom.integrity(),
            RomBackend::Table(rom) => rom.integrity(),
        }
    }

    /// Borrows the inner [`BlackwellRom`] when this backend is Blackwell.
    pub fn as_blackwell(&self) -> Option<&BlackwellRom> {
        match self {
            RomBackend::Blackwell(rom) => Some(rom),
            RomBackend::Table(_) => None,
        }
    }

    /// Borrows the inner [`TableRom`] when this backend is Ada, Ampere, or Turing.
    pub fn as_table(&self) -> Option<&TableRom> {
        match self {
            RomBackend::Blackwell(_) => None,
            RomBackend::Table(rom) => Some(rom),
        }
    }
}

/// Validates image boundaries and architecture scope, then dispatches to [`BlackwellRom`] or [`TableRom`].
pub fn backend(image: &BiosImage, require_scope: bool) -> VbiosResult<RomBackend> {
    let info = metadata(image);
    let arch = info.architecture;
    if !info.diagnostics.is_empty() {
        return Err(
            FormatError::with_details("invalid image boundaries", json!({ "issues": info.diagnostics })).into(),
        );
    }
    if require_scope && !arch.in_scope {
        return Err(VbiosError::with_details(
            "UNSUPPORTED_ARCHITECTURE",
            arch.reason.clone(),
            json!({ "architecture": arch }),
        ));
    }
    if require_scope && !arch.bios_family_consistent {
        return Err(VbiosError::with_details(
            "ARCHITECTURE_MISMATCH",
            "PCI architecture and BIOS version family do not agree",
            json!({ "architecture": arch }),
        ));
    }
    match arch.family {
        Family::BlackwellGb20x => Ok(RomBackend::Blackwell(BlackwellRom::parse(
            image.arc_blob(),
            image.name(),
        )?)),
        Family::Ada | Family::Ampere | Family::Turing => Ok(RomBackend::Table(TableRom::parse(
            image.arc_blob(),
            image.name(),
            arch.family,
        )?)),
        Family::Excluded | Family::Unknown => Err(FormatError::new("no supported parser for this architecture").into()),
    }
}
