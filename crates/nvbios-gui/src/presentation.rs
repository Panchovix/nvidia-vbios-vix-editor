//! Framework-free localized presentation of public VBIOS field descriptors, imports, and memory views.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::str::FromStr;

use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{json, Value};

pub use vbios_core::editor::sections::{
    field_section, field_section_for_key, opt_in_field_keys, technical_field_keys, ADVANCED_SECTION,
    IMPORT_SECTION_NAMES, PLACEHOLDER_KEYS, SECTIONS, SECTION_NAMES,
};

use crate::i18n::{Language, Messages};

pub const LPWR_ENABLED_ENTRIES: &str = "enabled-entries";

pub const FIELD_KEYS: &[&str] = &[
    "power_min_w",
    "power_max_w",
    "nvvdd_rel_max_mv",
    "msvdd_rel_max_mv",
    "dram_max_table_mhz",
    "memory_offset_max_mhz",
    "current_limit_a",
    "ocp_limit_a",
    "power_default_w",
    "input_current_rated_ma",
    "input_current_max_ma",
    "gpc_offset_max_mhz",
    "gpc_offset_min_mhz",
    "memory_offset_min_mhz",
    "dram_min_table_mhz",
    "input_current_policy7_limit_ma",
    "slot_power_rated_w",
    "slot_power_max_w",
    "notebook_base_tgp_w",
    "runtime_power_limit_unlock",
    "fan_pwm_frequency_hz",
    "fan_channels",
    "nvvdd_rel_alt_follow_ov",
    "nvvdd_rel_alt_follow_ov_mv",
    "runtime_voltage_offsets",
    "fan_zero_rpm",
    "fan_closed_loop",
    "slot_current_threshold_rated_ma",
    "slot_current_threshold_max_ma",
    "nvvdd_power_threshold_rated_w",
    "nvvdd_power_threshold_max_w",
    "connector_sum_power_max_w",
    "connector_sum_power_rated_w",
    "gpc_curve_offset_mhz",
    "factory_gpc_offset_mhz",
    "factory_memory_offset_mhz",
    "factory_rated_boost_mhz",
    "max_operating_temp_c",
    "perf_cf_util_policy",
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

/// Exact 41 mappings from backend read-only reason text to localization catalog keys.
pub const REASON_KEYS: &[(&str, &str)] = &[
    (
        "generic OCP mapping unknown; reviewed per-rail output ceilings use *_output_ocp_max_ma",
        "reason.generic_ocp",
    ),
    (
        "generic current mapping unknown; the reviewed 12 V input policy uses input_current_*_ma",
        "reason.generic_input",
    ),
    (
        "experimental: policy7 limit linked to the 12 V input policy; it may cap the input current; not hardware-tested; stored value, not a hardware-safe current rating",
        "reason.linked_input",
    ),
    (
        "per-policy units/semantics require independent evidence",
        "reason.policy",
    ),
    ("no validated OCP field mapping", "reason.ocp"),
    (
        "memory domain and MHz/table conversion need independent validation",
        "reason.memory_conversion",
    ),
    (
        "Ada/Ampere memory units and editor variant lack validated evidence",
        "reason.memory",
    ),
    (
        "this recognized single-rail layout exposes only logic/NVVDD",
        "reason.single_rail",
    ),
    (
        "rail name mapping and voltage edit variant lack independent validation",
        "reason.rail",
    ),
    (
        "domain identity and MHz conversion are unvalidated",
        "reason.clock",
    ),
    ("Same field as the MHz control; edit that control.", "table_alias"),
    ("Equivalent representation; use the main control.", "field_alias"),
    (
        "no other fan channel layout is stored in this table, or a stored channel's maximums sit below the extra fan curves",
        "reason.fan_layout",
    ),
    (
        "read-only: the thermal policy entry that holds the maximum operating temperature is disabled on this image (byte 0 = 0, as on XOC-style images), so its temperature is not applied; the editor does not enable it",
        "reason.max_temp_disabled",
    ),
    (
        "read-only: the three temperatures of the thermal policy entry that holds the maximum operating temperature differ on this image; the editor writes them only together",
        "reason.max_temp_unequal",
    ),
    (
        "read-only: the thermal policy entry that holds the maximum operating temperature does not have the reviewed layout (GB20x: entry 0, class 1 with byte 1 = 1; Turing, Ampere and Ada: a class 1 entry that header byte 9 names)",
        "reason.max_temp_unrecognized",
    ),
    (
        "read-only: the thermal policy table of this image names no maximum operating temperature policy (header byte 9 = 0xff, as on XOC-style images), so none is applied; the editor does not add one",
        "reason.max_temp_no_policy",
    ),
    (
        "read-only: this image also stores a lower temperature limit of the same kind that the table header does not name (as on Ampere and Ada laptop images); which one limits the GPU first is not known, so the editor keeps both as stored",
        "reason.max_temp_lower_limit",
    ),
    (
        "read-only: the stored factory offset is not a whole number of MHz, which no reviewed image stores; the driver uses it truncated to whole MHz",
        "reason.factory_offset_fraction",
    ),
    (
        "read-only: the factory clock record or the clocks table of this image does not have the reviewed layout (a record header, or an entry flag other than 0 or 1, that the driver refuses; a clocks table the editor does not read), so the editor keeps the record as stored",
        "reason.factory_unreviewed",
    ),
    (
        "read-only: the rated boost clock of the factory clock record (entry B1); the driver writes it into a performance-state clock entry, and the editor keeps it as stored",
        "reason.factory_boost",
    ),
    (
        "read-only: policy entry 0 of the PERF_CF policy table is not the reviewed utilization policy (type nibble 1, naming controllers 0, 1 and 2)",
        "reason.perf_cf_policy",
    ),
    (
        "read-only: this PERF_CF controller is not the reviewed utilization controller (type 1, or its subclass type 5 except on Turing, its clock domain, a target below its jump threshold and nonzero hysteresis counts)",
        "reason.perf_cf_controller",
    ),
    (
        "read-only: the entries this switch covers are neither all enabled nor all disabled on this image",
        "reason.lpwr_mixed",
    ),
    (
        "read-only: a GR rail gating entry this product enables in stock does not store the reviewed value (0xff, or 0xfe when switched off)",
        "reason.lpwr_gr_rg_unrecognized",
    ),
    (
        "read-only: a GR rail gating entry this image enables does not store the reviewed value (0xff)",
        "reason.lpwr_gr_rg_unrecognized",
    ),
    (
        "read-only: an entry of this feature that this product enables in stock does not store a reviewed value",
        "reason.lpwr_stock_unrecognized",
    ),
    (
        "read-only: an entry of this feature that this image enables does not store a reviewed value",
        "reason.lpwr_stock_unrecognized",
    ),
    (
        "read-only: this feature is enabled on this image, but no reviewed image of this GPU family has this table",
        "reason.lpwr_table_unreviewed",
    ),
    (
        "read-only: the switch this idle time belongs to is read-only on this image",
        "reason.lpwr_time_switch",
    ),
    (
        "read-only: every enabled fan policy entry sets bit 1 of its flag byte (0x32) but only some set bit 2, so zero RPM is on for some entries and off for others (one RTX 3060 and a stock RTX 3090 blower image store 0x13 on their channel entries and 0x07 on their extra curves); neither 0 nor 1 describes that, and the editor changes neither",
        "reason.fan_zero_rpm_mixed",
    ),
    (
        "read-only: a fan policy entry stores no fan-stop block GSP-RM accepts (a nonzero pair at bytes 30..33 with the upper at least the lower, word 44 nonzero and, with byte 46 other than 0xff, dword 38 >= dword 34 and word 42 nonzero; the third entry of the RTX A2000 stores zeros there) and no reviewed template applies, so 1 is not offered",
        "reason.fan_zero_rpm_no_block",
    ),
    (
        "read-only: fan_zero_rpm is read-only on this image (see its reason), so the editor leaves the zero RPM temperatures as stored",
        "reason.fan_zero_rpm_temps_off",
    ),
    (
        "read-only: fan_zero_rpm is read-only on this image (see its reason), so the editor leaves the zero RPM power thresholds as stored",
        "reason.fan_zero_rpm_power_off",
    ),
    (
        "read-only: an active fan cooler row of this image stores byte 0 other than 2, the value of every ROM that ships bit 0 of its fan policy flag bytes (0x32) set; the ASUS XOC and MSI Lightning RTX 5090 images store 1 there with bit 0 clear, and no shipped ROM sets bit 0 with that value, so the editor leaves the control unit as stored; with bit 0 clear a manual percent sets the PWM as a share of the level maximum, and on the one card tested that way the fans followed the level points of the curves, not the speed points (the fan controller code is encrypted, so this is not verified)",
        "reason.fan_closed_loop_cooler",
    ),
    (
        "read-only: a disabled fan channel of this image keeps a copy of an active channel's fan policy entry (curve, zero RPM temperatures and flags), most likely unused, which the editor writes together with its source; a channel count writes every channel's enable bytes, which would disable that copy or turn its channel on, so the count stays as stored",
        "reason.fan_policy_copy",
    ),
    (
        "read-only: this image stores an extra fan curve, which serves every active channel, in the fan policy entry of a disabled fan channel; a channel count writes every channel's enable bytes, which would disable that curve or turn its channel on, so the count stays as stored",
        "reason.fan_low_extra",
    ),
    (
        "read-only: REL and ALT follow OV: set the flat value with nvvdd_rel_alt_follow_ov_mv",
        "reason.follow_ov_clamp",
    ),
    (
        "read-only: REL follows OV: set the flat value with nvvdd_rel_alt_follow_ov_mv",
        "reason.follow_ov_rel_clamp",
    ),
    (
        "read-only while nvvdd_rel_alt_follow_ov is 0: set it to 1, save, open the copy, then set this value",
        "reason.follow_ov_switch_off",
    ),
    (
        "read-only while runtime voltage-offset hooks hold the NVVDD selectors this switch moves: set runtime_voltage_offsets to 0 and save first",
        "reason.follow_ov_hooks",
    ),
];

/// Prefix mappings for read-only reasons on `runtime_voltage_offsets`.
pub const RUNTIME_OFFSETS_REASON_KEYS: &[(&str, &str)] = &[
    (
        "read-only: removing the hooks would leave unused VFE entries before used ones: an edit after them (the GPC curve offset or the flat follow-OV copy) took the next unused entries; set it back first",
        "reason.runtime_offsets_remove_waits",
    ),
    (
        "read-only: the selectors hold an incomplete or foreign set of hooks: ",
        "reason.runtime_offsets_partial",
    ),
];

/// Resolvers whose fields all sit in one section.
pub const RESOLVER_SECTIONS: &[(&str, &str)] = &[
    ("equation_roles", "voltage"),
    ("evaluated_vmin", "voltage"),
    ("fixed_voltage", "voltage"),
    ("rail_follow_ov", "voltage"),
    ("power", "power"),
    ("turing_battery_limits", "power"),
    ("slot_power", "power"),
    ("connector_power", "power"),
    ("connector_sum_power", "power"),
    ("output_ocp", "current"),
    ("input_current", "current"),
    ("memory", "clocks"),
    ("fans", "fans"),
    ("fan_zero_rpm", "fans"),
    ("fan_closed_loop", "fans"),
    ("fan_zero_rpm_temperatures", "fans"),
    ("fan_zero_rpm_power", "fans"),
    ("dram_offset_points", "clocks"),
    ("gpc_curve_offset", "clocks"),
    ("max_operating_temperature", "power"),
    ("factory_clocks", "clocks"),
    ("perf_cf_controllers", "advanced"),
    ("lpwr_features", "advanced"),
];

pub const GATED_FIELD_KEYS: &[&str] = &["notebook_base_tgp_w"];

/// Limits measured through the 12 V input shunts.
pub const SHUNT_KEYS: &[&str] = &[
    "power_min_w",
    "power_default_w",
    "power_max_w",
    "notebook_base_tgp_w",
    "slot_power_rated_w",
    "slot_power_max_w",
    "input_current_rated_ma",
    "input_current_max_ma",
    "input_current_policy7_limit_ma",
    "slot_current_threshold_rated_ma",
    "slot_current_threshold_max_ma",
    "connector_sum_power_max_w",
    "connector_sum_power_rated_w",
    "connector_1_power_max_w",
    "connector_1_power_rated_w",
    "connector_2_power_max_w",
    "connector_2_power_rated_w",
    "connector_3_power_max_w",
    "connector_3_power_rated_w",
    "connector_4_power_max_w",
    "connector_4_power_rated_w",
    "connector_1_current_threshold_max_ma",
    "connector_1_current_threshold_rated_ma",
    "connector_2_current_threshold_max_ma",
    "connector_2_current_threshold_rated_ma",
    "connector_3_current_threshold_max_ma",
    "connector_3_current_threshold_rated_ma",
    "connector_4_current_threshold_max_ma",
    "connector_4_current_threshold_rated_ma",
];

pub const MEMORY_SECTIONS: &[&str] = &["configurations", "bands", "timings", "tables", "board_profile"];
pub const MEMORY_TIMINGS: &[&str] = &["tRC", "tRAS", "tRP", "tRFC", "CL", "tWR"];
pub const PROFILE_COLUMNS: &[&str] = &["B1/0", "B1/1", "B2/0", "B2/1"];

/// Exclusive upper magnitude bound (`1e12`) for editable input numbers.
pub const LARGEST: Decimal = Decimal::from_parts(0xd4a5_1000, 0x0000_00e8, 0, false, 0);
/// Inclusive lower nonzero magnitude bound (`1e-6`) for editable input numbers.
pub const SMALLEST: Decimal = Decimal::from_parts(1, 0, 0, false, 6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberError {
    NotANumber,
    OutOfRange,
}

impl NumberError {
    pub const fn as_key(self) -> &'static str {
        match self {
            Self::NotANumber => "not_a_number",
            Self::OutOfRange => "out_of_range",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryKind {
    Heading,
    Warning,
    Detail,
}

impl SummaryKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Heading => "heading",
            Self::Warning => "warning",
            Self::Detail => "detail",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeDisplayValue {
    Number(Decimal),
    Text(String),
    None,
}

impl ChangeDisplayValue {
    pub fn as_number_text(&self) -> Option<String> {
        match self {
            Self::Number(d) => Some(number_decimal(*d)),
            Self::Text(s) => Some(number_str(s)),
            Self::None => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    pub title: String,
    pub before: ChangeDisplayValue,
    pub after: ChangeDisplayValue,
    pub units: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemoryRow {
    pub band: String,
    pub stock: String,
    pub entry: String,
    pub decoded: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemoryColumnGroup {
    pub heading: String,
    pub rows: Vec<MemoryRow>,
    pub note: Option<String>,
}

// ---------------------------------------------------------------------------
// Internal helpers: JSON truthiness, scalar extraction, key pattern matching
// ---------------------------------------------------------------------------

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

fn value_as_string(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn value_to_decimal_exact(value: &Value) -> Option<Decimal> {
    match value {
        Value::Number(n) => Decimal::from_str(&n.to_string()).ok(),
        Value::String(s) => parse_number(s),
        _ => None,
    }
}

fn value_is_zero_number(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i == 0
            } else if let Some(u) = n.as_u64() {
                u == 0
            } else if let Some(f) = n.as_f64() {
                f == 0.0
            } else {
                false
            }
        }
        Some(Value::Bool(false)) => true,
        _ => false,
    }
}

fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn parse_connector_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("connector_")?;
    if let Some(num) = rest.strip_suffix("_power_max_w") {
        return is_ascii_digits(num).then_some((num, "max"));
    }
    if let Some(num) = rest.strip_suffix("_power_rated_w") {
        return is_ascii_digits(num).then_some((num, "rated"));
    }
    None
}

fn parse_connector_current_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("connector_")?;
    if let Some(num) = rest.strip_suffix("_current_threshold_max_ma") {
        return is_ascii_digits(num).then_some((num, "max"));
    }
    if let Some(num) = rest.strip_suffix("_current_threshold_rated_ma") {
        return is_ascii_digits(num).then_some((num, "rated"));
    }
    None
}

fn parse_fan_key(key: &str) -> Option<(&str, &str, &str)> {
    let rest = key.strip_prefix("fan_")?;
    for (suffix, side, unit) in [
        ("_min_rpm", "min", "rpm"),
        ("_max_rpm", "max", "rpm"),
        ("_min_pct", "min", "pct"),
        ("_max_pct", "max", "pct"),
    ] {
        if let Some(num) = rest.strip_suffix(suffix) {
            if is_ascii_digits(num) {
                return Some((num, side, unit));
            }
        }
    }
    None
}

fn parse_fan_owner(owner: &str) -> Option<(&str, Option<&str>)> {
    if let Some(extra) = owner.strip_prefix("extra_") {
        is_ascii_digits(extra).then_some((owner, Some(extra)))
    } else {
        is_ascii_digits(owner).then_some((owner, None))
    }
}

fn parse_fan_curve_key(key: &str) -> Option<(&str, Option<&str>, &str, &str)> {
    let rest = key.strip_prefix("fan_")?;
    let (prefix, unit) = if let Some(p) = rest.strip_suffix("_temp_c") {
        (p, "temp_c")
    } else if let Some(p) = rest.strip_suffix("_rpm") {
        (p, "rpm")
    } else {
        let p = rest.strip_suffix("_pct")?;
        (p, "pct")
    };
    let (owner_part, point) = prefix.rsplit_once("_curve_")?;
    if point.len() != 1 || !point.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (owner, extra) = parse_fan_owner(owner_part)?;
    Some((owner, extra, point, unit))
}

fn parse_fan_zero_rpm_temp_key(key: &str) -> Option<(&str, Option<&str>, &str)> {
    let rest = key.strip_prefix("fan_")?;
    let (owner_part, side) = if let Some(p) = rest.strip_suffix("_zero_rpm_low_temp_c") {
        (p, "low")
    } else {
        let p = rest.strip_suffix("_zero_rpm_high_temp_c")?;
        (p, "high")
    };
    let (owner, extra) = parse_fan_owner(owner_part)?;
    Some((owner, extra, side))
}

fn parse_fan_zero_rpm_power_key(key: &str) -> Option<(&str, Option<&str>, &str)> {
    let rest = key.strip_prefix("fan_")?;
    let (owner_part, side) = if let Some(p) = rest.strip_suffix("_zero_rpm_low_power_w") {
        (p, "low")
    } else {
        let p = rest.strip_suffix("_zero_rpm_high_power_w")?;
        (p, "high")
    };
    let (owner, extra) = parse_fan_owner(owner_part)?;
    Some((owner, extra, side))
}

fn parse_perf_cf_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("perf_cf_")?;
    let (domain, kind) = if let Some(k) = rest.strip_prefix("gpc_") {
        ("gpc", k)
    } else if let Some(k) = rest.strip_prefix("dram_") {
        ("dram", k)
    } else {
        let k = rest.strip_prefix("vid_")?;
        ("vid", k)
    };
    matches!(kind, "target_pct" | "jump_pct" | "hysteresis_down" | "hysteresis_up").then_some((domain, kind))
}

fn is_memory_point_key(key: &str) -> bool {
    key.strip_prefix("memory_point_")
        .and_then(|s| s.strip_suffix("_follows_offset"))
        .is_some_and(is_ascii_digits)
}

fn is_fan_low_level_key(key: &str) -> bool {
    key.strip_prefix("fan_")
        .and_then(|s| s.strip_suffix("_max_pct"))
        .is_some_and(is_ascii_digits)
}

/// Remove `(?:\s*\(experimental\)|,\s*experimental(?=\)))` and trim, matching Python `_EXPERIMENTAL`.
fn strip_experimental(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut rest = title;
    while !rest.is_empty() {
        // Branch 1: `\s*\(experimental\)`
        let ws_end = rest
            .char_indices()
            .find(|&(_, ch)| !ch.is_whitespace())
            .map_or(rest.len(), |(idx, _)| idx);
        if let Some(after) = rest[ws_end..].strip_prefix("(experimental)") {
            rest = after;
            continue;
        }
        // Branch 2: `,\s*experimental(?=\))`
        if let Some(after_comma) = rest.strip_prefix(',') {
            let cws_end = after_comma
                .char_indices()
                .find(|&(_, ch)| !ch.is_whitespace())
                .map_or(after_comma.len(), |(idx, _)| idx);
            if let Some(after_exp) = after_comma[cws_end..].strip_prefix("experimental") {
                if after_exp.starts_with(')') {
                    rest = after_exp;
                    continue;
                }
            }
        }
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            out.push(ch);
            rest = chars.as_str();
        }
    }
    out.trim().to_string()
}

// ---------------------------------------------------------------------------
// Python-faithful Decimal parsing & formatting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum ParsedDecimal {
    Infinity {
        neg: bool,
    },
    Nan {
        neg: bool,
        signaling: bool,
        payload: String,
    },
    Zero {
        neg: bool,
    },
    Finite {
        neg: bool,
        /// Significant digits starting at first nonzero digit (keeping trailing zeros from input).
        sig_digits: Vec<u8>,
        /// `floor(log10(|x|))` (e.g. `1.0` -> 0, `1e-6` -> -6, `1e12` -> 12).
        adjusted_exp: i128,
    },
}

fn parse_digits_ignoring_underscores(s: &str) -> Option<Vec<u8>> {
    let mut digits = Vec::with_capacity(s.len());
    for b in s.bytes() {
        if b == b'_' {
            continue;
        }
        if b.is_ascii_digit() {
            digits.push(b - b'0');
        } else {
            return None;
        }
    }
    Some(digits)
}

fn parse_py_decimal(input: &str) -> Option<ParsedDecimal> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let (neg, body) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = s.strip_prefix('+') {
        (false, rest)
    } else {
        (false, s)
    };
    if body.is_empty() {
        return None;
    }

    let lower = body.to_ascii_lowercase();
    if lower == "inf" || lower == "infinity" {
        return Some(ParsedDecimal::Infinity { neg });
    }
    if let Some(payload) = lower.strip_prefix("nan") {
        if payload.is_empty() || payload.bytes().all(|b| b.is_ascii_digit()) {
            return Some(ParsedDecimal::Nan {
                neg,
                signaling: false,
                payload: payload.to_string(),
            });
        }
        return None;
    }
    if let Some(payload) = lower.strip_prefix("snan") {
        if payload.is_empty() || payload.bytes().all(|b| b.is_ascii_digit()) {
            return Some(ParsedDecimal::Nan {
                neg,
                signaling: true,
                payload: payload.to_string(),
            });
        }
        return None;
    }

    let (mantissa, exp_part) = match body.find(['e', 'E']) {
        Some(pos) => (&body[..pos], Some(&body[pos + 1..])),
        None => (body, None),
    };

    let exponent: i128 = if let Some(exp_str) = exp_part {
        if exp_str.is_empty() {
            return None;
        }
        let (exp_neg, exp_digits_str) = if let Some(r) = exp_str.strip_prefix('-') {
            (true, r)
        } else if let Some(r) = exp_str.strip_prefix('+') {
            (false, r)
        } else {
            (false, exp_str)
        };
        let exp_digits = parse_digits_ignoring_underscores(exp_digits_str)?;
        if exp_digits.is_empty() {
            return None;
        }
        let mut val: i128 = 0;
        for d in exp_digits {
            val = val.checked_mul(10)?.checked_add(i128::from(d))?;
        }
        if exp_neg {
            -val
        } else {
            val
        }
    } else {
        0
    };

    let (int_digits, frac_digits) = match mantissa.find('.') {
        Some(dot) => {
            let int_str = &mantissa[..dot];
            let frac_str = &mantissa[dot + 1..];
            if frac_str.contains('.') {
                return None;
            }
            let int_d = parse_digits_ignoring_underscores(int_str)?;
            let frac_d = parse_digits_ignoring_underscores(frac_str)?;
            if int_d.is_empty() && frac_d.is_empty() {
                return None;
            }
            (int_d, frac_d)
        }
        None => {
            let int_d = parse_digits_ignoring_underscores(mantissa)?;
            if int_d.is_empty() {
                return None;
            }
            (int_d, Vec::new())
        }
    };

    let int_len = int_digits.len() as i128;
    let mut all_digits = int_digits;
    all_digits.extend(frac_digits);

    let Some(first_nz) = all_digits.iter().position(|&d| d != 0) else {
        return Some(ParsedDecimal::Zero { neg });
    };
    let sig_digits = all_digits[first_nz..].to_vec();
    let adjusted_exp = int_len - 1 - (first_nz as i128) + exponent;
    Some(ParsedDecimal::Finite {
        neg,
        sig_digits,
        adjusted_exp,
    })
}

