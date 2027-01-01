//! Clocks, DRAM points, GPC curve, thermal, factory clocks, fan curves/zero-RPM, PERF_CF, LPWR,
//! and read-only placeholder field resolvers.

mod advanced;
mod clocks_thermal;
mod fans;

pub use advanced::{lpwr_features, perf_cf_controllers};
pub use clocks_thermal::{
    dram_offset_points, factory_clocks, gpc_curve_offset, max_operating_temperature, memory, unknown_fields,
};
pub use fans::{fan_closed_loop, fan_zero_rpm, fan_zero_rpm_power, fan_zero_rpm_temperatures, fans};
