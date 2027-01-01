//! Per-format field evidence registry; unvalidated fields stay read-only.

pub mod clocks_fans_adv;
pub mod common;
pub mod power_current;
pub mod voltage;

pub use common::*;

use crate::editor::types::{FieldDescriptor, FieldRegistry, NamedResolver, ResolverOutput};
use crate::errors::VbiosResult;
use crate::rom::image::{BiosImage, RomBackend};
use serde_json::Value;

/// All 28 resolvers registered in the default field registry, in exact Python registration order.
pub const DEFAULT_RESOLVERS: &[NamedResolver] = &[
    NamedResolver {
        name: "checksum_layout",
        resolver: power_current::checksum_layout,
    },
    NamedResolver {
        name: "power",
        resolver: power_current::power,
    },
    NamedResolver {
        name: "turing_battery_limits",
        resolver: power_current::turing_battery_limits,
    },
    NamedResolver {
        name: "voltage",
        resolver: voltage::voltage,
    },
    NamedResolver {
        name: "equation_roles",
        resolver: voltage::equation_roles,
    },
    NamedResolver {
        name: "evaluated_vmin",
        resolver: voltage::evaluated_vmin,
    },
    NamedResolver {
        name: "rail_follow_ov",
        resolver: voltage::rail_follow_ov,
    },
    NamedResolver {
        name: "runtime_voltage_offsets",
        resolver: voltage::runtime_voltage_offsets,
    },
    NamedResolver {
        name: "fixed_voltage",
        resolver: voltage::fixed_voltage,
    },
    NamedResolver {
        name: "output_ocp",
        resolver: power_current::output_ocp,
    },
    NamedResolver {
        name: "slot_power",
        resolver: power_current::slot_power,
    },
    NamedResolver {
        name: "connector_power",
        resolver: power_current::connector_power,
    },
    NamedResolver {
        name: "connector_sum_power",
        resolver: power_current::connector_sum_power,
    },
    NamedResolver {
        name: "input_current",
        resolver: power_current::input_current,
    },
    NamedResolver {
        name: "power_thresholds",
        resolver: power_current::power_thresholds,
    },
    NamedResolver {
        name: "fans",
        resolver: clocks_fans_adv::fans,
    },
    NamedResolver {
        name: "fan_zero_rpm",
        resolver: clocks_fans_adv::fan_zero_rpm,
    },
    NamedResolver {
        name: "fan_closed_loop",
        resolver: clocks_fans_adv::fan_closed_loop,
    },
    NamedResolver {
        name: "fan_zero_rpm_temperatures",
        resolver: clocks_fans_adv::fan_zero_rpm_temperatures,
    },
    NamedResolver {
        name: "fan_zero_rpm_power",
        resolver: clocks_fans_adv::fan_zero_rpm_power,
    },
    NamedResolver {
        name: "dram_offset_points",
        resolver: clocks_fans_adv::dram_offset_points,
    },
    NamedResolver {
        name: "gpc_curve_offset",
        resolver: clocks_fans_adv::gpc_curve_offset,
    },
    NamedResolver {
        name: "memory",
        resolver: clocks_fans_adv::memory,
    },
    NamedResolver {
        name: "max_operating_temperature",
        resolver: clocks_fans_adv::max_operating_temperature,
    },
    NamedResolver {
        name: "factory_clocks",
        resolver: clocks_fans_adv::factory_clocks,
    },
    NamedResolver {
        name: "perf_cf_controllers",
        resolver: clocks_fans_adv::perf_cf_controllers,
    },
    NamedResolver {
        name: "lpwr_features",
        resolver: clocks_fans_adv::lpwr_features,
    },
    NamedResolver {
        name: "unknown_fields",
        resolver: clocks_fans_adv::unknown_fields,
    },
];