fn round_sig_digits_half_even(digits: &[u8], precision: usize) -> (Vec<u8>, bool) {
    if digits.len() <= precision {
        return (digits.to_vec(), false);
    }
    let mut out = digits[..precision].to_vec();
    let next = digits[precision];
    let rest_nonzero = digits[precision + 1..].iter().any(|&d| d != 0);
    let round_up = next > 5 || (next == 5 && (rest_nonzero || out[precision - 1] % 2 == 1));
    if !round_up {
        return (out, false);
    }
    let mut carry = 1u8;
    for d in out.iter_mut().rev() {
        let sum = *d + carry;
        if sum >= 10 {
            *d = sum - 10;
            carry = 1;
        } else {
            *d = sum;
            carry = 0;
            break;
        }
    }
    if carry > 0 {
        let mut overflowed = vec![0u8; precision];
        overflowed[0] = 1;
        (overflowed, true)
    } else {
        (out, false)
    }
}

fn format_general_6g(neg: bool, sig_digits: &[u8], adjusted_exp: i128) -> String {
    let (rounded, overflow) = round_sig_digits_half_even(sig_digits, 6);
    let adj = if overflow { adjusted_exp + 1 } else { adjusted_exp };
    let raw_exp = adj - (rounded.len() as i128 - 1);

    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if raw_exp <= 0 && adj >= -6 {
        // Fixed-point format (matches Python Decimal format(d, '.6g')).
        if adj >= 0 {
            let int_count = (adj + 1) as usize;
            for &d in &rounded[..int_count] {
                out.push((b'0' + d) as char);
            }
            if int_count < rounded.len() {
                out.push('.');
                for &d in &rounded[int_count..] {
                    out.push((b'0' + d) as char);
                }
            }
        } else {
            out.push_str("0.");
            let leading_zeros = (-adj - 1) as usize;
            for _ in 0..leading_zeros {
                out.push('0');
            }
            for &d in &rounded {
                out.push((b'0' + d) as char);
            }
        }
    } else {
        // Scientific format: d[.ddd]e[+-]exp
        out.push((b'0' + rounded[0]) as char);
        if rounded.len() > 1 {
            out.push('.');
            for &d in &rounded[1..] {
                out.push((b'0' + d) as char);
            }
        }
        out.push('e');
        if adj >= 0 {
            out.push('+');
            out.push_str(&adj.to_string());
        } else {
            out.push('-');
            out.push_str(&(-adj).to_string());
        }
    }
    out
}

