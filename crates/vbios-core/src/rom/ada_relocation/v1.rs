//! Closed recognition and conversion of two reviewed AD107 runtime payloads (`ada-relocated-v1`).
//!
//! Conversion requires an exact reviewed source archive or primary bank, replays the pure
//! recipe, and verifies every output byte plus the full output digest.

use crate::errors::{FormatError, FormatResult, VbiosError, VbiosResult};
use crate::rom::ada_relocation::recipe;
use crate::rom::image::sha256_hex;
use crate::rom::structure::{parse_bit, scan_images, ImageEntry};
use crate::rom::tables::ImageChecksum;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Canonical representation name for the pinned AD107 relocated runtime payload.
pub const REPRESENTATION: &str = "ada-relocated-v1";
/// Recipe version tag reported in recognized payload metadata.
pub const RECIPE_VERSION: &str = "ada-relocation-recipe/v1";
/// Reviewed primary bank SHA-256 of the first boot-trial tuple.
pub const BANK_SHA256: &str = "aaf1abb66575d9e36fdf7955d5d86c9b0cf54e3e78dd0d419e0816411c2cb627";
/// Reviewed full archive SHA-256 of the first boot-trial tuple.
pub const ARCHIVE_SHA256: &str = "8d0c8ae2f188cd991feb627a8c7417488af47fa3003fbceec2c4abcc367a4a0a";
/// Reviewed relocated payload SHA-256 of the first boot-trial tuple.
pub const PAYLOAD_SHA256: &str = "cc194a71822cd5cc0c0c7390f7841b72daebcbb268ffec8aeef9036a7558fc50";
/// Reviewed primary bank byte size.
pub const BANK_SIZE: usize = 917_504;
/// Reviewed full archive byte size.
pub const ARCHIVE_SIZE: usize = 2_048_000;
/// Reviewed relocated payload byte size.
pub const PAYLOAD_SIZE: usize = 560_640;
/// Legacy image start offset skipped by the host loader.
pub const HOST_SKIP: usize = 37_888;
/// GSP payload byte count starting from [`HOST_SKIP`].
pub const GSP_BYTES: usize = 522_752;

#[derive(Debug, Clone, Copy)]
struct PinnedVariant {
    payload_sha256: &'static str,
    archive_sha256: &'static str,
    bank_sha256: &'static str,
    hardware_validation: &'static str,
}

const VARIANTS: &[PinnedVariant] = &[
    PinnedVariant {
        payload_sha256: PAYLOAD_SHA256,
        archive_sha256: ARCHIVE_SHA256,
        bank_sha256: BANK_SHA256,
        hardware_validation: "boot trial",
    },
    PinnedVariant {
        payload_sha256: "d2455c82289687a50022465d78c3c3c127ccd4bfb141508588a93bfc5b63e2ae",
        archive_sha256: "4948b4d8f975800432b65733c7270296f47fb3eac086b42dacd895cdf2fec2f0",
        bank_sha256: "fb20a772e21b292b4714f9c395af68c66c8d374c9a373141c9cb435a1c43a4e1",
        hardware_validation: "boot trial, clock-range variant",
    },
];

/// Integrity evidence emitted by [`recognize_payload`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecognizedIntegrity {
    pub valid: bool,
    pub image_checksums: Vec<ImageChecksum>,
    pub pinned_payload_sha256: String,
    pub cryptographic_signature: String,
    pub scope: String,
}

/// Representation metadata emitted by [`recognize_payload`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecognizedRepresentation {
    pub name: String,
    pub recipe_version: String,
    pub reviewed_input_bank_sha256: String,
    pub reviewed_input_archive_sha256: String,
    pub output_sha256: String,
    pub host_skip: usize,
    pub gsp_bytes: usize,
    pub efi_present: bool,
    pub editable: bool,
    pub hardware_validation: String,
    pub scope: String,
}

/// Complete read-only recognition report for a pinned `ada-relocated-v1` runtime payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecognizedAdaPayload {
    pub format: String,
    pub integrity: RecognizedIntegrity,
    pub representation: RecognizedRepresentation,
}

impl RecognizedAdaPayload {
    /// Serializes this report as schema-v1 JSON matching Python's `recognize_payload` dict.
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("RecognizedAdaPayload serialization is infallible")
    }
}