/// The 24 reviewed resolvers whose bindings are canonical for bounds, joint checks, and
/// preservation exceptions (exact match to Python `api.REVIEWED_RESOLVERS`).
pub const REVIEWED_RESOLVERS: &[NamedResolver] = &[
    NamedResolver {
        name: "power",
        resolver: power_current::power,
    },
    NamedResolver {
        name: "turing_battery_limits",
        resolver: power_current::turing_battery_limits,
    },
    NamedResolver {
        name: "input_current",
        resolver: power_current::input_current,
    },
    NamedResolver {
        name: "output_ocp",
        resolver: power_current::output_ocp,
    },
    NamedResolver {
        name: "slot_power",
        resolver: power_current::slot_power,
    },
    NamedResolver {
        name: "power_thresholds",
        resolver: power_current::power_thresholds,
    },
    NamedResolver {
        name: "fans",
        resolver: clocks_fans_adv::fans,
    },
    NamedResolver {
        name: "fan_zero_rpm",
        resolver: clocks_fans_adv::fan_zero_rpm,
    },
    NamedResolver {
        name: "fan_closed_loop",
        resolver: clocks_fans_adv::fan_closed_loop,
    },
    NamedResolver {
        name: "fan_zero_rpm_temperatures",
        resolver: clocks_fans_adv::fan_zero_rpm_temperatures,
    },
    NamedResolver {
        name: "fan_zero_rpm_power",
        resolver: clocks_fans_adv::fan_zero_rpm_power,
    },
    NamedResolver {
        name: "connector_power",
        resolver: power_current::connector_power,
    },
    NamedResolver {
        name: "connector_sum_power",
        resolver: power_current::connector_sum_power,
    },
    NamedResolver {
        name: "evaluated_vmin",
        resolver: voltage::evaluated_vmin,
    },
    NamedResolver {
        name: "rail_follow_ov",
        resolver: voltage::rail_follow_ov,
    },
    NamedResolver {
        name: "fixed_voltage",
        resolver: voltage::fixed_voltage,
    },
    NamedResolver {
        name: "dram_offset_points",
        resolver: clocks_fans_adv::dram_offset_points,
    },
    NamedResolver {
        name: "gpc_curve_offset",
        resolver: clocks_fans_adv::gpc_curve_offset,
    },
    NamedResolver {
        name: "max_operating_temperature",
        resolver: clocks_fans_adv::max_operating_temperature,
    },
    NamedResolver {
        name: "factory_clocks",
        resolver: clocks_fans_adv::factory_clocks,
    },
    NamedResolver {
        name: "perf_cf_controllers",
        resolver: clocks_fans_adv::perf_cf_controllers,
    },
    NamedResolver {
        name: "lpwr_features",
        resolver: clocks_fans_adv::lpwr_features,
    },
    NamedResolver {
        name: "rel_clamps",
        resolver: voltage::rel_clamps,
    },
    NamedResolver {
        name: "runtime_voltage_offsets",
        resolver: voltage::runtime_voltage_offsets,
    },
];

/// Builds a [`FieldRegistry`] containing all 28 default resolvers in canonical order.
pub fn default_registry() -> FieldRegistry {
    let mut reg = FieldRegistry::new();
    for &entry in DEFAULT_RESOLVERS {
        reg.register_named(entry);
    }
    reg
}

/// Returns the static slice of canonical reviewed resolvers.
pub fn reviewed_resolvers() -> &'static [NamedResolver] {
    REVIEWED_RESOLVERS
}

/// Resolves all fields, bindings, and diagnostics using the default registry.
pub fn resolve(image: &BiosImage, parser: &RomBackend) -> VbiosResult<ResolverOutput> {
    default_registry().resolve(image, parser)
}

/// Describes all fields and diagnostics of `image` using the default registry.
pub fn describe(image: &BiosImage, parser: &RomBackend) -> VbiosResult<(Vec<FieldDescriptor>, Vec<Value>)> {
    let output = resolve(image, parser)?;
    Ok((output.fields, output.diagnostics))
}
