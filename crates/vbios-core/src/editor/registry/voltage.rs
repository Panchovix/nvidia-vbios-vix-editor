//! Voltage rail, VFE equation role, VMIN, follow-OV, fixed voltage, and runtime hook resolvers.

mod constants;
mod follow_fixed;
mod roles;
mod vmin;

use crate::editor::types::FieldBinding;
use crate::errors::VbiosResult;
use crate::rom::image::{BiosImage, RomBackend};

/// Rail REL ceiling aliases (`nvvdd_rel_max_mv`, `msvdd_rel_max_mv`).
pub fn voltage(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    roles::voltage(image, parser)
}

/// Rail VFE role equations (`*_rel_equation_{max,min}_mv`, `*_alt_equation_max_mv`, `*_ov_equation_max_mv`,
/// `*_vmin_equation_max_mv`, selector indices, and boot voltages).
pub fn equation_roles(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    roles::equation_roles(image, parser)
}

/// Unregistered reviewed subset of [`equation_roles`] returning GB20x/Ada REL clamp pairs with ordering groups.
pub fn rel_clamps(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    roles::rel_clamps(image, parser)
}

/// Evaluated VMIN voltage and VMIN tree fixed-clamp switch (`*_vmin_mv`, `*_vmin_fixed`).
pub fn evaluated_vmin(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    vmin::evaluated_vmin(image, parser)
}

/// XOC-style NVVDD REL/ALT follow-OV switch (`nvvdd_rel_alt_follow_ov`) and flat voltage (`nvvdd_rel_alt_follow_ov_mv`).
pub fn rail_follow_ov(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    follow_fixed::rail_follow_ov(image, parser)
}

/// GB20x runtime voltage-offset hooks (`runtime_voltage_offsets`, mVolt+-compatible).
pub fn runtime_voltage_offsets(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    follow_fixed::runtime_voltage_offsets(image, parser)
}

/// Fixed REL/ALT constant voltages (`*_rel_fixed_mv`, `*_alt_fixed_mv`) across Ada, Ampere, and Turing.
pub fn fixed_voltage(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    follow_fixed::fixed_voltage(image, parser)
}
