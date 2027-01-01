//! Field sections and visibility shared by the GUI and donor ROM import.

use std::collections::BTreeSet;

use serde_json::Value;

pub const FAN_CURVE_UNITS: &[&str] = &["temp_c", "rpm", "pct"];

pub const POWER_KEYS: &[&str] = &[
    "power_max_w",
    "power_default_w",
    "power_min_w",
    "notebook_base_tgp_w",
    "runtime_power_limit_unlock",
    "power_battery_w",
    "power_dnotifier_d2_w",
    "power_dnotifier_d3_w",
    "power_dnotifier_d4_w",
    "power_dnotifier_d5_w",
    "slot_power_max_w",
    "slot_power_rated_w",
    "connector_1_power_max_w",
    "connector_1_power_rated_w",
    "connector_2_power_max_w",
    "connector_2_power_rated_w",
    "connector_3_power_max_w",
    "connector_3_power_rated_w",
    "connector_4_power_max_w",
    "connector_4_power_rated_w",
    "connector_sum_power_max_w",
    "connector_sum_power_rated_w",
    "nvvdd_power_threshold_max_w",
    "nvvdd_power_threshold_rated_w",
    "max_operating_temp_c",
];

pub const VOLTAGE_KEYS: &[&str] = &[
    "nvvdd_rel_equation_max_mv",
    "nvvdd_rel_equation_min_mv",
    "nvvdd_rel_max_mv",
    "nvvdd_rel_fixed_mv",
    "nvvdd_alt_fixed_mv",
    "nvvdd_ov_equation_max_mv",
    "nvvdd_vmin_mv",
    "nvvdd_vmin_fixed",
    "nvvdd_vmin_equation_max_mv",
    "nvvdd_alt_equation_max_mv",
    "nvvdd_rel_alt_follow_ov",
    "nvvdd_rel_alt_follow_ov_mv",
    "msvdd_rel_equation_max_mv",
    "msvdd_rel_equation_min_mv",
    "msvdd_rel_max_mv",
    "msvdd_rel_fixed_mv",
    "msvdd_alt_fixed_mv",
    "msvdd_ov_equation_max_mv",
    "msvdd_vmin_mv",
    "msvdd_vmin_fixed",
    "msvdd_vmin_equation_max_mv",
    "msvdd_alt_equation_max_mv",
    "runtime_voltage_offsets",
];

pub const CLOCKS_KEYS: &[&str] = &[
    "factory_gpc_offset_mhz",
    "factory_memory_offset_mhz",
    "factory_rated_boost_mhz",
    "gpc_curve_offset_mhz",
    "gpc_offset_max_mhz",
    "gpc_offset_min_mhz",
    "memory_offset_max_mhz",
    "memory_offset_min_mhz",
    "xbar_max_table_mhz",
    "xbar_min_table_mhz",
    "sys_max_table_mhz",
    "sys_min_table_mhz",
    "vid_max_table_mhz",
    "vid_min_table_mhz",
    "memory_point_1_follows_offset",
    "memory_point_2_follows_offset",
    "memory_point_3_follows_offset",
    "memory_point_4_follows_offset",
    "memory_point_5_follows_offset",
    "memory_point_6_follows_offset",
    "memory_point_7_follows_offset",
];

pub const CURRENT_KEYS: &[&str] = &[
    "input_current_rated_ma",
    "input_current_max_ma",
    "input_current_policy7_limit_ma",
    "nvvdd_output_ocp_rated_ma",
    "nvvdd_output_ocp_max_ma",
    "msvdd_output_ocp_rated_ma",
    "msvdd_output_ocp_max_ma",
    "slot_current_threshold_rated_ma",
    "slot_current_threshold_max_ma",
    "connector_1_current_threshold_rated_ma",
    "connector_1_current_threshold_max_ma",
    "connector_2_current_threshold_rated_ma",
    "connector_2_current_threshold_max_ma",
    "connector_3_current_threshold_rated_ma",
    "connector_3_current_threshold_max_ma",
    "connector_4_current_threshold_rated_ma",
    "connector_4_current_threshold_max_ma",
];

