//! Core library for offline NVIDIA VBIOS inspection, parsing, normalization, and editing.

pub mod editor;
pub mod errors;
pub mod families;
pub mod rom;

pub use errors::{FormatError, FormatResult, Result, VbiosError, VbiosResult};
pub use families::{architecture, ArchitectureEvidence, ArchitectureReport, Family};
pub use rom::image::{backend, from_bytes, load, metadata, BiosImage, ImageMetadata, RomBackend};
pub use rust_decimal::Decimal;