/// Returns format integrity evidence only for the complete pinned `ada-relocated-v1` bytes.
///
/// Mutants, including checksum-correct mutations and alternate IFR prefixes, return `Ok(None)`.
/// Bounds, checksums, PCI identity, and BIT identity are independently rechecked after the digest.
pub fn recognize_payload(blob: &[u8]) -> FormatResult<Option<RecognizedAdaPayload>> {
    if blob.len() != PAYLOAD_SIZE {
        return Ok(None);
    }
    let payload_sha256 = sha256_hex(blob);
    let Some(variant) = VARIANTS.iter().find(|v| v.payload_sha256 == payload_sha256) else {
        return Ok(None);
    };

    let scanned = scan_images(blob);
    let mut ordered: Vec<&ImageEntry> = scanned.pci.iter().chain(scanned.extended.iter()).collect();
    ordered.sort_by_key(|p| p.start);
    let expected = [
        (HOST_SKIP, 64_512usize, 0u8, false),
        (HOST_SKIP + 64_512, 24_576usize, 0xE0u8, false),
        (HOST_SKIP + 89_088, 433_664usize, 0xE0u8, true),
    ];
    let shape: Vec<(usize, usize, u8, bool)> = ordered
        .iter()
        .map(|p| (p.start, p.size, p.image_type, p.last))
        .collect();
    if !scanned.issues.is_empty() || scanned.pci.len() != 1 || scanned.extended.len() != 2 || shape != expected {
        return Err(FormatError::new(
            "pinned Ada relocation lost its reviewed image-chain shape",
        ));
    }
    if (scanned.pci[0].vendor, scanned.pci[0].device) != (0x10DE, 0x28B0)
        || scanned
            .extended
            .iter()
            .any(|p| p.vendor != 0x10DE || (p.device & 0xFF80) != 0x2880)
    {
        return Err(FormatError::new("pinned Ada relocation lost PCI identity"));
    }
    let tokens = parse_bit(blob, &scanned.pci[0])?;
    if tokens.get(&'P').map(|t| t.version) != Some(2) {
        return Err(FormatError::new("pinned Ada relocation lost its BIT identity"));
    }
    let checksums: Vec<ImageChecksum> = ordered
        .iter()
        .map(|p| ImageChecksum {
            start: p.start,
            end: p.end,
            checksum: blob[p.start..p.end].iter().fold(0u8, |acc, &b| acc.wrapping_add(b)),
        })
        .collect();
    if checksums.iter().any(|p| p.checksum != 0) {
        return Err(FormatError::new("pinned Ada relocation image checksum failed"));
    }

    Ok(Some(RecognizedAdaPayload {
        format: REPRESENTATION.to_string(),
        integrity: RecognizedIntegrity {
            valid: true,
            image_checksums: checksums,
            pinned_payload_sha256: payload_sha256.clone(),
            cryptographic_signature: "not verified".to_string(),
            scope: "exact reviewed relocated payload digest, bounded chain, BIT and image checksums".to_string(),
        },
        representation: RecognizedRepresentation {
            name: REPRESENTATION.to_string(),
            recipe_version: RECIPE_VERSION.to_string(),
            reviewed_input_bank_sha256: variant.bank_sha256.to_string(),
            reviewed_input_archive_sha256: variant.archive_sha256.to_string(),
            output_sha256: payload_sha256,
            host_skip: HOST_SKIP,
            gsp_bytes: GSP_BYTES,
            efi_present: false,
            editable: false,
            hardware_validation: variant.hardware_validation.to_string(),
            scope: "exact reviewed AD107 payload; no general Ada or future-driver capacity claim".to_string(),
        },
    }))
}

/// Reproduces the matching reviewed `ada-relocated-v1` payload from a strict normalized input.
///
/// Both the full source pin (archive or primary bank) and the normalized primary bank pin
/// are checked before replaying and verifying the pure recipe.
pub fn relocate(source_blob: &[u8], normalized_bank: &[u8]) -> VbiosResult<Vec<u8>> {
    let source_len = source_blob.len();
    let source_digest = sha256_hex(source_blob);
    let variant = VARIANTS.iter().find(|v| {
        (source_len == ARCHIVE_SIZE && source_digest == v.archive_sha256)
            || (source_len == BANK_SIZE && source_digest == v.bank_sha256)
    });
    let Some(variant) = variant else {
        return Err(VbiosError::new(
            "UNREVIEWED_RELOCATION_SOURCE",
            "ada-relocated-v1 requires the exact reviewed archive or primary bank",
        ));
    };
    if normalized_bank.len() != BANK_SIZE || sha256_hex(normalized_bank) != variant.bank_sha256 {
        return Err(VbiosError::new(
            "UNREVIEWED_RELOCATION_SOURCE",
            "Ada primary bank differs from the reviewed relocation input",
        ));
    }

    let output = (|| -> recipe::RelocationResult<Vec<u8>> {
        let plan = recipe::plan_for(normalized_bank, None)?;
        let out = recipe::render(&plan, normalized_bank)?;
        recipe::verify_payload(normalized_bank, &out, None)?;
        Ok(out)
    })()
    .map_err(|_| {
        VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            "Ada relocation failed complete recipe verification",
        )
    })?;

    if sha256_hex(&output) != variant.payload_sha256 || !matches!(recognize_payload(&output), Ok(Some(_))) {
        return Err(VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            "Ada relocation differs from the exact reviewed runtime payload",
        ));
    }
    Ok(output)
}