fn parsed_in_range_to_decimal(neg: bool, sig_digits: &[u8], adjusted_exp: i128) -> Option<Decimal> {
    // Strip trailing zeros only past what fits in Decimal's 28 digits if necessary.
    let mut trimmed = sig_digits;
    while trimmed.len() > 1 && trimmed.last() == Some(&0) {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    // Build a plain fixed-point string guaranteed to have -6 <= adjusted_exp < 12.
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    if adjusted_exp >= 0 {
        let int_count = (adjusted_exp + 1) as usize;
        if trimmed.len() <= int_count {
            for &d in trimmed {
                s.push((b'0' + d) as char);
            }
            for _ in trimmed.len()..int_count {
                s.push('0');
            }
        } else {
            for &d in &trimmed[..int_count] {
                s.push((b'0' + d) as char);
            }
            s.push('.');
            // Cap fractional digits so rust_decimal (max 28 digits) succeeds cleanly.
            let max_frac = 28usize.saturating_sub(int_count);
            let frac = &trimmed[int_count..];
            let take = frac.len().min(max_frac);
            for &d in &frac[..take] {
                s.push((b'0' + d) as char);
            }
        }
    } else {
        s.push_str("0.");
        let zeros = (-adjusted_exp - 1) as usize;
        for _ in 0..zeros {
            s.push('0');
        }
        let max_sig = 28usize.saturating_sub(zeros);
        let take = trimmed.len().min(max_sig);
        for &d in &trimmed[..take] {
            s.push((b'0' + d) as char);
        }
    }
    Decimal::from_str(&s).ok()
}

/// `(Ok(Decimal))` for usable input, else `Err(NumberError::NotANumber | OutOfRange)`.
pub fn classify_number(text: &str) -> Result<Decimal, NumberError> {
    let parsed = parse_py_decimal(text).ok_or(NumberError::NotANumber)?;
    match parsed {
        ParsedDecimal::Infinity { .. } | ParsedDecimal::Nan { .. } => Err(NumberError::NotANumber),
        ParsedDecimal::Zero { neg } => {
            let mut z = Decimal::ZERO;
            if neg {
                z.set_sign_negative(true);
            }
            Ok(z)
        }
        ParsedDecimal::Finite {
            neg,
            sig_digits,
            adjusted_exp,
        } => {
            if !(-6..12).contains(&adjusted_exp) {
                return Err(NumberError::OutOfRange);
            }
            parsed_in_range_to_decimal(neg, &sig_digits, adjusted_exp).ok_or(NumberError::OutOfRange)
        }
    }
}

/// `Decimal` for usable user text, or `None`.
pub fn parse_number(text: &str) -> Option<Decimal> {
    classify_number(text).ok()
}

/// Plain number text for a `Decimal`: `600` rather than `600.0`, preserving `-0` and exact fractions.
pub fn number_decimal(amount: Decimal) -> String {
    if amount.is_zero() {
        return if amount.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let abs = amount.abs();
    if abs < SMALLEST || abs >= LARGEST {
        return number_str(&amount.to_string());
    }
    if amount.fract().is_zero() {
        amount.trunc().to_string()
    } else {
        amount.normalize().to_string()
    }
}

/// Plain number text from a string (matching Python `number(str)`): never panics.
pub fn number_str(value: &str) -> String {
    let Some(parsed) = parse_py_decimal(value) else {
        return value.to_string();
    };
    match parsed {
        ParsedDecimal::Infinity { neg } => {
            if neg {
                "-Infinity".to_string()
            } else {
                "Infinity".to_string()
            }
        }
        ParsedDecimal::Nan {
            neg,
            signaling,
            payload,
        } => {
            let sign = if neg { "-" } else { "" };
            let tag = if signaling { "sNaN" } else { "NaN" };
            format!("{sign}{tag}{payload}")
        }
        ParsedDecimal::Zero { neg } => {
            if neg {
                "-0".to_string()
            } else {
                "0".to_string()
            }
        }
        ParsedDecimal::Finite {
            neg,
            sig_digits,
            adjusted_exp,
        } => {
            if !(-6..12).contains(&adjusted_exp) {
                return format_general_6g(neg, &sig_digits, adjusted_exp);
            }
            // Strip trailing zeros for clean plain text.
            let mut trimmed = sig_digits.as_slice();
            while trimmed.len() > 1 && trimmed.last() == Some(&0) {
                trimmed = &trimmed[..trimmed.len() - 1];
            }
            let mut out = String::new();
            if neg {
                out.push('-');
            }
            if adjusted_exp >= 0 {
                let int_count = (adjusted_exp + 1) as usize;
                if trimmed.len() <= int_count {
                    for &d in trimmed {
                        out.push((b'0' + d) as char);
                    }
                    for _ in trimmed.len()..int_count {
                        out.push('0');
                    }
                } else {
                    for &d in &trimmed[..int_count] {
                        out.push((b'0' + d) as char);
                    }
                    out.push('.');
                    for &d in &trimmed[int_count..] {
                        out.push((b'0' + d) as char);
                    }
                }
            } else {
                out.push_str("0.");
                for _ in 0..((-adjusted_exp - 1) as usize) {
                    out.push('0');
                }
                for &d in trimmed {
                    out.push((b'0' + d) as char);
                }
            }
            out
        }
    }
}

/// Plain number text for a JSON value: `None` for `Value::Null`; `True`/`False` for bool; never panics.
pub fn number(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(true) => Some("True".to_string()),
        Value::Bool(false) => Some("False".to_string()),
        Value::Number(n) => Some(number_str(&n.to_string())),
        Value::String(s) => Some(number_str(s)),
        other => Some(other.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Labels, titles, reasons, ordering
// ---------------------------------------------------------------------------

/// Localized label for a field descriptor.
pub fn field_label(field: &Value, language: Language) -> String {
    let text = Messages::new(language);
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    if matches!(key, "input_current_rated_ma" | "input_current_max_ma")
        && field.get("policy_class").and_then(Value::as_str) == Some("hardware-threshold")
    {
        let suffix = &key["input_current_".len()..];
        return text.text(&format!("field.input_threshold_{suffix}")).to_string();
    }
    if FIELD_KEYS.contains(&key) {
        return text.text(&format!("field.{key}")).to_string();
    }
    let advanced = if json_truthy(field.get("opt_in")) {
        "_advanced"
    } else {
        ""
    };
    for (rail, rail_upper) in [("nvvdd", "NVVDD"), ("msvdd", "MSVDD")] {
        if key == format!("{rail}_output_ocp_max_ma") {
            return text.format(&format!("field.output_ocp{advanced}"), &[("rail", rail_upper)]);
        }
        if key == format!("{rail}_output_ocp_rated_ma") {
            return text.format(&format!("field.output_ocp_rated{advanced}"), &[("rail", rail_upper)]);
        }
        if key == format!("{rail}_vmin_mv") {
            return text.format("field.vmin", &[("rail", rail_upper)]);
        }
        if key == format!("{rail}_vmin_fixed") {
            return text.format("field.vmin_fixed", &[("rail", rail_upper)]);
        }
        if key == format!("{rail}_vmin_equation_max_mv") {
            return text.format("field.vmin_slot", &[("rail", rail_upper)]);
        }
        if key == format!("{rail}_rel_equation_min_mv") {
            return text.format("field.rel_floor", &[("rail", rail_upper)]);
        }
        for (role, role_upper) in [("rel", "REL"), ("alt", "ALT"), ("ov", "OV")] {
            if key == format!("{rail}_{role}_equation_max_mv") {
                return text.format("field.equation", &[("role", role_upper), ("rail", rail_upper)]);
            }
            if key == format!("{rail}_{role}_fixed_mv") {
                return text.format(
                    &format!("field.fixed{advanced}"),
                    &[("role", role_upper), ("rail", rail_upper)],
                );
            }
        }
    }
    if let Some((connector, side)) = parse_connector_key(key) {
        return text.format(
            &format!("field.connector_power_{side}{advanced}"),
            &[("connector", connector)],
        );
    }
    if let Some((connector, side)) = parse_connector_current_key(key) {
        return text.format(
            &format!("field.connector_current_threshold_{side}"),
            &[("connector", connector)],
        );
    }
    if let Some((fan, side, unit)) = parse_fan_key(key) {
        return text.format(&format!("field.fan_{side}_{unit}"), &[("fan", fan)]);
    }
    if let Some((owner, extra, point, unit)) = parse_fan_curve_key(key) {
        if let Some(curve) = extra {
            return text.format(
                &format!("field.fan_extra_curve_{unit}"),
                &[("curve", curve), ("point", point)],
            );
        }
        return text.format(&format!("field.fan_curve_{unit}"), &[("fan", owner), ("point", point)]);
    }
    if let Some((owner, extra, side)) = parse_fan_zero_rpm_temp_key(key) {
        if let Some(curve) = extra {
            return text.format(&format!("field.fan_extra_zero_rpm_{side}_temp_c"), &[("curve", curve)]);
        }
        return text.format(&format!("field.fan_zero_rpm_{side}_temp_c"), &[("fan", owner)]);
    }
    if let Some((owner, extra, side)) = parse_fan_zero_rpm_power_key(key) {
        if let Some(curve) = extra {
            return text.format(&format!("field.fan_extra_zero_rpm_{side}_power_w"), &[("curve", curve)]);
        }
        return text.format(&format!("field.fan_zero_rpm_{side}_power_w"), &[("fan", owner)]);
    }
    if let Some((domain, kind)) = parse_perf_cf_key(key) {
        let domain_upper = domain.to_ascii_uppercase();
        return text.format(&format!("field.perf_cf_{kind}"), &[("domain", &domain_upper)]);
    }
    if is_memory_point_key(key) {
        if let Some(mhz) = field.get("memory_mhz").filter(|v| !v.is_null()) {
            let mhz_str = value_as_string(mhz);
            return text.format("field.memory_point_follows_offset", &[("mhz", &mhz_str)]);
        }
    }
    for (domain, domain_upper) in [("xbar", "XBAR"), ("sys", "SYS"), ("vid", "VID")] {
        for side in ["max", "min"] {
            if key == format!("{domain}_{side}_table_mhz") {
                return text.format(&format!("field.clock_domain_{side}"), &[("domain", domain_upper)]);
            }
        }
    }
    field.get("label").and_then(Value::as_str).unwrap_or(key).to_string()
}

/// Localized read-only reason for a field descriptor.
pub fn read_only_reason(field: &Value, language: Language) -> String {
    let text = Messages::new(language);
    let reason = field.get("reason").and_then(Value::as_str);
    if let Some(r) = reason {
        if let Some(&(_, msg_key)) = REASON_KEYS.iter().find(|&&(raw, _)| raw == r) {
            return text.text(msg_key).to_string();
        }
    }
    if field.get("key").and_then(Value::as_str) == Some("runtime_voltage_offsets") {
        if let Some(r) = reason.filter(|r| !r.is_empty()) {
            let matched = RUNTIME_OFFSETS_REASON_KEYS
                .iter()
                .find(|&&(prefix, _)| r.starts_with(prefix))
                .map(|&(_, key)| key);
            if matched.is_some() || language != Language::En {
                return text
                    .text(matched.unwrap_or("reason.runtime_offsets_blocked"))
                    .to_string();
            }
        }
    }
    if field.get("units").and_then(Value::as_str) == Some("flag")
        && field
            .get("vmin_tree")
            .and_then(|t| t.get("state"))
            .and_then(Value::as_str)
            == Some("stock")
    {
        return text.text("reason.vmin_fixed_stock").to_string();
    }
    if language == Language::En {
        if let Some(r) = reason.filter(|r| !r.is_empty()) {
            return r.to_string();
        }
    }
    text.text("reason.generic").to_string()
}

/// Alias for [`read_only_reason`].
pub fn reason_text(field: &Value, language: Language) -> String {
    read_only_reason(field, language)
}

/// Group id for an Advanced section row (`"advanced_perf"` or `"advanced_lpwr"`).
pub fn advanced_group(field: &Value) -> &'static str {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    if key.starts_with("perf_cf_") {
        "advanced_perf"
    } else {
        "advanced_lpwr"
    }
}

/// Short row title and whether to show an experimental badge.
pub fn row_title(field: &Value, language: Language) -> (String, bool) {
    let title = field_label(field, language);
    let short = strip_experimental(&title);
    let experimental = json_truthy(field.get("experimental")) || short != title;
    (short, experimental)
}

/// Fields in display order: `SECTIONS` order first, then original descriptor order (stable sort).
pub fn section_order(fields: &[Value]) -> Vec<Value> {
    let mut rank: BTreeMap<&str, usize> = BTreeMap::new();
    for &(_, keys) in SECTIONS {
        for (i, &key) in keys.iter().enumerate() {
            rank.insert(key, i);
        }
    }
    let fallback_rank = rank.len() + 1;
    let mut ordered = fields.to_vec();
    ordered.sort_by_key(|f| {
        let section = field_section(f);
        let section_idx = SECTION_NAMES
            .iter()
            .position(|&name| name == section)
            .unwrap_or(SECTION_NAMES.len());
        let key = f.get("key").and_then(Value::as_str).unwrap_or("");
        let key_rank = rank.get(key).copied().unwrap_or(fallback_rank);
        (section_idx, key_rank)
    });
    ordered
}

// ---------------------------------------------------------------------------
// Units, scaling, shunts, value text
// ---------------------------------------------------------------------------

fn unit_mapping(units: Option<&str>) -> Option<(&'static str, Decimal)> {
    match units? {
        "table MHz" => Some(("MHz", Decimal::ONE)),
        "mA" => Some(("A", Decimal::new(1, 3))),
        "Hz" => Some(("kHz", Decimal::new(1, 3))),
        "channels" => Some(("", Decimal::ONE)),
        "flag" => Some(("", Decimal::ONE)),
        "C" => Some(("°C", Decimal::ONE)),
        "us" => Some(("µs", Decimal::ONE)),
        "samples" => Some(("", Decimal::ONE)),
        _ => None,
    }
}

/// Units as shown in rows.
pub fn display_units(field: &Value) -> String {
    let raw = field.get("units").and_then(Value::as_str);
    if let Some((shown, _)) = unit_mapping(raw) {
        shown.to_string()
    } else {
        raw.unwrap_or("").to_string()
    }
}

/// Stored value on the row scale, as a `Decimal`; `None` when not a usable number.
pub fn to_display(field: &Value, value: &Value) -> Option<Decimal> {
    if value.is_null() {
        return None;
    }
    let text = value_as_string(value);
    let amount = parse_number(&text)?;
    let factor = unit_mapping(field.get("units").and_then(Value::as_str))
        .map(|(_, f)| f)
        .unwrap_or(Decimal::ONE);
    Some(amount * factor)
}

/// Typed row text back in stored units; text that is not a number passes through unchanged.
pub fn to_stored(field: &Value, text: &str) -> String {
    let Some(amount) = parse_number(text) else {
        return text.to_string();
    };
    let factor = unit_mapping(field.get("units").and_then(Value::as_str))
        .map(|(_, f)| f)
        .unwrap_or(Decimal::ONE);
    number_decimal(amount / factor)
}

/// Row text of a display value: On/Off for a 0/1 flag field (Stock/Off for a `stock-off` switch),
/// Mixed for a flag whose entries disagree (`flag_state == "mixed"`, value `None`), else `number(value)`.
pub fn value_text(field: &Value, value: Option<&Value>, language: Language) -> Option<String> {
    let units = field.get("units").and_then(Value::as_str);
    let is_none = matches!(value, None | Some(Value::Null));
    if units == Some("flag") && is_none && field.get("flag_state").and_then(Value::as_str) == Some("mixed") {
        return Some(Messages::new(language).text("flag_mixed").to_string());
    }
    if units == Some("flag") {
        if let Some(val) = value {
            let flag_bool = match val {
                Value::Bool(b) => Some(*b),
                Value::Number(n) => {
                    let d = Decimal::from_str(&n.to_string()).ok();
                    match d {
                        Some(x) if x == Decimal::ZERO => Some(false),
                        Some(x) if x == Decimal::ONE => Some(true),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(is_on) = flag_bool {
                let on_key = if field.get("switch").and_then(Value::as_str) == Some("stock-off") {
                    "flag_stock"
                } else {
                    "flag_on"
                };
                return Some(
                    Messages::new(language)
                        .text(if is_on { on_key } else { "flag_off" })
                        .to_string(),
                );
            }
        }
    }
    value.and_then(number)
}

/// Helper for `value_text` when the caller already has an `Option<Decimal>`.
pub fn value_text_decimal(field: &Value, value: Option<Decimal>, language: Language) -> Option<String> {
    let units = field.get("units").and_then(Value::as_str);
    if units == Some("flag") && value.is_none() && field.get("flag_state").and_then(Value::as_str) == Some("mixed") {
        return Some(Messages::new(language).text("flag_mixed").to_string());
    }
    if units == Some("flag") {
        if let Some(d) = value {
            if d == Decimal::ZERO || d == Decimal::ONE {
                let on_key = if field.get("switch").and_then(Value::as_str) == Some("stock-off") {
                    "flag_stock"
                } else {
                    "flag_on"
                };
                return Some(
                    Messages::new(language)
                        .text(if d == Decimal::ONE { on_key } else { "flag_off" })
                        .to_string(),
                );
            }
        }
    }
    value.map(number_decimal)
}

fn scaled_value(scale: Option<Decimal>, value: Option<&Value>) -> Option<String> {
    let scale = scale?;
    let val = value.filter(|v| !v.is_null())?;
    let amount = parse_number(&value_as_string(val))?;
    Some(number_decimal(amount * scale))
}

/// Value as Windows tools show it, when that scale differs; else `None`.
pub fn windows_value(field: &Value, value: Option<&Value>) -> Option<String> {
    let scale = match field.get("key").and_then(Value::as_str) {
        Some("memory_offset_max_mhz" | "memory_offset_min_mhz") => Some(Decimal::new(5, 1)),
        _ => None,
    };
    scaled_value(scale, value)
}

/// Value as `nvidia-settings` shows it (the transfer rate), when that scale differs; else `None`.
pub fn linux_value(field: &Value, value: Option<&Value>) -> Option<String> {
    let scale = match field.get("key").and_then(Value::as_str) {
        Some("factory_memory_offset_mhz") => Some(Decimal::from(2)),
        _ => None,
    };
    scaled_value(scale, value)
}

/// True for limits measured through the 12 V input shunts.
pub fn shunt_scaled(field: &Value) -> bool {
    field
        .get("key")
        .and_then(Value::as_str)
        .is_some_and(|key| SHUNT_KEYS.contains(&key))
}

/// About the real amount a display value allows with this shunt multiplier, as text; else `None`.
pub fn shunt_real(field: &Value, value: Option<&Value>, multiplier: Decimal) -> Option<String> {
    let val = value.filter(|v| !v.is_null())?;
    let amount = parse_number(&value_as_string(val))?;
    if !shunt_scaled(field) || multiplier <= Decimal::ONE {
        return None;
    }
    let rounded = (amount * multiplier).round_dp_with_strategy(1, RoundingStrategy::MidpointNearestEven);
    Some(number_decimal(rounded))
}

// ---------------------------------------------------------------------------
// Dependency, fan channel, fan curve hints, and note builders
// ---------------------------------------------------------------------------

/// Why a field that depends on a switch (`depends_on`) is greyed out while the switch is off; `None` otherwise.
pub fn dependency_reason(field: &Value, fields: &BTreeMap<String, Value>, language: Language) -> Option<String> {
    let dependency = field.get("depends_on").filter(|v| v.is_object())?;
    let switch_key = dependency.get("field").and_then(Value::as_str)?;
    let switch = fields.get(switch_key);
    let name = switch
        .map(|s| row_title(s, language).0)
        .unwrap_or_else(|| switch_key.to_string());
    let stock = switch.is_some_and(|s| s.get("switch").and_then(Value::as_str) == Some("stock-off"));
    let msg_key = if stock {
        "reason.depends_on_stock"
    } else {
        "reason.depends_on"
    };
    Some(Messages::new(language).format(msg_key, &[("switch", &name)]))
}

/// One note per row that caps a sum of power channels adding this field's channel.
pub fn summed_cap_notes(field: &Value, fields: &[Value], language: Language) -> Vec<String> {
    let Some(caps) = field
        .get("summed_cap_rows")
        .and_then(Value::as_array)
        .filter(|caps| !caps.is_empty())
    else {
        return Vec::new();
    };
    let text = Messages::new(language);
    let mut connectors: BTreeMap<i64, i64> = BTreeMap::new();
    let mut own: BTreeSet<i64> = BTreeSet::new();
    for f in fields {
        if let (Some(ch), Some(conn)) = (
            f.get("power_channel").and_then(Value::as_i64),
            f.get("connector").and_then(Value::as_i64),
        ) {
            connectors.insert(ch, conn);
        }
        if f.get("key").and_then(Value::as_str) == Some("connector_sum_power_rated_w") {
            if let Some(indices) = f.get("policy_indices").and_then(Value::as_array) {
                for idx in indices.iter().filter_map(Value::as_i64) {
                    own.insert(idx);
                }
            }
        }
    }
    let units = display_units(field);
    let thousand = Decimal::from(1000);
    let mut notes = Vec::with_capacity(caps.len());
    for cap in caps {
        let channels: Vec<i64> = cap
            .get("summed_channels")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let named = channels.iter().all(|c| connectors.contains_key(c));
        let channels_str = channels
            .iter()
            .map(|c| {
                if named {
                    connectors[c].to_string()
                } else {
                    c.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let row = cap.get("row").and_then(Value::as_i64).unwrap_or(0);
        let row_str = row.to_string();
        let rated_d = cap
            .get("rated")
            .and_then(value_to_decimal_exact)
            .unwrap_or(Decimal::ZERO)
            / thousand;
        let max_d = cap
            .get("maximum")
            .and_then(value_to_decimal_exact)
            .unwrap_or(Decimal::ZERO)
            / thousand;
        let rated_str = number_decimal(rated_d);
        let max_str = number_decimal(max_d);
        let key = if named {
            "summed_cap.connectors"
        } else {
            "summed_cap.channels"
        };
        let mut note = text.format(
            key,
            &[
                ("row", &row_str),
                ("channels", &channels_str),
                ("rated", &rated_str),
                ("maximum", &max_str),
                ("units", &units),
            ],
        );
        if own.contains(&row) {
            note.push(' ');
            note.push_str(text.text("summed_cap.raise"));
        }
        notes.push(note);
    }
    notes
}

/// Notes of an editable Ada or GB20x auxiliary connector input limit.
pub fn connector_input_notes(field: &Value, fields: &[Value], language: Language) -> Vec<String> {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    let Some((connector, side)) = parse_connector_key(key) else {
        return Vec::new();
    };
    if field.get("power_input").and_then(Value::as_str) != Some("auxiliary-connector")
        || !json_truthy(field.get("editable"))
    {
        return Vec::new();
    }
    if side == "rated" {
        let ceiling_key = format!("connector_{connector}_power_max_w");
        if fields.iter().any(|f| {
            f.get("key").and_then(Value::as_str) == Some(ceiling_key.as_str()) && json_truthy(f.get("editable"))
        }) {
            return Vec::new();
        }
    }
    let text = Messages::new(language);
    let thousand = Decimal::from(1000);
    let twelve = Decimal::from(12);
    let mut notes = vec![
        text.text("connector_input.rating").to_string(),
        text.text("connector_input.limits").to_string(),
    ];
    for (list_key, msg_key) in [
        ("threshold_rows", "connector_input.threshold"),
        ("current_limit_rows", "connector_input.current_limit"),
    ] {
        if let Some(rows) = field.get(list_key).and_then(Value::as_array) {
            for row in rows {
                let row_str = row.get("row").map(value_as_string).unwrap_or_default();
                let rated = row
                    .get("rated")
                    .and_then(value_to_decimal_exact)
                    .unwrap_or(Decimal::ZERO);
                let amps_str = number_decimal(rated / thousand);
                let watts =
                    (rated * twelve / thousand).round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven);
                let watts_str = number_decimal(watts);
                notes.push(text.format(
                    msg_key,
                    &[("row", &row_str), ("amps", &amps_str), ("watts", &watts_str)],
                ));
            }
        }
    }
    notes
}

/// Notes of a board power field on an Ada ROM whose override profiles follow the 16-pin cable sense pins.
pub fn sense_profile_notes(field: &Value, fields: &[Value], language: Language) -> Vec<String> {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    let Some(profiles) = field.get("override_profiles").filter(|v| json_truthy(Some(v))) else {
        return Vec::new();
    };
    if !matches!(key, "power_max_w" | "power_default_w") {
        return Vec::new();
    }
    let text = Messages::new(language);
    let level = profiles.get("top_sense_level_w").and_then(number).unwrap_or_default();
    let mut notes = vec![text.format("sense_profiles.levels", &[("watts", &level)])];
    if key == "power_max_w" {
        notes.push(text.format("sense_profiles.past_top", &[("watts", &level)]));
        let rated = fields
            .iter()
            .find(|f| f.get("key").and_then(Value::as_str) == Some("input_current_rated_ma"))
            .and_then(|f| f.get("current"))
            .filter(|v| !v.is_null());
        if let Some(rated_val) = rated {
            if let Some(rated_d) = value_to_decimal_exact(rated_val) {
                let amps = rated_d / Decimal::from(1000);
                let amps_str = number_decimal(amps);
                let watts = (amps * Decimal::from(12)).round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven);
                let watts_str = number_decimal(watts);
                notes.push(text.format(
                    "sense_profiles.input_current",
                    &[("amps", &amps_str), ("watts", &watts_str)],
                ));
            }
        }
    }
    notes
}

/// Note of a GB20x desktop ceiling whose fixed board policies 2/7 hold another rated value.
pub fn fixed_rated_notes(field: &Value, language: Language) -> Vec<String> {
    if field.get("key").and_then(Value::as_str) != Some("power_max_w") {
        return Vec::new();
    }
    let Some(rated) = field.get("fixed_policy_rated_w").filter(|v| !v.is_null()) else {
        return Vec::new();
    };
    let watts = number(rated).unwrap_or_default();
    let ceiling = field.get("current").and_then(number).unwrap_or_default();
    vec![Messages::new(language).format("fixed_rated.ceiling", &[("watts", &watts), ("ceiling", &ceiling)])]
}

/// Notes for notebook TGP fields.
pub fn notebook_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    if !json_truthy(field.get("notebook_tgp")) {
        return Vec::new();
    }
    let text = Messages::new(language);
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    if family == Some("ada") && key == "notebook_base_tgp_w" {
        return vec![text.text("notebook.ada_base_tgp").to_string()];
    }
    if !family.unwrap_or("").starts_with("blackwell") {
        return Vec::new();
    }
    match key {
        "power_max_w" => vec![text.text("notebook.ceiling").to_string()],
        "power_default_w" => vec![text.text("notebook.default").to_string()],
        "notebook_base_tgp_w" => vec![text.text("notebook.base_tgp").to_string()],
        _ => Vec::new(),
    }
}

/// Notes of the runtime power limit switch (`runtime_power_limit_unlock`).
pub fn runtime_limit_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    if field.get("key").and_then(Value::as_str) != Some("runtime_power_limit_unlock") {
        return Vec::new();
    }
    let text = Messages::new(language);
    let tested = if family == Some("turing") {
        "runtime_limit.turing"
    } else {
        "runtime_limit.untested"
    };
    let precedent = if family.unwrap_or("").starts_with("blackwell") {
        "runtime_limit.gb20x"
    } else {
        "runtime_limit.r525"
    };
    vec![
        text.text("runtime_limit.note").to_string(),
        text.text(tested).to_string(),
        text.text(precedent).to_string(),
    ]
}

/// Notes of the runtime voltage-offset hook switch (`runtime_voltage_offsets`).
pub fn runtime_offsets_notes(field: &Value, language: Language) -> Vec<String> {
    if field.get("key").and_then(Value::as_str) != Some("runtime_voltage_offsets") {
        return Vec::new();
    }
    let text = Messages::new(language);
    let mut notes = vec![text.text("runtime_offsets.note").to_string()];
    if let Some(dirty) = field
        .get("runtime_hooks")
        .and_then(|h| h.get("dirty"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
    {
        let entries = dirty.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        notes.push(text.format("runtime_offsets.dirty", &[("entries", &entries)]));
    }
    notes
}

/// Note of the editable Ampere NVVDD output current limit (opt-in, row 13).
pub fn output_current_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    if family != Some("ampere")
        || !json_truthy(field.get("opt_in"))
        || !json_truthy(field.get("editable"))
        || !matches!(key, "nvvdd_output_ocp_max_ma" | "nvvdd_output_ocp_rated_ma")
    {
        return Vec::new();
    }
    vec![Messages::new(language).text("output_ocp.ampere").to_string()]
}

/// Note of an editable idle power switch on a product whose stock entries are not reviewed.
pub fn lpwr_notes(field: &Value, language: Language) -> Vec<String> {
    if field.get("lpwr_coverage").and_then(Value::as_str) != Some(LPWR_ENABLED_ENTRIES)
        || !json_truthy(field.get("editable"))
    {
        return Vec::new();
    }
    vec![Messages::new(language).text("lpwr.enabled_entries").to_string()]
}

/// True for a VMIN field whose stock value is set per chip (`vmin_tree` in its stock state).
pub fn per_chip(field: &Value) -> bool {
    matches!(field.get("current"), None | Some(Value::Null))
        && field
            .get("vmin_tree")
            .and_then(|t| t.get("state"))
            .and_then(Value::as_str)
            == Some("stock")
}

/// Notes of an editable VMIN field on a tree root or per-chip equation (`vmin_tree`), and of its switch.
pub fn vmin_tree_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    let Some(tree) = field.get("vmin_tree").filter(|v| json_truthy(Some(v))) else {
        return Vec::new();
    };
    if !json_truthy(field.get("editable")) {
        return Vec::new();
    }
    let text = Messages::new(language);
    if field.get("units").and_then(Value::as_str) == Some("flag") {
        return vec![text.text("vmin_tree.switch").to_string()];
    }
    let mut shape = if tree.get("kind").and_then(Value::as_str) == Some("per-chip") {
        if let Some(clamp) = tree
            .get("stock_clamp_mv")
            .and_then(Value::as_array)
            .filter(|a| a.len() == 2)
        {
            let low = number(&clamp[0]).unwrap_or_default();
            let high = number(&clamp[1]).unwrap_or_default();
            text.format("vmin_tree.per_chip", &[("low", &low), ("high", &high)])
        } else {
            text.text("vmin_tree.tree").to_string()
        }
    } else {
        text.text("vmin_tree.tree").to_string()
    };
    if family == Some("blackwell-gb20x") {
        shape.push(' ');
        shape.push_str(text.text("vmin_tree.step"));
    }
    vec![shape, text.text("vmin_tree.risk").to_string()]
}

/// Notes of the VMIN field on an Ada ROM where a constant shares the VMIN equation (`vfe_clone`).
pub fn vmin_clone_notes(field: &Value, language: Language) -> Vec<String> {
    let Some(clone) = field.get("vfe_clone").filter(|v| json_truthy(Some(v))) else {
        return Vec::new();
    };
    let text = Messages::new(language);
    let stock_mv = clone
        .get("stock_mv")
        .and_then(value_to_decimal_exact)
        .unwrap_or(Decimal::ZERO);
    let constant_mv = clone
        .get("constant_mv")
        .and_then(value_to_decimal_exact)
        .unwrap_or(Decimal::ZERO);
    let floor = number_decimal(stock_mv + constant_mv);
    let mhz = clone.get("idle_memory_mhz").and_then(number).unwrap_or_default();
    let constant = clone.get("constant_mv").and_then(number).unwrap_or_default();
    vec![
        text.format(
            "vmin_clone.memory",
            &[("mhz", &mhz), ("floor", &floor), ("constant", &constant)],
        ),
        text.text("vmin_clone.risk").to_string(),
    ]
}

/// Notes of an editable `fan_zero_rpm` switch.
pub fn fan_stop_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    if field.get("key").and_then(Value::as_str) != Some("fan_zero_rpm") || !json_truthy(field.get("editable")) {
        return Vec::new();
    }
    let text = Messages::new(language);
    let mut notes = Vec::new();
    let template = field.get("fan_stop_template").filter(|v| json_truthy(Some(v)));
    if let Some(tpl) = template {
        let pairs = tpl
            .get("entries")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .map(|e| {
                        let low = e.get("low_c").and_then(number).unwrap_or_default();
                        let high = e.get("high_c").and_then(number).unwrap_or_default();
                        format!("{low}/{high}")
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let donor = tpl.get("donor").and_then(Value::as_str).unwrap_or("");
        notes.push(text.format("fan_stop.template", &[("donor", donor), ("pairs", &pairs)]));
        notes.push(text.text("fan_stop.blower").to_string());
    } else if value_is_zero_number(field.get("current")) {
        notes.push(text.text("fan_stop.off").to_string());
    }
    if json_truthy(field.get("channel_bit4_clear")) {
        notes.push(text.text("fan_stop.bit4").to_string());
    }
    if let Some(flats) = field.get("zero_rpm_flat_pairs").and_then(Value::as_array) {
        for flat in flats {
            let flat_field = json!({"key": flat.get("field").and_then(Value::as_str).unwrap_or("")});
            let flat_title = row_title(&flat_field, language).0;
            let value = flat.get("temp_c").and_then(number).unwrap_or_default();
            notes.push(text.format("fan_stop.flat", &[("field", &flat_title), ("value", &value)]));
        }
    }
    if let Some(copies) = field.get("fan_policy_copies").and_then(Value::as_array) {
        for copy in copies {
            let fan = (copy.get("copy_of").and_then(Value::as_i64).unwrap_or(0) + 1).to_string();
            notes.push(text.format("fan_stop.copy", &[("fan", &fan)]));
        }
    }
    if template.is_none() && matches!(family, Some("ada" | "ampere")) {
        notes.push(text.text("fan_stop.untested").to_string());
    }
    notes.push(text.text("fan_stop.manual").to_string());
    notes
}

/// Hint key for a fan channel count refused by `ZERO_RPM_ABOVE_CURVE`.
pub fn zero_rpm_channels_hint(channel_count: Option<&str>) -> Option<&'static str> {
    match channel_count? {
        "separate-edits" => Some("zero_rpm_channels_hint"),
        "none" => Some("zero_rpm_channels_locked_hint"),
        _ => None,
    }
}

/// Notes of an editable fan control unit switch (`fan_closed_loop`).
pub fn fan_control_notes(field: &Value, language: Language) -> Vec<String> {
    if field.get("key").and_then(Value::as_str) != Some("fan_closed_loop") || !json_truthy(field.get("editable")) {
        return Vec::new();
    }
    let text = Messages::new(language);
    let mut notes = Vec::new();
    if value_is_zero_number(field.get("current")) {
        notes.push(text.text("fan_control.open_loop").to_string());
    }
    notes.push(text.text("fan_control.risk").to_string());
    notes
}

/// Note of an editable GB20x fan maximum level.
pub fn fan_level_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    if family != Some("blackwell-gb20x") || !json_truthy(field.get("editable")) || !is_fan_low_level_key(key) {
        return Vec::new();
    }
    vec![Messages::new(language).text("fan_level.low").to_string()]
}

/// Note of a fan speed minimum stored above the ROM's speed-table value.
pub fn fan_minimum_notes(field: &Value, language: Language) -> Vec<String> {
    if field.get("value_semantics").and_then(Value::as_str) != Some("stored-fan-minimum-speed")
        || !json_truthy(field.get("editable"))
    {
        return Vec::new();
    }
    let Some(max_val) = field
        .get("bounds")
        .and_then(|b| b.get("maximum"))
        .filter(|v| !v.is_null())
    else {
        return Vec::new();
    };
    let (Some(current_d), Some(max_d)) = (
        field.get("current").and_then(value_to_decimal_exact),
        value_to_decimal_exact(max_val),
    ) else {
        return Vec::new();
    };
    if current_d <= max_d {
        return Vec::new();
    }
    let max_str = value_as_string(max_val);
    vec![Messages::new(language).format("fan_minimum.lower_only", &[("maximum", &max_str)])]
}

/// Combined power-section notes for a field (matching GUI order).
pub fn power_notes(field: &Value, fields: &[Value], family: Option<&str>, language: Language) -> Vec<String> {
    let mut notes = summed_cap_notes(field, fields, language);
    notes.extend(connector_input_notes(field, fields, language));
    notes.extend(sense_profile_notes(field, fields, language));
    notes.extend(fixed_rated_notes(field, language));
    notes.extend(notebook_notes(field, family, language));
    notes.extend(runtime_limit_notes(field, family, language));
    notes
}

/// Combined voltage-section notes for a field (matching GUI order).
pub fn voltage_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    let mut notes = runtime_offsets_notes(field, language);
    notes.extend(vmin_clone_notes(field, language));
    notes.extend(vmin_tree_notes(field, family, language));
    notes
}

/// Combined fan-section notes for a field (matching GUI order).
pub fn fan_notes(field: &Value, family: Option<&str>, language: Language) -> Vec<String> {
    let mut notes = fan_stop_notes(field, family, language);
    notes.extend(fan_control_notes(field, language));
    notes.extend(fan_level_notes(field, family, language));
    notes.extend(fan_minimum_notes(field, language));
    notes
}

/// All notes for a field descriptor in exact GUI row order.
pub fn field_notes(field: &Value, fields: &[Value], family: Option<&str>, language: Language) -> Vec<String> {
    let mut notes = summed_cap_notes(field, fields, language);
    notes.extend(connector_input_notes(field, fields, language));
    notes.extend(sense_profile_notes(field, fields, language));
    notes.extend(fixed_rated_notes(field, language));
    notes.extend(notebook_notes(field, family, language));
    notes.extend(runtime_limit_notes(field, family, language));
    notes.extend(runtime_offsets_notes(field, language));
    notes.extend(output_current_notes(field, family, language));
    notes.extend(lpwr_notes(field, language));
    notes.extend(vmin_clone_notes(field, language));
    notes.extend(vmin_tree_notes(field, family, language));
    notes.extend(fan_stop_notes(field, family, language));
    notes.extend(fan_control_notes(field, language));
    notes.extend(fan_level_notes(field, family, language));
    notes.extend(fan_minimum_notes(field, language));
    notes
}

/// Explain curve points blocking a fan limit, using all pending stored values.
pub fn fan_curve_hint(field: &Value, fields: &[Value], values: &BTreeMap<String, Value>, language: Language) -> String {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    let Some((_, side, unit)) = parse_fan_key(key) else {
        return String::new();
    };
    let Some(channel) = field.get("fan_channel").and_then(Value::as_i64) else {
        return String::new();
    };
    let raw_amount = values.get(key).or_else(|| field.get("current"));
    let Some(amount) = raw_amount
        .filter(|v| !v.is_null())
        .and_then(|v| parse_number(&value_as_string(v)))
    else {
        return String::new();
    };
    let bounds = field.get("bounds");
    let lower = bounds
        .and_then(|b| b.get("encoding_minimum"))
        .filter(|v| !v.is_null())
        .and_then(|v| parse_number(&value_as_string(v)));
    let upper = bounds
        .and_then(|b| b.get("encoding_maximum"))
        .filter(|v| !v.is_null())
        .and_then(|v| parse_number(&value_as_string(v)));
    if lower.is_some_and(|l| amount < l) || upper.is_some_and(|u| amount > u) {
        return String::new();
    }
    let mut blocked: Vec<(&Value, Decimal)> = Vec::new();
    for curve in fields {
        let curve_key = curve.get("key").and_then(Value::as_str).unwrap_or("");
        let Some((_, _, _, curve_unit)) = parse_fan_curve_key(curve_key) else {
            continue;
        };
        if curve_unit != unit {
            continue;
        }
        let in_rows = curve
            .get("fan_rows")
            .and_then(Value::as_array)
            .is_some_and(|rows| rows.iter().filter_map(Value::as_i64).any(|r| r == channel));
        if !in_rows {
            continue;
        }
        if side == "min" && curve.get("fan_channel").and_then(Value::as_i64) != Some(channel) {
            continue;
        }
        let raw_val = values.get(curve_key).or_else(|| curve.get("current"));
        let Some(val) = raw_val
            .filter(|v| !v.is_null())
            .and_then(|v| parse_number(&value_as_string(v)))
        else {
            continue;
        };
        let is_blocking = if side == "min" { val < amount } else { val > amount };
        if is_blocking {
            blocked.push((curve, val));
        }
    }
    if blocked.is_empty() {
        return String::new();
    }
    let text = Messages::new(language);
    let readonly: Vec<&Value> = blocked
        .iter()
        .filter(|(c, _)| !json_truthy(c.get("editable")))
        .map(|(c, _)| *c)
        .collect();
    if !readonly.is_empty() {
        let points = readonly
            .iter()
            .map(|c| row_title(c, language).0)
            .collect::<Vec<_>>()
            .join("; ");
        return text.format("fan_curve_readonly_hint", &[("points", &points)]);
    }
    let bound = if side == "min" {
        blocked.iter().map(|(_, v)| *v).min().unwrap()
    } else {
        blocked.iter().map(|(_, v)| *v).max().unwrap()
    };
    let factor = unit_mapping(field.get("units").and_then(Value::as_str))
        .map(|(_, f)| f)
        .unwrap_or(Decimal::ONE);
    let shown_bound = number_decimal(bound * factor);
    let units = display_units(field);
    let points = blocked
        .iter()
        .map(|(c, _)| row_title(c, language).0)
        .collect::<Vec<_>>()
        .join("; ");
    text.format(
        &format!("fan_curve_{side}_hint"),
        &[("value", &shown_bound), ("units", &units), ("points", &points)],
    )
}

/// `{section: note}` for the sections a failed resolver left incomplete.
pub fn unsupported_notes(report: &Value, language: Language) -> BTreeMap<&'static str, String> {
    let text = Messages::new(language);
    let mut notes = BTreeMap::new();
    if let Some(diagnostics) = report.get("diagnostics").and_then(Value::as_array) {
        for diag in diagnostics {
            if let Some(resolver) = diag.get("resolver").and_then(Value::as_str) {
                if let Some(&(_, section)) = RESOLVER_SECTIONS.iter().find(|&&(r, _)| r == resolver) {
                    notes.insert(section, text.text("section.unsupported").to_string());
                }
            }
        }
    }
    notes
}

// ---------------------------------------------------------------------------
// Preview & change list
// ---------------------------------------------------------------------------

/// Preview pairs without technical fields or unrequested gated fields.
pub fn primary_preview(
    report: &Value,
    after_report: Option<&Value>,
    preview: &[(Option<Value>, Option<Value>)],
    changes: &BTreeSet<String>,
) -> Vec<(Option<Value>, Option<Value>)> {
    let hidden = technical_field_keys(report);
    let added = after_report.map(technical_field_keys).unwrap_or_default();
    let mut pairs = Vec::new();
    for (before, after) in preview {
        let Some(key) = before
            .as_ref()
            .or(after.as_ref())
            .and_then(|f| f.get("key"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let excluded = if before.is_some() {
            hidden.contains(key)
        } else {
            added.contains(key)
        };
        if excluded {
            continue;
        }
        if (before.is_none() || after.is_none()) && GATED_FIELD_KEYS.contains(&key) && !changes.contains(key) {
            continue;
        }
        pairs.push((before.clone(), after.clone()));
    }
    pairs
}

/// Display value for the change list: On/Off for a flag field, `'per chip'` for a VMIN set per chip.
pub fn change_value(field: &Value, amount: Option<Decimal>, language: Language) -> ChangeDisplayValue {
    if amount.is_none() && per_chip(field) {
        return ChangeDisplayValue::Text(Messages::new(language).text("per_chip_value").to_string());
    }
    if field.get("units").and_then(Value::as_str) == Some("flag") {
        match value_text_decimal(field, amount, language) {
            Some(s) => ChangeDisplayValue::Text(s),
            None => ChangeDisplayValue::None,
        }
    } else {
        match amount {
            Some(d) => ChangeDisplayValue::Number(d),
            None => ChangeDisplayValue::None,
        }
    }
}

/// Change-list rows `(title, before, after, units)` for `(before, after)` descriptor pairs.
pub fn change_rows(pairs: &[(Option<Value>, Option<Value>)], language: Language) -> Vec<ChangeRow> {
    let text = Messages::new(language);
    let mut rows = Vec::with_capacity(pairs.len());
    for (before, after) in pairs {
        let Some(field) = before.as_ref().or(after.as_ref()) else {
            continue;
        };
        let title = row_title(field, language).0;
        let mut units = display_units(field);
        let mut old = match before {
            None => ChangeDisplayValue::Text(text.text("change.not_used").to_string()),
            Some(side) => {
                let disp = side.get("current").and_then(|c| to_display(side, c));
                change_value(side, disp, language)
            }
        };
        let new = match after {
            None => ChangeDisplayValue::Text(text.text("change.not_used").to_string()),
            Some(side) => {
                let disp = side.get("current").and_then(|c| to_display(side, c));
                change_value(side, disp, language)
            }
        };
        if after.is_none() {
            let old_text = old.as_number_text().unwrap_or_else(|| "None".to_string());
            let combined = format!("{old_text} {units}").trim().to_string();
            old = ChangeDisplayValue::Text(combined);
            units = String::new();
        }
        rows.push(ChangeRow {
            title,
            before: old,
            after: new,
            units,
        });
    }
    rows
}

/// Why a fan channel's row is greyed out when `fan_channels` count leaves that channel off; `None` otherwise.
pub fn fan_channel_reason(
    field: &Value,
    channels: Option<&Value>,
    count: Option<Decimal>,
    language: Language,
) -> Option<String> {
    let channel = field.get("fan_channel").and_then(Value::as_i64)?;
    let count = count?;
    let bounds = channels.and_then(|c| c.get("bounds"))?;
    let low = bounds.get("minimum").and_then(value_to_decimal_exact)?;
    let high = bounds.get("maximum").and_then(value_to_decimal_exact)?;
    if count < low || count > high || !count.fract().is_zero() || Decimal::from(channel) < count {
        return None;
    }
    let count_str = number_decimal(count);
    let fan_str = (channel + 1).to_string();
    Some(Messages::new(language).format("reason.fan_channel_off", &[("count", &count_str), ("fan", &fan_str)]))
}

// ---------------------------------------------------------------------------
// Import summary
// ---------------------------------------------------------------------------

/// `(line, kind)` summary of an import from another ROM.
pub fn import_summary(
    report: &Value,
    fields: &BTreeMap<String, Value>,
    language: Language,
) -> Vec<(String, SummaryKind)> {
    let text = Messages::new(language);
    let donor_file = report
        .get("donor")
        .and_then(|d| d.get("file"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let name = Path::new(donor_file).file_name().and_then(|n| n.to_str()).unwrap_or("");
    let count = report.get("applied").and_then(Value::as_array).map_or(0, Vec::len);
    let skipped_list = report
        .get("skipped")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut skipped_map: BTreeMap<&str, &Value> = BTreeMap::new();
    for entry in skipped_list {
        if let Some(k) = entry.get("field").and_then(Value::as_str) {
            skipped_map.insert(k, entry);
        }
    }

    let field_of = |key: &str| -> Value {
        if let Some(f) = fields.get(key) {
            return f.clone();
        }
        let entry = skipped_map.get(key).copied();
        json!({
            "key": key,
            "label": entry.and_then(|e| e.get("label")).cloned().unwrap_or(Value::String(key.to_string())),
            "units": entry.and_then(|e| e.get("units")).cloned().unwrap_or(Value::Null),
        })
    };

    let listed = |keys: &[String]| -> String {
        let names: Vec<String> = keys.iter().map(|k| row_title(&field_of(k), language).0).collect();
        let shown = names.iter().take(2).cloned().collect::<Vec<_>>().join("; ");
        if names.len() > 2 {
            let extra = (names.len() - 2).to_string();
            text.format("import.more", &[("fields", &shown), ("count", &extra)])
        } else {
            shown
        }
    };

    let mut held: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    for entry in skipped_list {
        if entry.get("reason").and_then(Value::as_str) == Some("held_back") {
            let partners: Vec<String> = entry
                .get("partners")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default();
            if let Some(f) = entry.get("field").and_then(Value::as_str) {
                held.entry(partners).or_default().push(f.to_string());
            }
        }
    }

    let count_str = count.to_string();
    let heading = if count > 0 {
        text.format("import.applied", &[("count", &count_str), ("file", name)])
    } else {
        text.format("import.nothing", &[("file", name)])
    };
    let mut lines = vec![(heading, SummaryKind::Heading)];

    if report.get("warnings").and_then(Value::as_array).is_some_and(|w| {
        w.iter()
            .any(|x| x.get("code").and_then(Value::as_str) == Some("DIFFERENT_DEVICE"))
    }) {
        let donor_pci = report
            .get("donor")
            .and_then(|d| d.get("pci_device"))
            .map(value_as_string)
            .unwrap_or_default();
        let target_pci = report
            .get("target")
            .and_then(|t| t.get("pci_device"))
            .map(value_as_string)
            .unwrap_or_default();
        lines.push((
            text.format(
                "import.different_device",
                &[("donor", &donor_pci), ("target", &target_pci)],
            ),
            SummaryKind::Warning,
        ));
    }

    if let Some(unchanged) = report
        .get("unchanged")
        .and_then(Value::as_array)
        .filter(|u| !u.is_empty())
    {
        let u_count = unchanged.len().to_string();
        lines.push((
            text.format("import.unchanged", &[("count", &u_count)]),
            SummaryKind::Detail,
        ));
    }

    if !skipped_list.is_empty() {
        let s_count = skipped_list.len().to_string();
        lines.push((
            text.format("import.skipped", &[("count", &s_count)]),
            SummaryKind::Heading,
        ));
    }

    let has_opt_in_partner = skipped_list.iter().any(|entry| {
        entry.get("partners").and_then(Value::as_array).is_some_and(|partners| {
            partners
                .iter()
                .filter_map(Value::as_str)
                .any(|k| skipped_map.get(k).and_then(|e| e.get("reason")).and_then(Value::as_str) == Some("opt_in"))
        })
    });
    if has_opt_in_partner {
        lines.push((text.text("import.opt_in_hint").to_string(), SummaryKind::Detail));
    }

    for entry in skipped_list {
        let Some(field_key) = entry.get("field").and_then(Value::as_str) else {
            continue;
        };
        let field = field_of(field_key);
        let mut title = row_title(&field, language).0;
        let reason_code = entry.get("reason").and_then(Value::as_str).unwrap_or("");
        let reason = match reason_code {
            "out_of_bounds" => {
                let bounds = entry.get("bounds");
                let low = bounds
                    .and_then(|b| b.get("minimum"))
                    .and_then(|v| to_display(&field, v))
                    .map(number_decimal)
                    .unwrap_or_else(|| "—".to_string());
                let high = bounds
                    .and_then(|b| b.get("maximum"))
                    .and_then(|v| to_display(&field, v))
                    .map(number_decimal)
                    .unwrap_or_else(|| "—".to_string());
                let units = display_units(&field);
                text.format(
                    "import.reason.out_of_bounds",
                    &[("minimum", &low), ("maximum", &high), ("units", &units)],
                )
            }
            "refused" => {
                let code = entry.get("code").and_then(Value::as_str).unwrap_or("");
                let err_key = format!("error.{code}");
                let message = if text.contains_key(&err_key) {
                    text.text(&err_key).to_string()
                } else {
                    entry.get("message").and_then(Value::as_str).unwrap_or("").to_string()
                };
                text.format("import.reason.refused", &[("message", &message), ("code", code)])
            }
            "held_back" => {
                let partners: Vec<String> = entry
                    .get("partners")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default();
                let Some(subjects) = held.remove(&partners) else {
                    continue;
                };
                title = listed(&subjects);
                let fields_str = listed(&partners);
                let msg_key = if subjects.len() == 1 {
                    "import.reason.held_back"
                } else {
                    "import.reason.held_back_many"
                };
                text.format(msg_key, &[("fields", &fields_str)])
            }
            other => text.text(&format!("import.reason.{other}")).to_string(),
        };
        lines.push((format!("{title}: {reason}"), SummaryKind::Detail));
    }

    lines
}

// ---------------------------------------------------------------------------
// Read-only memory view
// ---------------------------------------------------------------------------

pub fn memory_vendor(item: &Value, language: Language) -> String {
    if let Some(vendor) = item.get("vendor").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return vendor.to_string();
    }
    let code = item.get("vendor_code").map(value_as_string).unwrap_or_default();
    Messages::new(language).format("memory.vendor_code", &[("code", &code)])
}

/// `'Strap 0 → column 0 · Samsung · type 0xd (probably GDDR7)'`.
pub fn memory_configuration(item: &Value, language: Language) -> String {
    let text = Messages::new(language);
    let kind = if let Some(t) = item.get("type").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        t.to_string()
    } else {
        let code = item.get("type_code").map(value_as_string).unwrap_or_default();
        if let Some(guess) = item.get("type_guess").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            text.format("memory.type_guess", &[("code", &code), ("name", guess)])
        } else {
            code
        }
    };
    let strap = item.get("strap").map(value_as_string).unwrap_or_default();
    let column = item.get("column").map(value_as_string).unwrap_or_default();
    let vendor = memory_vendor(item, language);
    text.format(
        "memory.configuration",
        &[
            ("strap", &strap),
            ("column", &column),
            ("vendor", &vendor),
            ("type", &kind),
        ],
    )
}

/// Grouped configuration columns with identical timing rows.
pub fn memory_columns(report: &Value, language: Language) -> Vec<MemoryColumnGroup> {
    let text = Messages::new(language);
    let configurations = report
        .get("configurations")
        .and_then(|c| c.get("items"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let Some(bands_section) = report.get("bands") else {
        return Vec::new();
    };
    let stock = json_truthy(bands_section.get("stock_points"));
    let all_bands = bands_section
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let bands: Vec<&Value> = all_bands
        .iter()
        .filter(|b| {
            if stock {
                json_truthy(b.get("stock_points"))
            } else {
                json_truthy(b.get("max_mhz"))
            }
        })
        .collect();
    let mut timings: BTreeMap<i64, Value> = BTreeMap::new();
    if let Some(items) = report
        .get("timings")
        .and_then(|t| t.get("items"))
        .and_then(Value::as_array)
    {
        for t in items {
            if let (Some(idx), Some(decoded)) = (t.get("index").and_then(Value::as_i64), t.get("decoded")) {
                timings.insert(idx, decoded.clone());
            }
        }
    }

    struct RawColumnGroup {
        outside: bool,
        rows: Vec<MemoryRow>,
        note: Option<String>,
        numbers: Vec<i64>,
    }

    // Preserve insertion order of distinct row groups; `outside` is always kept separate at the end.
    let mut groups: Vec<RawColumnGroup> = Vec::new();
    if let Some(cols) = bands_section.get("columns").and_then(Value::as_array) {
        for column in cols.iter().filter_map(Value::as_i64) {
            let col_key = column.to_string();
            let mut rows = Vec::with_capacity(bands.len());
            for band in &bands {
                let index = band
                    .get("timing_index")
                    .and_then(|ti| ti.get(&col_key))
                    .and_then(Value::as_i64);
                let stock_points = band
                    .get("stock_points")
                    .and_then(Value::as_array)
                    .filter(|arr| !arr.is_empty())
                    .map(|arr| {
                        let pts = arr.iter().map(value_as_string).collect::<Vec<_>>().join(", ");
                        text.format("memory.stock", &[("points", &pts)])
                    })
                    .unwrap_or_default();
                let min_mhz = band.get("min_mhz").map(value_as_string).unwrap_or_default();
                let max_mhz = band.get("max_mhz").map(value_as_string).unwrap_or_default();
                let entry = match index {
                    None => "—".to_string(),
                    Some(i) => format!("T{i:02x}"),
                };
                let decoded = index.and_then(|i| timings.get(&i).cloned());
                rows.push(MemoryRow {
                    band: format!("{min_mhz}–{max_mhz}"),
                    stock: stock_points,
                    entry,
                    decoded,
                });
            }
            if !rows.iter().any(|r| r.entry != "—") {
                rows.clear();
            }
            let note = if rows.is_empty() {
                Some(text.text("memory.no_entries").to_string())
            } else {
                None
            };
            if let Some(existing) = groups.iter_mut().find(|g| !g.outside && g.rows == rows) {
                existing.numbers.push(column);
            } else {
                groups.push(RawColumnGroup {
                    outside: false,
                    rows,
                    note,
                    numbers: vec![column],
                });
            }
        }
    }

    if let Some(outside) = bands_section
        .get("outside_table")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
    {
        let last = (bands_section.get("column_count").and_then(Value::as_i64).unwrap_or(0) - 1).to_string();
        let numbers: Vec<i64> = outside.iter().filter_map(Value::as_i64).collect();
        groups.push(RawColumnGroup {
            outside: true,
            rows: Vec::new(),
            note: Some(text.format("memory.outside_table", &[("last", &last)])),
            numbers,
        });
    }

    let mut result = Vec::with_capacity(groups.len());
    for RawColumnGroup {
        rows, note, numbers, ..
    } in groups
    {
        let users: Vec<&Value> = configurations
            .iter()
            .filter(|c| {
                c.get("column")
                    .and_then(Value::as_i64)
                    .is_some_and(|col| numbers.contains(&col))
            })
            .collect();
        let mut unique_vendors: Vec<String> = Vec::new();
        for user in &users {
            let v = memory_vendor(user, language);
            if !unique_vendors.contains(&v) {
                unique_vendors.push(v);
            }
        }
        let vendors = if unique_vendors.is_empty() {
            text.text("unknown").to_string()
        } else {
            unique_vendors.join(", ")
        };
        let column_str = numbers.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
        let straps = if users.is_empty() {
            "—".to_string()
        } else {
            users
                .iter()
                .map(|c| c.get("strap").map(value_as_string).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let heading = text.format(
            "memory.column",
            &[("column", &column_str), ("vendor", &vendors), ("straps", &straps)],
        );
        result.push(MemoryColumnGroup { heading, rows, note });
    }
    result
}

/// Compared table name (`'memory clock bands (0x0f)'`) with its table label translated.
pub fn memory_table(key: &str, language: Language) -> String {
    let text = Messages::new(language);
    let (name, owner) = match key.split_once(" (") {
        Some((n, o)) => (n, Some(o)),
        None => (key, None),
    };
    let message = format!("memory.table.{}", name.replace(' ', "_"));
    let title = if text.contains_key(&message) {
        text.text(&message)
    } else {
        name
    };
    match owner {
        Some(o) => format!("{title} ({o}"),
        None => title.to_string(),
    }
}

/// `(line, differs)` per section of a memory comparison.
pub fn memory_comparison(result: &Value, language: Language) -> Vec<(String, bool)> {
    let text = Messages::new(language);
    let Some(sections) = result.get("sections") else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for &name in MEMORY_SECTIONS {
        let Some(section) = sections.get(name) else {
            continue;
        };
        let title = text.text(&format!("memory.section.{name}"));
        let status = section.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "not-applicable" {
            continue;
        }
        let line = if matches!(status, "identical" | "unavailable") {
            text.format(&format!("memory.{status}"), &[("section", title)])
        } else if name == "board_profile" {
            if json_truthy(section.get("fields")) {
                let count = section.get("fields").map(value_as_string).unwrap_or_default();
                text.format("memory.differs_fields", &[("section", title), ("count", &count)])
            } else {
                text.format("memory.differs_unknown", &[("section", title)])
            }
        } else if name == "tables" {
            let tables = section
                .get("keys")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|k| memory_table(k, language))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            text.format("memory.differs_tables", &[("section", title), ("tables", &tables)])
        } else if section.get("count").is_some() {
            let count = section.get("count").map(value_as_string).unwrap_or_default();
            text.format("memory.differs_entries", &[("section", title), ("count", &count)])
        } else {
            text.format("memory.differs", &[("section", title)])
        };
        lines.push((line, status == "differs"));
    }
    lines
}

fn spaced_hex(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len() + raw.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        if i > 0 {
            out.push(' ');
        }
        let end = (i + 2).min(bytes.len());
        out.push_str(&raw[i..end]);
        i += 2;
    }
    out
}

fn format_py_list_value(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => format!("'{s}'"),
        Value::Array(arr) => {
            let inner = arr.iter().map(format_py_list_value).collect::<Vec<_>>().join(", ");
            format!("[{inner}]")
        }
        Value::Object(map) => {
            let inner = map
                .iter()
                .map(|(k, v)| format!("'{k}': {}", format_py_list_value(v)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{inner}}}")
        }
    }
}

/// Monospace dump of memory tables, configurations, bands, timings, hashes, and board profile bytes.
pub fn memory_raw_text(report: &Value, language: Language) -> String {
    let text = Messages::new(language);
    let mut lines: Vec<String> = Vec::new();

    let heading = |name: &str, lines: &mut Vec<String>| -> bool {
        let Some(section) = report.get(name) else {
            return false;
        };
        let title = text.text(&format!("memory.section.{name}"));
        let status = section.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "recognized" {
            let offset = section.get("offset").map(value_as_string).unwrap_or_default();
            lines.push(format!("{title} @{offset}"));
            true
        } else {
            let detail = section.get("reason").and_then(Value::as_str).unwrap_or(status);
            lines.push(format!("{title}: {detail}"));
            false
        }
    };

    if heading("configurations", &mut lines) {
        if let Some(items) = report
            .get("configurations")
            .and_then(|c| c.get("items"))
            .and_then(Value::as_array)
        {
            for i in items {
                let strap = i.get("strap").map(value_as_string).unwrap_or_default();
                let col = i.get("column").map(value_as_string).unwrap_or_default();
                let raw = i.get("raw").and_then(Value::as_str).unwrap_or("");
                lines.push(format!("  {strap} → {col}: {}", spaced_hex(raw)));
            }
        }
    }

    if heading("bands", &mut lines) {
        if let Some(bands) = report.get("bands") {
            if let Some(items) = bands.get("items").and_then(Value::as_array) {
                for b in items {
                    let entry = b.get("entry").map(value_as_string).unwrap_or_default();
                    let min_mhz = b.get("min_mhz").map(value_as_string).unwrap_or_default();
                    let max_mhz = b.get("max_mhz").map(value_as_string).unwrap_or_default();
                    let ti_str = b
                        .get("timing_index")
                        .and_then(Value::as_object)
                        .map(|map| {
                            map.iter()
                                .map(|(c, i)| match i.as_i64() {
                                    None => format!("{c}:--"),
                                    Some(idx) => format!("{c}:T{idx:02x}"),
                                })
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .unwrap_or_default();
                    lines.push(format!("  E{entry} {min_mhz}–{max_mhz}: {ti_str}"));
                    let raw = b.get("raw").and_then(Value::as_str).unwrap_or("");
                    lines.push(format!("    {}", spaced_hex(raw)));
                    if let Some(subs) = b.get("sub_entries").and_then(Value::as_object) {
                        for (c, raw_val) in subs {
                            let s = raw_val.as_str().unwrap_or("");
                            lines.push(format!("    {c}: {}", spaced_hex(s)));
                        }
                    }
                }
            }
            if let Some(outside) = bands
                .get("outside_table")
                .and_then(Value::as_array)
                .filter(|arr| !arr.is_empty())
            {
                let cols = outside.iter().map(value_as_string).collect::<Vec<_>>().join(", ");
                let last = (bands.get("column_count").and_then(Value::as_i64).unwrap_or(0) - 1).to_string();
                let note = text.format("memory.outside_table", &[("last", &last)]);
                lines.push(format!("  {cols}: {note}"));
            }
        }
    }

    if heading("timings", &mut lines) {
        if let Some(items) = report
            .get("timings")
            .and_then(|t| t.get("items"))
            .and_then(Value::as_array)
        {
            for t in items {
                let idx = t.get("index").and_then(Value::as_i64).unwrap_or(0);
                let offset = t.get("offset").map(value_as_string).unwrap_or_default();
                let raw = t.get("raw").and_then(Value::as_str).unwrap_or("");
                lines.push(format!("  T{idx:02x} @{offset}: {}", spaced_hex(raw)));
            }
        }
    }

    lines.push(text.text("memory.section.tables").to_string());
    if let Some(tables) = report.get("tables").and_then(Value::as_array) {
        for t in tables {
            let table = t.get("table").and_then(Value::as_str).unwrap_or("");
            let owner = t
                .get("object")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|o| format!(" {o}"))
                .unwrap_or_default();
            let offset = t.get("offset").map(value_as_string).unwrap_or_default();
            let size = t.get("size").map(value_as_string).unwrap_or_default();
            let sha = t.get("sha256").and_then(Value::as_str).unwrap_or("");
            lines.push(format!("  {table}{owner} @{offset} +{size}: {sha}"));
        }
    }

    if let Some(profile) = report.get("board_profile") {
        let status = profile.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "recognized" && profile.get("fields").is_some() {
            let title = text.text("memory.section.board_profile");
            let offset = profile.get("offset").map(value_as_string).unwrap_or_default();
            let header = profile.get("header").and_then(Value::as_str).unwrap_or("");
            lines.push(format!("{title} @{offset}: {}", spaced_hex(header)));
            if let Some(records) = profile.get("records").and_then(Value::as_object) {
                let rec_str = records
                    .iter()
                    .map(|(name, at)| format!("{name} @{}", value_as_string(at)))
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!("  {rec_str}"));
            }
            if let Some(fields) = profile.get("fields").and_then(Value::as_array) {
                for f in fields {
                    let f_off = f.get("offset").map(value_as_string).unwrap_or_default();
                    let f_size = f.get("size").map(value_as_string).unwrap_or_default();
                    let cols = PROFILE_COLUMNS
                        .iter()
                        .map(|&name| format!("{name} {}", f.get(name).map(value_as_string).unwrap_or_default()))
                        .collect::<Vec<_>>()
                        .join("  ");
                    lines.push(format!("  +{f_off} {f_size}: {cols}"));
                }
            }
            if let Some(lists) = profile.get("index_lists").and_then(Value::as_object) {
                for (name, raw_val) in lists {
                    let s = raw_val.as_str().unwrap_or("");
                    lines.push(format!("  {name}: {}", spaced_hex(s)));
                }
            }
            for part in ["arrays", "flags"] {
                if let Some(val) = profile.get(part) {
                    if val.get("status").and_then(Value::as_str) == Some("recognized") {
                        let p_off = val.get("offset").map(value_as_string).unwrap_or_default();
                        let values = val
                            .get("values")
                            .map(format_py_list_value)
                            .unwrap_or_else(|| "None".to_string());
                        lines.push(format!("  {part} @{p_off}: {values}"));
                    } else {
                        let reason = val.get("reason").map(value_as_string).unwrap_or_default();
                        lines.push(format!("  {part}: {reason}"));
                    }
                }
            }
        } else if status == "unrecognized" {
            let title = text.text("memory.section.board_profile");
            let reason = profile.get("reason").map(value_as_string).unwrap_or_default();
            lines.push(format!("{title}: {reason}"));
        }
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reason_keys_count_and_valid_i18n_targets() {
        assert_eq!(REASON_KEYS.len(), 41);
        assert_eq!(RUNTIME_OFFSETS_REASON_KEYS.len(), 2);
        assert_eq!(SHUNT_KEYS.len(), 29);
        assert_eq!(FIELD_KEYS.len(), 51);
        assert_eq!(RESOLVER_SECTIONS.len(), 23);

        let en = Messages::english();
        let es = Messages::spanish();
        for &(raw, key) in REASON_KEYS {
            assert!(en.contains_key(key), "missing EN reason key {key}");
            assert!(es.contains_key(key), "missing ES reason key {key}");
            let field = json!({"reason": raw});
            assert_eq!(read_only_reason(&field, Language::En), en.text(key));
            assert_eq!(read_only_reason(&field, Language::Es), es.text(key));
            assert_eq!(reason_text(&field, Language::Es), es.text(key));
        }

        // Runtime offsets prefix reasons and fallback
        let partial = json!({
            "key": "runtime_voltage_offsets",
            "reason": "read-only: the selectors hold an incomplete or foreign set of hooks: extra detail"
        });
        assert_eq!(
            read_only_reason(&partial, Language::En),
            en.text("reason.runtime_offsets_partial")
        );
        assert_eq!(
            read_only_reason(&partial, Language::Es),
            es.text("reason.runtime_offsets_partial")
        );

        let other_ro = json!({
            "key": "runtime_voltage_offsets",
            "reason": "read-only: some custom backend reason"
        });
        assert_eq!(
            read_only_reason(&other_ro, Language::En),
            "read-only: some custom backend reason"
        );
        assert_eq!(
            read_only_reason(&other_ro, Language::Es),
            es.text("reason.runtime_offsets_blocked")
        );

        let vmin_stock = json!({
            "key": "nvvdd_vmin_fixed",
            "units": "flag",
            "vmin_tree": {"state": "stock"}
        });
        assert_eq!(
            read_only_reason(&vmin_stock, Language::En),
            en.text("reason.vmin_fixed_stock")
        );
        assert_eq!(
            read_only_reason(&vmin_stock, Language::Es),
            es.text("reason.vmin_fixed_stock")
        );
    }

    #[test]
    fn number_classification_and_formatting() {
        assert_eq!(classify_number("0"), Ok(Decimal::ZERO));
        assert_eq!(classify_number("600.0"), Ok(Decimal::from(600)));
        assert_eq!(classify_number("1_000"), Ok(Decimal::from(1000)));
        assert_eq!(classify_number(".5"), Ok(Decimal::new(5, 1)));
        assert_eq!(classify_number("5."), Ok(Decimal::from(5)));
        assert_eq!(classify_number("+12.5"), Ok(Decimal::new(125, 1)));
        assert_eq!(classify_number("1e3"), Ok(Decimal::from(1000)));
        assert_eq!(classify_number("1e-6"), Ok(Decimal::new(1, 6)));
        assert_eq!(classify_number("0e100"), Ok(Decimal::ZERO));
        assert_eq!(classify_number("9e-7"), Err(NumberError::OutOfRange));
        assert_eq!(classify_number("1e12"), Err(NumberError::OutOfRange));
        assert_eq!(classify_number("1e100"), Err(NumberError::OutOfRange));
        assert_eq!(classify_number("1e-100"), Err(NumberError::OutOfRange));
        assert_eq!(classify_number("NaN"), Err(NumberError::NotANumber));
        assert_eq!(classify_number("inf"), Err(NumberError::NotANumber));
        assert_eq!(classify_number("-inf"), Err(NumberError::NotANumber));
        assert_eq!(classify_number("abc"), Err(NumberError::NotANumber));
        assert_eq!(classify_number(""), Err(NumberError::NotANumber));

        assert_eq!(number(&Value::Null), None);
        assert_eq!(number(&json!(600.0)), Some("600".to_string()));
        assert_eq!(number(&json!("600.50")), Some("600.5".to_string()));
        assert_eq!(number(&json!("-0.0")), Some("-0".to_string()));
        assert_eq!(number(&json!("51.90625")), Some("51.90625".to_string()));
        assert_eq!(number(&json!("1e3")), Some("1000".to_string()));
        assert_eq!(number(&json!("1e-6")), Some("0.000001".to_string()));
        assert_eq!(number(&json!("9e-7")), Some("9e-7".to_string()));
        assert_eq!(number(&json!("9.999999e-7")), Some("0.00000100000".to_string()));
        assert_eq!(number(&json!("1e12")), Some("1e+12".to_string()));
        assert_eq!(number(&json!("1.234565e-7")), Some("1.23456e-7".to_string()));
        assert_eq!(number(&json!("1.234567e12")), Some("1.23457e+12".to_string()));
        assert_eq!(number(&json!("inf")), Some("Infinity".to_string()));
        assert_eq!(number(&json!("-inf")), Some("-Infinity".to_string()));
        assert_eq!(number(&json!("NaN")), Some("NaN".to_string()));
        assert_eq!(number(&json!(true)), Some("True".to_string()));
    }

    #[test]
    fn units_scaling_and_shunts() {
        let ma = json!({"key": "input_current_max_ma", "units": "mA"});
        assert_eq!(display_units(&ma), "A");
        assert_eq!(to_display(&ma, &json!(45000)), Some(Decimal::from(45)));
        assert_eq!(to_stored(&ma, "45.5"), "45500");
        assert_eq!(to_stored(&ma, "nope"), "nope");

        let hz = json!({"key": "fan_pwm_frequency_hz", "units": "Hz"});
        assert_eq!(display_units(&hz), "kHz");
        assert_eq!(to_display(&hz, &json!(25000)), Some(Decimal::from(25)));
        assert_eq!(to_stored(&hz, "25"), "25000");

        let temp = json!({"key": "max_operating_temp_c", "units": "C"});
        assert_eq!(display_units(&temp), "°C");
        let us = json!({"key": "lpwr_difr_cg_idle_us", "units": "us"});
        assert_eq!(display_units(&us), "µs");

        let mem = json!({"key": "memory_offset_max_mhz", "units": "MHz"});
        assert_eq!(windows_value(&mem, Some(&json!(2000))), Some("1000".to_string()));
        assert_eq!(linux_value(&mem, Some(&json!(2000))), None);

        let fac = json!({"key": "factory_memory_offset_mhz", "units": "MHz"});
        assert_eq!(linux_value(&fac, Some(&json!(250))), Some("500".to_string()));
        assert_eq!(windows_value(&fac, Some(&json!(250))), None);

        let pwr = json!({"key": "power_max_w", "units": "W"});
        assert!(shunt_scaled(&pwr));
        assert_eq!(shunt_real(&pwr, Some(&json!(450)), Decimal::ONE), None);
        assert_eq!(
            shunt_real(&pwr, Some(&json!(450)), Decimal::new(15, 1)),
            Some("675".to_string())
        );
        assert_eq!(
            shunt_real(&pwr, Some(&json!("100.05")), Decimal::new(2, 0)),
            Some("200.1".to_string())
        );
        let ocp = json!({"key": "nvvdd_output_ocp_max_ma", "units": "mA"});
        assert!(!shunt_scaled(&ocp));
        assert_eq!(shunt_real(&ocp, Some(&json!(500)), Decimal::from(2)), None);
    }

    #[test]
    fn field_labels_row_titles_and_section_ordering() {
        assert_eq!(
            field_label(&json!({"key": "power_min_w"}), Language::En),
            "Board power floor"
        );
        assert_eq!(
            field_label(&json!({"key": "power_min_w"}), Language::Es),
            "Piso de potencia de la placa"
        );
        assert_eq!(
            field_label(
                &json!({"key": "input_current_rated_ma", "policy_class": "hardware-threshold"}),
                Language::En
            ),
            "12 V input current threshold, rated (advanced)"
        );
        assert_eq!(
            row_title(&json!({"key": "fan_1_max_pct", "experimental": false}), Language::En),
            ("Fan 1 maximum level (advanced)".to_string(), true)
        );
        assert_eq!(
            row_title(
                &json!({"key": "runtime_power_limit_unlock", "experimental": true}),
                Language::Es
            ),
            (
                "Permitir cambiar el límite de potencia en uso (nvidia-smi -pl, Afterburner)".to_string(),
                true
            )
        );
        assert_eq!(
            field_label(
                &json!({"key": "memory_point_3_follows_offset", "memory_mhz": 5000}),
                Language::En
            ),
            "Memory clock 5000 MHz follows the memory offset (advanced, experimental)"
        );
        assert_eq!(
            field_label(&json!({"key": "perf_cf_gpc_target_pct"}), Language::Es),
            "Objetivo de utilización GPC (experimental)"
        );
        assert_eq!(advanced_group(&json!({"key": "perf_cf_util_policy"})), "advanced_perf");
        assert_eq!(advanced_group(&json!({"key": "lpwr_mscg"})), "advanced_lpwr");

        let fields = vec![
            json!({"key": "lpwr_mscg"}),
            json!({"key": "custom_flag"}),
            json!({"key": "power_min_w"}),
            json!({"key": "power_max_w"}),
        ];
        let ordered_fields = section_order(&fields);
        let ordered: Vec<&str> = ordered_fields
            .iter()
            .filter_map(|f| f.get("key").and_then(Value::as_str))
            .collect();
        assert_eq!(ordered, vec!["power_max_w", "power_min_w", "custom_flag", "lpwr_mscg"]);
    }

    #[test]
    fn note_builders_and_hints() {
        let rt_field = json!({"key": "runtime_power_limit_unlock", "units": "flag", "editable": true});
        let notes_en = runtime_limit_notes(&rt_field, Some("turing"), Language::En);
        assert_eq!(notes_en.len(), 3);
        assert!(notes_en[1].contains("RTX 2070 Laptop GPU"));
        assert!(notes_en[2].contains("R525"));

        let notes_gb = runtime_limit_notes(&rt_field, Some("blackwell-gb20x"), Language::Es);
        assert!(notes_gb[2].contains("RTX 50"));

        let nb_ada = json!({"key": "notebook_base_tgp_w", "notebook_tgp": true});
        assert_eq!(
            notebook_notes(&nb_ada, Some("ada"), Language::En),
            vec![Messages::english().text("notebook.ada_base_tgp")]
        );
        assert_eq!(
            notebook_notes(&nb_ada, Some("blackwell-gb20x"), Language::Es),
            vec![Messages::spanish().text("notebook.base_tgp")]
        );

        let ocp = json!({
            "key": "nvvdd_output_ocp_max_ma",
            "opt_in": true,
            "editable": true
        });
        assert_eq!(output_current_notes(&ocp, Some("ampere"), Language::En).len(), 1);
        assert!(output_current_notes(&ocp, Some("ada"), Language::En).is_empty());

        let lpwr = json!({
            "key": "lpwr_mscg",
            "lpwr_coverage": LPWR_ENABLED_ENTRIES,
            "editable": true
        });
        assert_eq!(lpwr_notes(&lpwr, Language::Es).len(), 1);

        assert_eq!(
            zero_rpm_channels_hint(Some("separate-edits")),
            Some("zero_rpm_channels_hint")
        );
        assert_eq!(
            zero_rpm_channels_hint(Some("none")),
            Some("zero_rpm_channels_locked_hint")
        );
        assert_eq!(zero_rpm_channels_hint(Some("other")), None);
    }

    #[test]
    fn import_summary_and_memory_views() {
        let fields = BTreeMap::from([
            (
                "power_max_w".to_string(),
                json!({"key": "power_max_w", "units": "W", "label": "Power Max"}),
            ),
            (
                "power_default_w".to_string(),
                json!({"key": "power_default_w", "units": "W", "label": "Power Default"}),
            ),
        ]);
        let report = json!({
            "donor": {"file": "/some/dir/donor.rom", "pci_device": "0x2b85"},
            "target": {"pci_device": "0x2b87"},
            "applied": ["power_max_w"],
            "unchanged": ["power_default_w"],
            "warnings": [{"code": "DIFFERENT_DEVICE"}],
            "skipped": [
                {
                    "field": "fan_channels",
                    "label": "Fan channels",
                    "units": "channels",
                    "reason": "board_specific"
                },
                {
                    "field": "power_min_w",
                    "label": "Power min",
                    "units": "W",
                    "reason": "out_of_bounds",
                    "bounds": {"minimum": 100, "maximum": 450}
                },
                {
                    "field": "gpc_offset_max_mhz",
                    "label": "GPC max",
                    "units": "MHz",
                    "reason": "refused",
                    "code": "OUT_OF_BOUNDS",
                    "message": "raw backend message"
                }
            ]
        });
        let summary_en = import_summary(&report, &fields, Language::En);
        assert_eq!(summary_en[0].1, SummaryKind::Heading);
        assert!(summary_en[0].0.contains("donor.rom"));
        assert_eq!(summary_en[1].1, SummaryKind::Warning);
        assert!(summary_en[1].0.contains("0x2b85"));

        let mem_report = json!({
            "configurations": {
                "status": "recognized",
                "offset": "0x100",
                "items": [
                    {"strap": 0, "column": 0, "vendor": "Samsung", "vendor_code": "0x1", "type": null, "type_code": "0xd", "type_guess": "GDDR7", "raw": "0d10"},
                    {"strap": 1, "column": 1, "vendor": "SK hynix", "vendor_code": "0x6", "type": "GDDR6", "type_code": "0x9", "type_guess": null, "raw": "1961"},
                    {"strap": 2, "column": 1, "vendor": "Micron", "vendor_code": "0xf", "type": "GDDR6", "type_code": "0x9", "type_guess": null, "raw": "29f1"}
                ]
            },
            "bands": {
                "status": "recognized",
                "offset": "0x200",
                "column_count": 2,
                "columns": [0, 1],
                "stock_points": [14000],
                "items": [
                    {
                        "entry": 0,
                        "min_mhz": 10000,
                        "max_mhz": 16000,
                        "timing_index": {"0": 1, "1": null},
                        "stock_points": [14000],
                        "raw": "1027803e",
                        "sub_entries": {"0": "0100", "1": "ff00"}
                    }
                ]
            },
            "timings": {
                "status": "recognized",
                "offset": "0x300",
                "items": [
                    {"index": 1, "offset": "0x310", "raw": "01020304", "decoded": {"tRC": 50}}
                ]
            },
            "tables": [
                {"table": "memory configurations", "object": "0x10", "offset": "0x100", "size": 16, "sha256": "abcd"}
            ],
            "board_profile": {"status": "not-applicable"}
        });
        assert_eq!(
            memory_configuration(&mem_report["configurations"]["items"][0], Language::En),
            "Strap 0 → column 0 · Samsung · type 0xd (probably GDDR7)"
        );
        let cols_es = memory_columns(&mem_report, Language::Es);
        assert_eq!(cols_es.len(), 2);
        assert_eq!(cols_es[1].heading, "Strap 1, 2 → columna 1 · SK hynix, Micron");
        assert!(cols_es[1].rows.is_empty());
        assert_eq!(
            cols_es[1].note.as_deref(),
            Some(Messages::spanish().text("memory.no_entries"))
        );

        let raw_en = memory_raw_text(&mem_report, Language::En);
        assert!(raw_en.contains("Memory configurations @0x100"));
        assert!(raw_en.contains("  0 → 0: 0d 10"));
        assert!(raw_en.contains("  E0 10000–16000: 0:T01 1:--"));
        assert!(raw_en.contains("  T01 @0x310: 01 02 03 04"));
        assert!(raw_en.contains("  memory configurations 0x10 @0x100 +16: abcd"));
    }
}
