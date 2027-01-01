//! Power, current, OCP, slot, connector, and Turing battery/D-notifier field resolvers.

mod board_power;
mod evidence;
mod limits;
mod profiles;

pub use board_power::{checksum_layout, power, turing_battery_limits};
pub use limits::{connector_power, connector_sum_power, input_current, output_ocp, power_thresholds, slot_power};
