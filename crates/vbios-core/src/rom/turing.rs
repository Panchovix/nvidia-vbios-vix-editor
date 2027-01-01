//! Experimental Turing loader payload ending at the last data image (`turing-e0-end-v1`).
//!
//! Keeps the normalized primary bank up to the end of the last `E0` image, sets the
//! last-image flags in `NPDS+0x15` and `NPDE+0x0A`, repairs that image's additive
//! checksum, and drops the trailing type-`0x70` image and every later bank byte.

use crate::errors::{VbiosError, VbiosResult};
use crate::families::Family;
use crate::rom::structure::{npde, ImageEntry};
use crate::rom::tables::TableRom;

/// Canonical representation name for the Turing end-at-E0 payload.
pub const REPRESENTATION: &str = "turing-e0-end-v1";
/// Bit 7 of `NPDS` byte `0x15` and `NPDE` byte `0x0A`.
pub const LAST_IMAGE: u8 = 0x80;

/// Produces a normalized single-bank Turing payload whose chain ends at its last `E0` image.
///
/// A bank whose chain already ends at an `E0` image is returned up to that image's end.
pub fn e0_end(bank_parser: &TableRom) -> VbiosResult<Vec<u8>> {
    if bank_parser.family() != Family::Turing || bank_parser.chains().len() != 1 {
        return Err(VbiosError::new(
            "UNREVIEWED_RELOCATION_SOURCE",
            format!("{REPRESENTATION} applies only to one Turing bank"),
        ));
    }
    let chain = &bank_parser.chains()[0];
    let tail = chain.last().ok_or_else(|| {
        VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!(
                "{REPRESENTATION} refused: the chain does not end with a type-0x70 image after an E0 image with an NPDE last-image byte"
            ),
        )
    })?;
    if tail.image_type == 0xE0 {
        return Ok(bank_parser.blob()[..tail.end].to_vec());
    }
    if chain.len() < 2 {
        return Err(VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!(
                "{REPRESENTATION} refused: the chain does not end with a type-0x70 image after an E0 image with an NPDE last-image byte"
            ),
        ));
    }
    let last = &chain[chain.len() - 2];
    let mut blob = bank_parser.blob()[..last.end].to_vec();
    let at = if tail.image_type == 0x70 && last.image_type == 0xE0 {
        npde(&blob, last)
    } else {
        None
    };
    let Some(at) = at else {
        return Err(VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!(
                "{REPRESENTATION} refused: the chain does not end with a type-0x70 image after an E0 image with an NPDE last-image byte"
            ),
        ));
    };
    if last.end < 16 || blob[last.end - 16..last.end - 1] != [0xFFu8; 15] {
        return Err(VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!("{REPRESENTATION} refused: the last E0 image lacks the reviewed checksum padding"),
        ));
    }
    let Some(npds_off) = last.npds else {
        return Err(VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!(
                "{REPRESENTATION} refused: the chain does not end with a type-0x70 image after an E0 image with an NPDE last-image byte"
            ),
        ));
    };

    let flags = [npds_off + 0x15, at + 0x0A, last.end - 1];
    blob[flags[0]] |= LAST_IMAGE;
    blob[flags[1]] |= LAST_IMAGE;
    let sum = blob[last.start..last.end]
        .iter()
        .fold(0u8, |acc, &b| acc.wrapping_add(b));
    blob[flags[2]] = blob[flags[2]].wrapping_sub(sum);

    let result = TableRom::parse(blob.clone(), format!("<{REPRESENTATION}>"), Family::Turing).map_err(|exc| {
        VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!("{REPRESENTATION} refused: {exc}"),
        )
    })?;

    let shape = |images: &[ImageEntry]| -> Vec<(u8, usize, usize)> {
        images.iter().map(|p| (p.image_type, p.start, p.end)).collect()
    };
    let source_blob = bank_parser.blob();
    let only_flags_changed = blob
        .iter()
        .enumerate()
        .all(|(i, &b)| b == source_blob[i] || flags.contains(&i));

    if result.chains().len() != 1
        || shape(&result.chains()[0]) != shape(&chain[..chain.len() - 1])
        || !result.chains()[0].last().is_some_and(|img| img.last)
        || !result.integrity_report().valid
        || result.legacy().device != bank_parser.legacy().device
        || !only_flags_changed
    {
        return Err(VbiosError::new(
            "RELOCATION_VERIFICATION_FAILED",
            format!("{REPRESENTATION} refused: the payload chain, integrity or PCI identity differs"),
        ));
    }
    Ok(blob)
}
