//! Ada relocation recipe, pinned runtime payload recognition (`ada-relocated-v1`), and
//! experimental general Ada relocation (`ada-relocated-v2`, including laptop `FWSEC_DBG` slot reclamation).

pub mod recipe;
pub mod v1;
pub mod v2;

pub use recipe::{
    classify, derive_pins, derive_regions, falcon_ucodes, fwsec_dbg_slot, general_checks, host_parser, image_body,
    logical_images, logical_view, parse_bit, plan_for, plan_for_with_margin, pointer_sites, relocate_address, render,
    reviewed_pins, scan_references, source_chain, unexpected_signatures, verify_payload, walk_chain, ChainImage,
    FalconTable, FalconUcodeEntry, FwsecDbgSlot, FwsecProof, GeneralChecksReport, LayoutPins, PointerFieldSpec,
    PointerOffsets, ProofChainImage, RecipeBitToken, ReferenceScan, Regions, RelocationError, RelocationPlan,
    RelocationResult, ReviewedInput, ScanCounts, SiteValue, TailArea, VerifyProof, ARCHIVE_SIZE, BANK_SIZE,
    CHAIN_TYPES, CHAIN_TYPES_NO_EFI, DEST_ALIGN, DEST_END_MARGIN, DEST_GAP, DEST_LOW, DEST_TAIL, FALCON_MAX_ENTRIES,
    FALCON_TABLE_LAYOUT, FALCON_V3_FIXED, FWSEC_APP, FWSEC_DBG, FWSEC_PROD, LAPTOP_TABLE, LEGACY_START, PCI_ID,
    POINTER_FIELDS, RECEIVER_LIMIT, REVIEWED_INPUTS, REVIEWED_RESERVED_ZERO_TABLES, REVIEWED_R_LOW, REVIEWED_R_TAIL,
    REVIEWED_VFE, REVIEWED_ZERO_AREA, SCHEMA, TAIL_PAD_COPY, VFE_ENTRY_SIZE,
};
pub use v1::{
    recognize_payload, relocate as relocate_v1, RecognizedAdaPayload, RecognizedIntegrity, RecognizedRepresentation,
    ARCHIVE_SHA256, BANK_SHA256, GSP_BYTES, HOST_SKIP, PAYLOAD_SHA256, PAYLOAD_SIZE, RECIPE_VERSION,
    REPRESENTATION as V1_REPRESENTATION,
};
pub use v2::{
    relocate as relocate_v2, relocate_with_margin as relocate_v2_with_margin, semantic_probes, strip_offsets,
    SemanticProbeError, GSP_LIMIT, PROBES, REPRESENTATION as V2_REPRESENTATION,
};