pub const FANS_KEYS: &[&str] = &[
    "fan_channels",
    "fan_pwm_frequency_hz",
    "fan_1_max_rpm",
    "fan_1_min_rpm",
    "fan_1_max_pct",
    "fan_1_min_pct",
    "fan_1_curve_1_temp_c",
    "fan_1_curve_1_rpm",
    "fan_1_curve_1_pct",
    "fan_1_curve_2_temp_c",
    "fan_1_curve_2_rpm",
    "fan_1_curve_2_pct",
    "fan_1_curve_3_temp_c",
    "fan_1_curve_3_rpm",
    "fan_1_curve_3_pct",
    "fan_2_max_rpm",
    "fan_2_min_rpm",
    "fan_2_max_pct",
    "fan_2_min_pct",
    "fan_2_curve_1_temp_c",
    "fan_2_curve_1_rpm",
    "fan_2_curve_1_pct",
    "fan_2_curve_2_temp_c",
    "fan_2_curve_2_rpm",
    "fan_2_curve_2_pct",
    "fan_2_curve_3_temp_c",
    "fan_2_curve_3_rpm",
    "fan_2_curve_3_pct",
    "fan_3_max_rpm",
    "fan_3_min_rpm",
    "fan_3_max_pct",
    "fan_3_min_pct",
    "fan_3_curve_1_temp_c",
    "fan_3_curve_1_rpm",
    "fan_3_curve_1_pct",
    "fan_3_curve_2_temp_c",
    "fan_3_curve_2_rpm",
    "fan_3_curve_2_pct",
    "fan_3_curve_3_temp_c",
    "fan_3_curve_3_rpm",
    "fan_3_curve_3_pct",
    "fan_4_max_rpm",
    "fan_4_min_rpm",
    "fan_4_max_pct",
    "fan_4_min_pct",
    "fan_4_curve_1_temp_c",
    "fan_4_curve_1_rpm",
    "fan_4_curve_1_pct",
    "fan_4_curve_2_temp_c",
    "fan_4_curve_2_rpm",
    "fan_4_curve_2_pct",
    "fan_4_curve_3_temp_c",
    "fan_4_curve_3_rpm",
    "fan_4_curve_3_pct",
    "fan_extra_1_curve_1_temp_c",
    "fan_extra_1_curve_1_rpm",
    "fan_extra_1_curve_1_pct",
    "fan_extra_1_curve_2_temp_c",
    "fan_extra_1_curve_2_rpm",
    "fan_extra_1_curve_2_pct",
    "fan_extra_1_curve_3_temp_c",
    "fan_extra_1_curve_3_rpm",
    "fan_extra_1_curve_3_pct",
    "fan_extra_2_curve_1_temp_c",
    "fan_extra_2_curve_1_rpm",
    "fan_extra_2_curve_1_pct",
    "fan_extra_2_curve_2_temp_c",
    "fan_extra_2_curve_2_rpm",
    "fan_extra_2_curve_2_pct",
    "fan_extra_2_curve_3_temp_c",
    "fan_extra_2_curve_3_rpm",
    "fan_extra_2_curve_3_pct",
    "fan_extra_3_curve_1_temp_c",
    "fan_extra_3_curve_1_rpm",
    "fan_extra_3_curve_1_pct",
    "fan_extra_3_curve_2_temp_c",
    "fan_extra_3_curve_2_rpm",
    "fan_extra_3_curve_2_pct",
    "fan_extra_3_curve_3_temp_c",
    "fan_extra_3_curve_3_rpm",
    "fan_extra_3_curve_3_pct",
    "fan_extra_4_curve_1_temp_c",
    "fan_extra_4_curve_1_rpm",
    "fan_extra_4_curve_1_pct",
    "fan_extra_4_curve_2_temp_c",
    "fan_extra_4_curve_2_rpm",
    "fan_extra_4_curve_2_pct",
    "fan_extra_4_curve_3_temp_c",
    "fan_extra_4_curve_3_rpm",
    "fan_extra_4_curve_3_pct",
    "fan_extra_5_curve_1_temp_c",
    "fan_extra_5_curve_1_rpm",
    "fan_extra_5_curve_1_pct",
    "fan_extra_5_curve_2_temp_c",
    "fan_extra_5_curve_2_rpm",
    "fan_extra_5_curve_2_pct",
    "fan_extra_5_curve_3_temp_c",
    "fan_extra_5_curve_3_rpm",
    "fan_extra_5_curve_3_pct",
    "fan_extra_6_curve_1_temp_c",
    "fan_extra_6_curve_1_rpm",
    "fan_extra_6_curve_1_pct",
    "fan_extra_6_curve_2_temp_c",
    "fan_extra_6_curve_2_rpm",
    "fan_extra_6_curve_2_pct",
    "fan_extra_6_curve_3_temp_c",
    "fan_extra_6_curve_3_rpm",
    "fan_extra_6_curve_3_pct",
    "fan_extra_7_curve_1_temp_c",
    "fan_extra_7_curve_1_rpm",
    "fan_extra_7_curve_1_pct",
    "fan_extra_7_curve_2_temp_c",
    "fan_extra_7_curve_2_rpm",
    "fan_extra_7_curve_2_pct",
    "fan_extra_7_curve_3_temp_c",
    "fan_extra_7_curve_3_rpm",
    "fan_extra_7_curve_3_pct",
    "fan_zero_rpm",
    "fan_closed_loop",
    "fan_1_zero_rpm_low_temp_c",
    "fan_1_zero_rpm_high_temp_c",
    "fan_2_zero_rpm_low_temp_c",
    "fan_2_zero_rpm_high_temp_c",
    "fan_3_zero_rpm_low_temp_c",
    "fan_3_zero_rpm_high_temp_c",
    "fan_4_zero_rpm_low_temp_c",
    "fan_4_zero_rpm_high_temp_c",
    "fan_extra_1_zero_rpm_low_temp_c",
    "fan_extra_1_zero_rpm_high_temp_c",
    "fan_extra_2_zero_rpm_low_temp_c",
    "fan_extra_2_zero_rpm_high_temp_c",
    "fan_extra_3_zero_rpm_low_temp_c",
    "fan_extra_3_zero_rpm_high_temp_c",
    "fan_extra_4_zero_rpm_low_temp_c",
    "fan_extra_4_zero_rpm_high_temp_c",
    "fan_extra_5_zero_rpm_low_temp_c",
    "fan_extra_5_zero_rpm_high_temp_c",
    "fan_extra_6_zero_rpm_low_temp_c",
    "fan_extra_6_zero_rpm_high_temp_c",
    "fan_extra_7_zero_rpm_low_temp_c",
    "fan_extra_7_zero_rpm_high_temp_c",
    "fan_1_zero_rpm_low_power_w",
    "fan_1_zero_rpm_high_power_w",
    "fan_2_zero_rpm_low_power_w",
    "fan_2_zero_rpm_high_power_w",
    "fan_3_zero_rpm_low_power_w",
    "fan_3_zero_rpm_high_power_w",
    "fan_4_zero_rpm_low_power_w",
    "fan_4_zero_rpm_high_power_w",
    "fan_extra_1_zero_rpm_low_power_w",
    "fan_extra_1_zero_rpm_high_power_w",
    "fan_extra_2_zero_rpm_low_power_w",
    "fan_extra_2_zero_rpm_high_power_w",
    "fan_extra_3_zero_rpm_low_power_w",
    "fan_extra_3_zero_rpm_high_power_w",
    "fan_extra_4_zero_rpm_low_power_w",
    "fan_extra_4_zero_rpm_high_power_w",
    "fan_extra_5_zero_rpm_low_power_w",
    "fan_extra_5_zero_rpm_high_power_w",
    "fan_extra_6_zero_rpm_low_power_w",
    "fan_extra_6_zero_rpm_high_power_w",
    "fan_extra_7_zero_rpm_low_power_w",
    "fan_extra_7_zero_rpm_high_power_w",
];

