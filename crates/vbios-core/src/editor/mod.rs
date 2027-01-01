//! Offline editor registry, staged editing API, sections, and donor import.

pub mod api;
pub mod registry;
pub mod sections;
pub mod transfer;
pub mod types;

pub use api::{
    edit, edit_with_registry, inspect, inspect_image, inspect_image_with, load, loader_outputs, loader_path, normalize,
    normalize_manifest, plan, plan_with_registry, save, save_loader_payload, save_with_loaders, KNOWN_REPRESENTATIONS,
    LOADER_GSP_LIMIT, REPRESENTATION_ADA_RELOCATED_V1, REPRESENTATION_ADA_RELOCATED_V2,
    REPRESENTATION_AMPERE_RELOCATED_V1, REPRESENTATION_TURING_E0_END_V1,
};
pub use registry::{default_registry, describe, resolve, reviewed_resolvers, DEFAULT_RESOLVERS, REVIEWED_RESOLVERS};
pub use transfer::{import_fields, nothing_to_import_error, CODE_NOTHING_TO_IMPORT, IMPORT_SECTIONS};
pub use types::{
    Binding, CompanionEntry, CompanionWrite, EditResult, Encoding, FieldBinding, FieldBounds, FieldBuilder,
    FieldCapability, FieldChanges, FieldDependency, FieldDescriptor, FieldRegistry, LayoutEntry, LoaderSidecarResult,
    NamedResolver, ResolverFn, ResolverOutput, RuntimeFieldCapability, SavePublication, SaveTarget,
    SaveWithLoadersPublication, StoredValue, UnitMetadata, VbiosFieldCapability, VersionMetadata,
};