pub const ADVANCED_KEYS: &[&str] = &[
    "perf_cf_util_policy",
    "perf_cf_gpc_target_pct",
    "perf_cf_gpc_jump_pct",
    "perf_cf_gpc_hysteresis_down",
    "perf_cf_gpc_hysteresis_up",
    "perf_cf_dram_target_pct",
    "perf_cf_dram_jump_pct",
    "perf_cf_dram_hysteresis_down",
    "perf_cf_dram_hysteresis_up",
    "perf_cf_vid_target_pct",
    "perf_cf_vid_jump_pct",
    "perf_cf_vid_hysteresis_down",
    "perf_cf_vid_hysteresis_up",
    "lpwr_gr_power_gating",
    "lpwr_mscg",
    "lpwr_nvdec_gating",
    "lpwr_nvenc_gating",
    "lpwr_ofa_gating",
    "lpwr_nvjpg_gating",
    "lpwr_difr",
    "lpwr_difr_dfpr_idle_ms",
    "lpwr_difr_sw_asr_idle_us",
    "lpwr_difr_cg_idle_us",
    "lpwr_gr_rail_gating",
    "lpwr_gr_rail_gating_idle_us",
];

/// Vertical layout: section order, and field order inside each section.
pub const SECTIONS: &[(&str, &[&str])] = &[
    ("power", POWER_KEYS),
    ("voltage", VOLTAGE_KEYS),
    ("clocks", CLOCKS_KEYS),
    ("current", CURRENT_KEYS),
    ("fans", FANS_KEYS),
    ("advanced", ADVANCED_KEYS),
];

pub const ADVANCED_SECTION: &str = "advanced";

/// `'other'` collects unknown keys; the Advanced section comes after it.
pub const SECTION_NAMES: &[&str] = &["power", "voltage", "clocks", "current", "fans", "other", "advanced"];

/// The sections one ROM can give another: neither `'other'` nor the Advanced section.
pub const IMPORT_SECTION_NAMES: &[&str] = &["power", "voltage", "clocks", "current", "fans"];

/// Read-only placeholders with no VBIOS row behind them.
pub const PLACEHOLDER_KEYS: &[&str] = &["current_limit_a", "ocp_limit_a", "msvdd_rel_max_mv"];

/// Section id for a field key; unknown keys fall back by unit suffix.
pub fn field_section_for_key(key: &str) -> &'static str {
    for &(section, keys) in SECTIONS {
        if keys.contains(&key) {
            return section;
        }
    }
    if key.ends_with("_mv") {
        return "voltage";
    }
    if key.ends_with("_mhz") {
        return "clocks";
    }
    if key.ends_with("_w") {
        return "power";
    }
    if key.ends_with("_ma") || key.ends_with("_a") {
        return "current";
    }
    "other"
}

/// Section id for a field descriptor JSON object; unknown keys fall back by unit suffix.
pub fn field_section(field: &Value) -> &'static str {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    field_section_for_key(key)
}

fn json_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i != 0
            } else if let Some(u) = n.as_u64() {
                u != 0
            } else if let Some(f) = n.as_f64() {
                f != 0.0
            } else {
                true
            }
        }
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Keep equivalent aliases, raw selector bookkeeping and unknown placeholders in details.
pub fn technical_field_keys(report: &Value) -> BTreeSet<String> {
    let fields = match report.get("fields").and_then(Value::as_array) {
        Some(fields) => fields,
        None => return BTreeSet::new(),
    };
    let keys: BTreeSet<&str> = fields
        .iter()
        .filter_map(|f| f.get("key").and_then(Value::as_str))
        .collect();
    let mut hidden = BTreeSet::new();
    for f in fields {
        let Some(key) = f.get("key").and_then(Value::as_str) else {
            continue;
        };
        let alias_hidden = f
            .get("alias_of")
            .and_then(Value::as_str)
            .is_some_and(|target| keys.contains(target));
        let semantics_hidden = matches!(
            f.get("value_semantics").and_then(Value::as_str),
            Some("selector-index" | "stored-boot-voltage" | "unknown")
        );
        let placeholder_hidden = PLACEHOLDER_KEYS.contains(&key)
            && matches!(f.get("current"), None | Some(Value::Null))
            && !json_truthy(f.get("editable"));
        if alias_hidden || semantics_hidden || placeholder_hidden {
            hidden.insert(key.to_string());
        }
    }
    if fields.iter().any(|f| {
        f.get("key").and_then(Value::as_str) == Some("memory_offset_max_mhz") && json_truthy(f.get("editable"))
    }) {
        hidden.insert("dram_max_table_mhz".to_string());
    }
    hidden
}

/// Fields shown only after the user opts in (XOC-style advanced fields).
pub fn opt_in_field_keys(report: &Value) -> BTreeSet<String> {
    let Some(fields) = report.get("fields").and_then(Value::as_array) else {
        return BTreeSet::new();
    };
    fields
        .iter()
        .filter(|f| json_truthy(f.get("opt_in")))
        .filter_map(|f| f.get("key").and_then(Value::as_str).map(ToString::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sections_structure_and_counts() {
        assert_eq!(SECTIONS.len(), 6);
        assert_eq!(
            SECTION_NAMES,
            &["power", "voltage", "clocks", "current", "fans", "other", "advanced"]
        );
        assert_eq!(IMPORT_SECTION_NAMES, &["power", "voltage", "clocks", "current", "fans"]);
        assert_eq!(POWER_KEYS.len(), 25);
        assert_eq!(VOLTAGE_KEYS.len(), 23);
        assert_eq!(CLOCKS_KEYS.len(), 21);
        assert_eq!(CURRENT_KEYS.len(), 17);
        assert_eq!(FANS_KEYS.len(), 163);
        assert_eq!(ADVANCED_KEYS.len(), 25);

        let mut seen = BTreeSet::new();
        for &(_, keys) in SECTIONS {
            for &key in keys {
                assert!(seen.insert(key), "duplicate section key: {key}");
            }
        }
        assert_eq!(seen.len(), 274);
    }

    #[test]
    fn field_section_explicit_and_fallback() {
        assert_eq!(field_section(&json!({"key": "power_max_w"})), "power");
        assert_eq!(field_section(&json!({"key": "nvvdd_vmin_mv"})), "voltage");
        assert_eq!(
            field_section(&json!({"key": "memory_point_7_follows_offset"})),
            "clocks"
        );
        assert_eq!(
            field_section(&json!({"key": "connector_4_current_threshold_max_ma"})),
            "current"
        );
        assert_eq!(
            field_section(&json!({"key": "fan_extra_7_zero_rpm_high_power_w"})),
            "fans"
        );
        assert_eq!(
            field_section(&json!({"key": "lpwr_gr_rail_gating_idle_us"})),
            "advanced"
        );

        assert_eq!(field_section(&json!({"key": "custom_rail_mv"})), "voltage");
        assert_eq!(field_section(&json!({"key": "custom_clock_mhz"})), "clocks");
        assert_eq!(field_section(&json!({"key": "custom_power_w"})), "power");
        assert_eq!(field_section(&json!({"key": "custom_current_ma"})), "current");
        assert_eq!(field_section(&json!({"key": "current_limit_a"})), "current");
        assert_eq!(field_section(&json!({"key": "unknown_flag"})), "other");
    }

    #[test]
    fn technical_and_opt_in_keys() {
        let report = json!({
            "fields": [
                {"key": "power_max_w", "current": 450, "editable": true},
                {"key": "power_alias", "alias_of": "power_max_w", "current": 450, "editable": false},
                {"key": "orphan_alias", "alias_of": "missing_key", "current": 1, "editable": false},
                {"key": "sel_idx", "value_semantics": "selector-index", "current": 3, "editable": false},
                {"key": "boot_v", "value_semantics": "stored-boot-voltage", "current": 800, "editable": false},
                {"key": "unk_f", "value_semantics": "unknown", "current": 0, "editable": false},
                {"key": "current_limit_a", "current": null, "editable": false},
                {"key": "ocp_limit_a", "current": 50, "editable": false},
                {"key": "msvdd_rel_max_mv", "current": null, "editable": true},
                {"key": "memory_offset_max_mhz", "current": 2000, "editable": true},
                {"key": "dram_max_table_mhz", "current": 1000, "editable": false},
                {"key": "notebook_base_tgp_w", "current": 150, "editable": true, "opt_in": true}
            ]
        });
        let tech = technical_field_keys(&report);
        let expected_tech: BTreeSet<String> = [
            "power_alias",
            "sel_idx",
            "boot_v",
            "unk_f",
            "current_limit_a",
            "dram_max_table_mhz",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(tech, expected_tech);

        let opt_in = opt_in_field_keys(&report);
        assert_eq!(opt_in, BTreeSet::from(["notebook_base_tgp_w".to_string()]));
    }
}
