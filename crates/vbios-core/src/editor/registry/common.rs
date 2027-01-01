//! Shared constants, evidence builders, `HARDWARE_TESTED` inventory, numeric/encoding helpers,
//! and cross-resolver evaluators used across the field registry and editing engine.

use crate::editor::types::{FieldBinding, FieldBuilder, LayoutEntry};
use crate::errors::FormatResult;
use crate::families::Family;
use crate::rom::image::{BiosImage, RomBackend};
use crate::rom::structure::VFE_RESIDUE;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::str::FromStr;

// ---------------------------------------------------------------------------
// Value semantics & domain constants shared with api.rs, transfer.rs, and resolvers
// ---------------------------------------------------------------------------

pub const RUNTIME_LIMIT_SEMANTICS: &str = "stored-runtime-power-limit-slot";
pub const BATTERY_LIMIT_SEMANTICS: &str = "stored-notebook-battery-limit";
pub const DNOTIFIER_SEMANTICS: &str = "stored-notebook-dnotifier-limit";
pub const REL_FLOOR_SEMANTICS: &str = "stored-equation-output-floor";
pub const VMIN_SEMANTICS: &str = "stored-evaluated-vmin";
pub const VMIN_FIXED_SEMANTICS: &str = "stored-vmin-fixed-switch";
pub const FOLLOW_OV_SEMANTICS: &str = "stored-rail-selector-layout";
pub const FOLLOW_OV_VOLTAGE_SEMANTICS: &str = "stored-follow-ov-voltage";
pub const FIXED_SEMANTICS: &str = "stored-fixed-equation-value";
pub const RUNTIME_OFFSETS_SEMANTICS: &str = "stored-runtime-voltage-offset-hooks";
pub const ZERO_RPM_PAIR_SEMANTICS: [&str; 2] = [
    "stored-fan-zero-rpm-lower-temperature",
    "stored-fan-zero-rpm-upper-temperature",
];
pub const FAN_ZERO_RPM_POWER_SEMANTICS: [&str; 2] =
    ["stored-fan-zero-rpm-lower-power", "stored-fan-zero-rpm-upper-power"];
pub const DRAM_POINT_SEMANTICS: &str = "stored-dram-point-offset";
pub const GPC_CURVE_SEMANTICS: &str = "stored-gpc-curve-offset";
pub const MAX_TEMP_SEMANTICS: &str = "stored-max-operating-temperature";
pub const FACTORY_OFFSET_SEMANTICS: &str = "stored-factory-gpc-offset";
pub const FACTORY_MEMORY_OFFSET_SEMANTICS: &str = "stored-factory-memory-offset";
pub const FACTORY_SEMANTICS: [&str; 2] = [FACTORY_OFFSET_SEMANTICS, FACTORY_MEMORY_OFFSET_SEMANTICS];

pub const PERF_CF_SWITCH_KEY: &str = "perf_cf_util_policy";
pub const PERF_CF_SWITCH_SEMANTICS: &str = "stored-perf-cf-policy-switch";
pub const PERF_CF_TARGET_SEMANTICS: &str = "stored-perf-cf-target";
pub const PERF_CF_JUMP_SEMANTICS: &str = "stored-perf-cf-jump";
pub const PERF_CF_HYSTERESIS_SEMANTICS: &str = "stored-perf-cf-hysteresis";
pub const LPWR_SWITCH_SEMANTICS: &str = "stored-lpwr-switch";
pub const LPWR_TIME_SEMANTICS: &str = "stored-lpwr-idle-time";
pub const ADVANCED_SEMANTICS: [&str; 6] = [
    PERF_CF_SWITCH_SEMANTICS,
    PERF_CF_TARGET_SEMANTICS,
    PERF_CF_JUMP_SEMANTICS,
    PERF_CF_HYSTERESIS_SEMANTICS,
    LPWR_SWITCH_SEMANTICS,
    LPWR_TIME_SEMANTICS,
];
pub const LPWR_ENABLED_ENTRIES: &str = "enabled-entries";

/// Zero-RPM enable bits (bits 1 and 2) in fan policy entry flag byte (`0x32`).
pub const FAN_ZERO_RPM_BITS: u8 = 6;
/// Upper ceiling for zero-RPM temperatures (`110 C` in `1/32 C` raw units).
pub const FAN_ZERO_RPM_TEMP_CEILING: u16 = 110 * 32;
/// Lower floor for zero-RPM temperatures (`1/32 C` raw units).
pub const FAN_ZERO_RPM_TEMP_FLOOR: u16 = 1;
/// Lower floor for zero-RPM power thresholds (`1000 mW` = `1 W`).
pub const FAN_ZERO_RPM_POWER_FLOOR: u32 = 1000;
/// Inferred 12V-2x6 top sense code power level in watts.
pub const SENSE_TOP_LEVEL_W: u32 = 600;
/// FXP20.12 unity (`0x1000` = 100%).
pub const PERF_CF_FXP_ONE: u32 = 0x1000;
/// Lowest REL floor offered on GB20x (mV).
pub const REL_FLOOR_MV_GB20X: i64 = 850;
/// Lowest REL floor offered on Ada (mV).
pub const REL_FLOOR_MV_ADA: i64 = 830;

/// Reviewed GB20x PCI device IDs with saved GET captures.
pub const REVIEWED_GB20X_IDS: &[u16] = &[0x2BB4, 0x2B85, 0x2C02, 0x2C05, 0x2C33];

/// Reviewed PERF_CF utilization controllers:
/// `(entry_index, field_part, display_name, domain_id, stock_hysteresis_down, stock_target_raw, stock_jump_raw)`.
pub const PERF_CF_CONTROLLERS: &[(usize, &str, &str, u8, u8, u32, u32)] = &[
    (0, "gpc", "GPC", 0, 9, 1638, 3072),
    (1, "dram", "DRAM", 2, 4, 2129, 2621),
    (2, "vid", "VID", 4, 9, 2662, 3482),
];

// ---------------------------------------------------------------------------
// HARDWARE_TESTED inventory (100% parity with Python registry.py)
// ---------------------------------------------------------------------------

/// Fields tested on hardware per family (`N` matches any fan or connector number).
pub const HARDWARE_TESTED: &[(&str, &[&str])] = &[
    ("power_max_w", &["turing", "ampere", "ada", "gb20x"]),
    ("power_min_w", &["turing", "ampere", "ada", "gb20x"]),
    ("power_default_w", &["turing", "ampere", "ada", "gb20x"]),
    ("connector_N_power_max_w", &["turing"]),
    ("connector_N_power_rated_w", &["turing"]),
    ("gpc_offset_max_mhz", &["ada", "gb20x"]),
    ("memory_offset_min_mhz", &["gb20x"]),
    ("nvvdd_rel_equation_min_mv", &["gb20x"]),
    ("msvdd_rel_equation_min_mv", &["gb20x"]),
    ("nvvdd_rel_equation_max_mv", &["ada"]),
    ("nvvdd_rel_max_mv", &["ada"]),
    ("nvvdd_vmin_mv", &["ada", "gb20x"]),
    ("fan_zero_rpm", &["gb20x"]),
    ("fan_N_zero_rpm_high_temp_c", &["gb20x"]),
    ("fan_N_max_rpm", &["gb20x"]),
    ("fan_N_min_rpm", &["ada", "ampere"]),
    ("fan_N_min_pct", &["ada", "ampere"]),
    ("fan_N_curve_1_rpm", &["ampere"]),
    ("fan_N_curve_1_pct", &["ampere"]),
    ("runtime_voltage_offsets", &["gb20x"]),
    ("runtime_power_limit_unlock", &["turing"]),
    ("notebook_base_tgp_w", &["gb20x"]),
    ("slot_power_rated_w", &["ampere", "ada", "gb20x"]),
    ("slot_power_max_w", &["ampere", "ada", "gb20x"]),
    ("input_current_rated_ma", &["gb20x"]),
    ("input_current_max_ma", &["gb20x", "ada"]),
];

/// Replaces leading `fan_<digits>_` or `connector_<digits>_` with `fan_N_` / `connector_N_`.
pub fn normalize_hardware_tested_key(key: &str) -> String {
    for prefix in ["fan_", "connector_"] {
        if let Some(rest) = key.strip_prefix(prefix) {
            let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits_len > 0 && rest.as_bytes().get(digits_len) == Some(&b'_') {
                return format!("{prefix}N{}", &rest[digits_len..]);
            }
        }
    }
    key.to_string()
}

/// Returns `true` if `HARDWARE_TESTED` lists `key` for `parser`'s family.
pub fn hardware_tested(parser: &RomBackend, key: &str) -> bool {
    let Some(family) = family_name(parser) else {
        return false;
    };
    let normalized = normalize_hardware_tested_key(key);
    HARDWARE_TESTED
        .iter()
        .find(|&&(k, _)| k == normalized)
        .is_some_and(|&(_, families)| families.contains(&family))
}

/// Returns `true` when `key` is experimental on `parser`'s family (inverse of [`hardware_tested`]).
pub fn is_experimental(parser: &RomBackend, key: &str) -> bool {
    !hardware_tested(parser, key)
}

/// Returns `None` for a hardware-tested field in `parser`'s family, else `Some(true)`.
pub fn experimental_flag(parser: &RomBackend, key: &str) -> Option<bool> {
    if hardware_tested(parser, key) {
        None
    } else {
        Some(true)
    }
}

// ---------------------------------------------------------------------------
// Parser / family predicates and structural helpers
// ---------------------------------------------------------------------------

/// Returns `true` when the ROM integrity is valid and (for legacy tables) checksum padding is reviewed.
pub fn can_edit(_image: &BiosImage, parser: &RomBackend) -> bool {
    match parser {
        RomBackend::Blackwell(bw) => bw.integrity_report().valid,
        RomBackend::Table(table) => table.integrity_report().valid && table.checksum_padding_reviewed(),
    }
}

/// Returns `true` for a [`BlackwellRom`] backend.
pub fn is_blackwell(parser: &RomBackend) -> bool {
    matches!(parser, RomBackend::Blackwell(_))
}

/// Returns `true` for an Ada [`TableRom`].
pub fn is_ada(parser: &RomBackend) -> bool {
    matches!(parser, RomBackend::Table(t) if t.family() == Family::Ada)
}

/// Alias matching Python `ada(parser)`.
pub fn ada(parser: &RomBackend) -> bool {
    is_ada(parser)
}

/// Returns `true` for an Ampere [`TableRom`].
pub fn is_ampere(parser: &RomBackend) -> bool {
    matches!(parser, RomBackend::Table(t) if t.family() == Family::Ampere)
}

/// Alias matching Python `ampere(parser)`.
pub fn ampere(parser: &RomBackend) -> bool {
    is_ampere(parser)
}

/// Returns `true` for a Turing [`TableRom`].
pub fn is_turing(parser: &RomBackend) -> bool {
    matches!(parser, RomBackend::Table(t) if t.family() == Family::Turing)
}

/// Alias matching Python `turing(parser)`.
pub fn turing(parser: &RomBackend) -> bool {
    is_turing(parser)
}

/// Returns `"turing"`, `"ampere"`, `"ada"` for a [`TableRom`], or `"gb20x"` for a [`BlackwellRom`].
pub fn family_name(parser: &RomBackend) -> Option<&'static str> {
    match parser {
        RomBackend::Blackwell(_) => Some("gb20x"),
        RomBackend::Table(t) => Some(t.family().as_str()),
    }
}

/// Returns `true` for a recognized GB20x rail table with one (NVVDD) row.
pub fn single_rail(parser: &RomBackend) -> bool {
    let RomBackend::Blackwell(bw) = parser else {
        return false;
    };
    let Ok(at) = bw.pointer('P', 0x68) else {
        return false;
    };
    bw.rail_count(at).map(|c| c == 1).unwrap_or(false)
}

/// Builds the `rail_identity` descriptor object matching Python `rail_identity(...)`.
pub fn rail_identity(
    parser: &RomBackend,
    logical_rail_id: &str,
    rail_index: Option<usize>,
    power_monitor_rail_id: Option<u32>,
    ocp: bool,
) -> Value {
    let reviewed = match parser {
        RomBackend::Blackwell(bw) => REVIEWED_GB20X_IDS.contains(&bw.legacy.device),
        RomBackend::Table(_) => false,
    };
    let index = rail_index.unwrap_or(if logical_rail_id == "NVVDD" { 0 } else { 1 });
    json!({
        "logical_rail_id": logical_rail_id,
        "vbios_row_index": index,
        "api_rail_index": if reviewed { Some(index) } else { None },
        "power_monitor_rail_id": if ocp { power_monitor_rail_id } else { None },
        "api_index_scope": if reviewed { "saved Linux GET mask bits; no live GPU association" } else { "unknown" },
    })
}

/// Returns primary-chain offset `[at]` on Blackwell, or all duplicate chain copies on [`TableRom`].
pub fn copy_offsets_for(parser: &RomBackend, at: usize, size: usize) -> FormatResult<Vec<usize>> {
    match parser {
        RomBackend::Blackwell(_) => Ok(vec![at]),
        RomBackend::Table(table) => table.copy_offsets(at, size),
    }
}

/// Expands `offsets` and optional `layout` across every duplicate image chain on [`TableRom`];
/// leaves Blackwell untouched.
pub fn chain_copies(
    parser: &RomBackend,
    offsets: &[usize],
    size: usize,
    layout: &[LayoutEntry],
) -> FormatResult<(Vec<usize>, Vec<LayoutEntry>)> {
    let RomBackend::Table(table) = parser else {
        return Ok((offsets.to_vec(), layout.to_vec()));
    };
    let mut groups = Vec::with_capacity(offsets.len());
    for &at in offsets {
        groups.push(table.copy_offsets(at, size)?);
    }
    let expanded_layout = layout
        .iter()
        .map(|(value, chunks)| {
            let mut repeated = Vec::new();
            for (chunk, group) in chunks.iter().zip(groups.iter()) {
                for _ in group {
                    repeated.push(chunk.clone());
                }
            }
            (*value, repeated)
        })
        .collect();
    let expanded_offsets = groups.into_iter().flatten().collect();
    Ok((expanded_offsets, expanded_layout))
}

/// Convenience entry point matching Python `field(...)` via [`FieldBuilder`].
pub fn field(key: impl Into<String>, label: impl Into<String>, units: impl Into<String>) -> FieldBuilder {
    FieldBuilder::new(key, label, units)
}

// ---------------------------------------------------------------------------
// Numeric, Decimal, JSON, Formatting, and Packing Helpers
// ---------------------------------------------------------------------------

/// Parses an ASCII numeric string (including scientific notation like `1e5`, `+1.25e-2`) into a finite [`Decimal`].
pub fn parse_finite_decimal(text: &str) -> Option<Decimal> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "nan" | "+nan" | "-nan" | "snan" | "inf" | "+inf" | "-inf" | "infinity" | "+infinity" | "-infinity"
    ) {
        return None;
    }
    if let Ok(d) = Decimal::from_str(s) {
        return Some(d);
    }
    if let Some(stripped) = s.strip_prefix('+') {
        if let Ok(d) = Decimal::from_str(stripped) {
            return Some(d);
        }
    }
    if s.contains(['e', 'E']) {
        // Normalize optional leading '+' on mantissa or exponent for `Decimal::from_scientific`.
        let (mantissa, exp) = s.split_once(['e', 'E'])?;
        let mantissa = mantissa.strip_prefix('+').unwrap_or(mantissa);
        let exp = exp.strip_prefix('+').unwrap_or(exp);
        let normalized = format!("{mantissa}e{exp}");
        if let Ok(d) = Decimal::from_scientific(&normalized) {
            return Some(d);
        }
    }
    None
}

/// Converts a JSON number or numeric string (rejecting booleans/null/objects/arrays) into a finite [`Decimal`].
pub fn value_to_decimal(value: &Value) -> Option<Decimal> {
    match value {
        Value::Number(n) => parse_finite_decimal(&n.to_string()),
        Value::String(s) => parse_finite_decimal(s),
        _ => None,
    }
}

/// Converts an `f64` to a JSON number (`Value::Null` if non-finite).
pub fn json_f64(value: f64) -> Value {
    serde_json::Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

/// Converts an optional `f64` to an optional JSON number.
pub fn json_opt_f64(value: Option<f64>) -> Option<Value> {
    value.and_then(|v| serde_json::Number::from_f64(v).map(Value::Number))
}

/// Converts an `i64` to a JSON integer number.
pub fn json_i64(value: i64) -> Value {
    Value::from(value)
}

/// Converts an `u64` to a JSON unsigned integer number.
pub fn json_u64(value: u64) -> Value {
    Value::from(value)
}

/// Converts a `f64` that holds an exact integer value into `i64`.
pub fn exact_f64_to_i64(value: f64) -> Option<i64> {
    if !value.is_finite() || value.fract() != 0.0 {
        return None;
    }
    if value < (i64::MIN as f64) || value >= 9_223_372_036_854_775_808.0 {
        return None;
    }
    Some(value as i64)
}

/// Formats a temperature stored in `1/32 C` raw units as exact decimal text (`1661 -> "51.90625"`).
pub fn celsius_text(raw: u16) -> String {
    (Decimal::from(raw) / Decimal::from(32)).normalize().to_string()
}

/// Formats a float matching Python's default `{value:g}` specifier (6 significant digits).
pub fn format_g(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() { "-inf" } else { "inf" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    let neg = value.is_sign_negative();
    let abs = value.abs();
    // Format with 5 decimal places in scientific notation (= 6 significant digits).
    let sci = format!("{abs:.5e}");
    let (mantissa, exp_str) = sci.split_once('e').expect("scientific format always contains 'e'");
    let exp: i32 = exp_str.parse().expect("valid exponent");
    let sign = if neg { "-" } else { "" };

    if !(-4..6).contains(&exp) {
        let trimmed = trim_decimal_zeros(mantissa);
        let exp_sign = if exp < 0 { '-' } else { '+' };
        let exp_abs = exp.unsigned_abs();
        format!("{sign}{trimmed}e{exp_sign}{exp_abs:02}")
    } else {
        let decimal_places = (5 - exp).max(0) as usize;
        let fixed = format!("{abs:.decimal_places$}");
        let trimmed = trim_decimal_zeros(&fixed);
        format!("{sign}{trimmed}")
    }
}

fn trim_decimal_zeros(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}

/// Converts a FXP20.12 fraction (`0x1000 = 100%`) to whole percent, rounded half up.
pub fn fxp_percent(raw: u32) -> u32 {
    let val = (Decimal::from(raw) * Decimal::from(100)) / Decimal::from(PERF_CF_FXP_ONE);
    val.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .to_u32()
        .unwrap_or(0)
}

/// Converts whole percent to its nearest FXP20.12 fraction, rounded half up.
pub fn percent_fxp(percent: u32) -> u32 {
    let val = (Decimal::from(percent) * Decimal::from(PERF_CF_FXP_ONE)) / Decimal::from(100);
    val.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .to_u32()
        .unwrap_or(0)
}

/// Packs one `u8` into a 1-byte `Vec<u8>`.
pub fn pack_u8(v: u8) -> Vec<u8> {
    vec![v]
}

/// Packs one `u16` little-endian into a 2-byte `Vec<u8>`.
pub fn pack_u16(v: u16) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Packs one `i16` little-endian into a 2-byte `Vec<u8>`.
pub fn pack_i16(v: i16) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Packs one `u32` little-endian into a 4-byte `Vec<u8>`.
pub fn pack_u32(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Packs one `i32` little-endian into a 4-byte `Vec<u8>`.
pub fn pack_i32(v: i32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Packs one `f32` little-endian into a 4-byte `Vec<u8>`.
pub fn pack_f32(v: f32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// Packs a factory clock entry `(flag: u8, khz: i32)` as `<Bi` (5 bytes).
pub fn pack_flag_i32(flag: u8, v: i32) -> Vec<u8> {
    let b = v.to_le_bytes();
    vec![flag, b[0], b[1], b[2], b[3]]
}

// ---------------------------------------------------------------------------
// Shared fan-stop & voltage-curve domain helpers used by api.rs and resolvers
// ---------------------------------------------------------------------------

/// Returns `true` when the fan policy entry at `at` stores valid zero-RPM stop parameters
/// (`0 < low <= high` at `+30..+34`, and byte `+46 != 0xff`).
pub fn fan_stop_parameters(blob: &[u8], at: usize) -> bool {
    if at + 47 > blob.len() {
        return false;
    }
    let low = u16::from_le_bytes([blob[at + 30], blob[at + 31]]);
    let high = u16::from_le_bytes([blob[at + 32], blob[at + 33]]);
    low > 0 && low <= high && blob[at + 46] != 0xFF
}

/// Returns `true` when GSP-RM validator rules accept the fan-stop block at `at` with bit 1 set:
/// signed `high >= low`, `w44 != 0`, and unless byte `46 == 0xff`, `d38 >= d34` and `w42 != 0`.
pub fn fan_stop_accepted(blob: &[u8], at: usize) -> bool {
    if at + 47 > blob.len() {
        return false;
    }
    let low = i16::from_le_bytes([blob[at + 30], blob[at + 31]]);
    let high = i16::from_le_bytes([blob[at + 32], blob[at + 33]]);
    let d34 = u32::from_le_bytes([blob[at + 34], blob[at + 35], blob[at + 36], blob[at + 37]]);
    let d38 = u32::from_le_bytes([blob[at + 38], blob[at + 39], blob[at + 40], blob[at + 41]]);
    let w42 = u16::from_le_bytes([blob[at + 42], blob[at + 43]]);
    let w44 = u16::from_le_bytes([blob[at + 44], blob[at + 45]]);
    high >= low && w44 != 0 && (blob[at + 46] == 0xFF || (d38 >= d34 && w42 != 0))
}

/// Clamped quadratic voltage equation `min(max(c0 + c1*x + c2*x^2, lo), hi)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClampedQuadratic {
    pub variable: Option<u8>,
    pub lo: f64,
    pub hi: f64,
    pub c0: f64,
    pub c1: f64,
    pub c2: f64,
}

impl ClampedQuadratic {
    /// Evaluates the clamped quadratic at input `x`.
    pub fn eval(self, x: f64) -> f64 {
        (self.c0 + self.c1 * x + self.c2 * x * x).clamp(self.lo, self.hi)
    }
}

/// Rail where evaluated REL exceeds evaluated ALT at some input value `x`.
#[derive(Debug, Clone, PartialEq)]
pub struct RelAboveAlt {
    pub rail: String,
    pub x: f64,
    pub rel_uv: f64,
    pub alt_uv: f64,
    pub alt_floor: bool,
    pub variable: Option<u8>,
    pub rel: ClampedQuadratic,
    pub alt: ClampedQuadratic,
}

/// Decodes one single clamped quadratic voltage equation (type 1, output unit 2, no next link).
pub fn clamped_quadratic(
    blob: &[u8],
    equation_offset: Option<usize>,
    equation_size: usize,
    absent: bool,
    width: usize,
    variables: u8,
) -> Option<ClampedQuadratic> {
    let at = equation_offset?;
    if absent || at.checked_add(equation_size).is_none_or(|end| end > blob.len()) || equation_size < 24 {
        return None;
    }
    let e = &blob[at..at + equation_size];
    let lo = f64::from(f32::from_le_bytes([e[3], e[4], e[5], e[6]]));
    let hi = f64::from(f32::from_le_bytes([e[7], e[8], e[9], e[10]]));
    let c0 = f64::from(f32::from_le_bytes([e[11], e[12], e[13], e[14]]));
    let c1 = f64::from(f32::from_le_bytes([e[15], e[16], e[17], e[18]]));
    let c2 = f64::from(f32::from_le_bytes([e[19], e[20], e[21], e[22]]));
    let link = usize::from(e[2]) | if width == 2 { usize::from(*e.get(24)?) << 8 } else { 0 };
    let no_link = (1usize << (8 * width)) - 1;
    if e[0] != 1 || (e[23] & 15) != 2 || link != no_link || !lo.is_finite() || !hi.is_finite() || lo > hi {
        return None;
    }
    if c1.abs() < VFE_RESIDUE && c2.abs() < VFE_RESIDUE {
        return Some(ClampedQuadratic {
            variable: None,
            lo,
            hi,
            c0,
            c1: 0.0,
            c2: 0.0,
        });
    }
    if e[1] >= variables || ![lo, hi, c0, c1, c2].iter().all(|v| v.is_finite() && v.abs() < 1e30) {
        return None;
    }
    Some(ClampedQuadratic {
        variable: Some(e[1]),
        lo,
        hi,
        c0,
        c1,
        c2,
    })
}

fn clamp_points(equations: &[ClampedQuadratic], extra: &[f64]) -> Vec<f64> {
    let mut points: Vec<f64> = extra.to_vec();
    for eq in equations {
        if eq.c2 != 0.0 {
            points.push(-eq.c1 / (2.0 * eq.c2));
        }
        for v in [eq.lo, eq.hi] {
            if eq.c2 == 0.0 && eq.c1 != 0.0 {
                points.push((v - eq.c0) / eq.c1);
            } else if eq.c2 != 0.0 {
                let disc = eq.c1 * eq.c1 - 4.0 * eq.c2 * (eq.c0 - v);
                if disc >= 0.0 {
                    let root = disc.sqrt();
                    points.push((-eq.c1 - root) / (2.0 * eq.c2));
                    points.push((-eq.c1 + root) / (2.0 * eq.c2));
                }
            }
        }
    }
    if points.is_empty() {
        return vec![0.0];
    }
    points.sort_by(|a, b| a.total_cmp(b));
    points.dedup();
    let lo_ext = points[0] - 1.0;
    let hi_ext = *points.last().unwrap() + 1.0;
    points.insert(0, lo_ext);
    points.push(hi_ext);
    points.sort_by(|a, b| a.total_cmp(b));
    points.dedup();
    points
}

fn rel_alt_peak(rel: ClampedQuadratic, alt: ClampedQuadratic) -> (f64, f64) {
    let mut extra = Vec::new();
    if rel.c2 != alt.c2 {
        extra.push(-(rel.c1 - alt.c1) / (2.0 * (rel.c2 - alt.c2)));
    }
    let pts = clamp_points(&[rel, alt], &extra);
    let mut best_x = pts[0];
    let mut best_diff = rel.eval(best_x) - alt.eval(best_x);
    for &x in &pts[1..] {
        let diff = rel.eval(x) - alt.eval(x);
        if diff > best_diff {
            best_diff = diff;
            best_x = x;
        }
    }
    (best_x, best_diff)
}

/// Evaluates all rails whose REL clamped quadratic rises above ALT somewhere (> 1 uV).
pub fn rel_above_alt(parser: &RomBackend) -> Vec<RelAboveAlt> {
    struct RoleEquationRef {
        rail: String,
        role: String,
        equation_offset: Option<usize>,
        equation_size: usize,
        absent: bool,
    }
    type RoleEqSpan = (Option<usize>, usize, bool);

    let (blob, width, vfe, entries): (&[u8], usize, usize, Vec<RoleEquationRef>) = match parser {
        RomBackend::Blackwell(bw) => {
            let Ok(records) = bw.rail_equations() else {
                return Vec::new();
            };
            let Ok(vfe) = bw.pointer('P', 0x20) else {
                return Vec::new();
            };
            let list = records
                .into_iter()
                .map(|r| RoleEquationRef {
                    rail: r.logical_rail_id,
                    role: r.role,
                    equation_offset: r.equation_offset,
                    equation_size: r.equation_size,
                    absent: r.absent,
                })
                .collect();
            (bw.blob(), 2, vfe, list)
        }
        RomBackend::Table(table) => {
            let Ok(records) = table.rail_equations() else {
                return Vec::new();
            };
            let Ok(layout) = table.rails_layout() else {
                return Vec::new();
            };
            let (_, width) = table.equation_layout();
            let list = records
                .into_iter()
                .map(|r| RoleEquationRef {
                    rail: r.logical_rail_id,
                    role: r.role,
                    equation_offset: r.equation_offset,
                    equation_size: r.equation_size,
                    absent: r.absent,
                })
                .collect();
            (table.blob(), width, layout.vfe, list)
        }
    };

    let Some(&variables) = blob.get(vfe + 3) else {
        return Vec::new();
    };
    let mut rail_order: Vec<String> = Vec::new();
    let mut by_rail: BTreeMap<String, BTreeMap<String, RoleEqSpan>> = BTreeMap::new();
    for entry in entries {
        if !by_rail.contains_key(&entry.rail) {
            rail_order.push(entry.rail.clone());
        }
        by_rail
            .entry(entry.rail)
            .or_default()
            .insert(entry.role, (entry.equation_offset, entry.equation_size, entry.absent));
    }

    let mut found = Vec::new();
    for rail in rail_order {
        let Some(roles) = by_rail.get(&rail) else {
            continue;
        };
        let (Some(&(rel_off, rel_size, rel_abs)), Some(&(alt_off, alt_size, alt_abs))) =
            (roles.get("REL"), roles.get("ALT"))
        else {
            continue;
        };
        let (Some(rel), Some(alt)) = (
            clamped_quadratic(blob, rel_off, rel_size, rel_abs, width, variables),
            clamped_quadratic(blob, alt_off, alt_size, alt_abs, width, variables),
        ) else {
            continue;
        };
        if rel.variable.is_some() && alt.variable.is_some() && rel.variable != alt.variable {
            continue;
        }
        let (x, excess) = rel_alt_peak(rel, alt);
        if excess > 1.0 {
            let rel_pts = clamp_points(&[rel], &[]);
            let top = rel_pts.iter().map(|&p| rel.eval(p)).fold(f64::NEG_INFINITY, f64::max);
            let raised = ClampedQuadratic {
                hi: alt.hi.max(top),
                ..alt
            };
            found.push(RelAboveAlt {
                rail,
                x,
                rel_uv: rel.eval(x),
                alt_uv: alt.eval(x),
                alt_floor: alt.variable.is_some() && rel_alt_peak(rel, raised).1 > 1.0,
                variable: rel.variable.or(alt.variable),
                rel,
                alt,
            });
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Shared evidence JSON objects and Turing prose fragments used across modules
// ---------------------------------------------------------------------------

pub const TURING_DECODES: &str = "the table decodes like the Ampere one on the Turing images examined";
pub const TURING_NOTE: &str = "the table decodes like the Ampere one on the Turing images examined; on one RTX 2080 Ti (Windows loader) the override loaded and nvidia-smi reported an edited TGP although the signed hash list over this table, which the editor cannot update, was left stale; under load that card stopped near 300 W with the connector power rows at stock and reached about 458 W with them raised to 250 W each; on one RTX 2070 a power limit raised from 200 to 225 W loaded (Windows loader) and the card reached 225 W";
pub const TURING_UNTESTED: &str = "not hardware-tested on Turing; the signed hash list over this table is left stale, as for the board and connector power, whose edits a driver used on one RTX 2080 Ti";
pub const TURING_CHANNEL_FORMAT: &str = "Turing power row class/unit flags (byte 0) and channel (byte 1); power channel table P+0x3c v0x20, 20 entries of 22 bytes: class 5 single input at 12 V (bytes 2..7), rail byte 1, no parameter but the current correction offset (bytes 10..13, nvgpu curr_corr_offset) and the provider byte 15";
pub const TURING_TGP_LINKS: &str = "the relationship entries of the TGP policy name rows 3, 4, 5, 7, 8, 9 and 13 on the RTX 2080 Ti (the slot and connector power and current rows and the NVVDD current row; meaning of the link unknown) and none of them on the GTX 1630 and 1650 images";

pub fn third_party_evidence() -> Value {
    json!({
        "kind": "third-party-research",
        "source": "independent GB202 research (see acknowledgements)",
        "use": "cross-check only; structural parsing and writers are independent",
    })
}

pub fn nvml_capture() -> Value {
    json!({
        "kind": "read-only-nvml-correlation",
        "source": "read-only NVML capture",
        "set_tested": false,
    })
}

pub fn default_limit_evidence() -> Value {
    json!({
        "kind": "read-only-nvml-correlation",
        "source": "read-only NVML capture",
        "set_tested": false,
        "relation": "NVML default power limit = stored TGP rated value",
        "api": "nvmlDeviceGetPowerManagementDefaultLimit",
        "scope": "seven reviewed GB202/GB203 devices and the reviewed Ada device",
    })
}

pub fn gpc_units_evidence() -> Value {
    json!({
        "kind": "read-only-nvml-correlation",
        "source": "read-only NVML capture",
        "set_tested": false,
        "relation": "NVML MHz = table MHz",
        "api": "nvmlDeviceGetGpcClkMinMaxVfOffset",
        "observed": "-1000..1000 for table rows -1000..1000",
        "scope": "seven reviewed GB202/GB203 devices",
    })
}

pub fn dram_min_units_evidence() -> Value {
    json!({
        "kind": "read-only-nvml-correlation",
        "source": "read-only NVML capture",
        "set_tested": false,
        "relation": "NVML MHz = 2 * table MHz",
        "api": "nvmlDeviceGetMemClkMinMaxVfOffset",
        "observed": "minimum -2000 for table -1000; maxima 12000/13000 for tables 6000/6500",
        "scope": "seven reviewed GB202/GB203 devices",
    })
}

pub fn ada_structural_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "Ada VBIOS corpus, 19 parseable images",
        "set_tested": false,
        "runtime_get": false,
    })
}

pub fn ampere_structural_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "Ampere VBIOS corpus, 35 parseable GA102-GA107 images",
        "set_tested": false,
        "runtime_get": false,
    })
}

pub fn turing_structural_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "Turing VBIOS corpus, 25 TU102-TU117 images",
        "set_tested": false,
        "runtime_get": false,
    })
}

pub fn turing_xoc_evidence() -> Value {
    json!({
        "kind": "vendor-image-comparison",
        "source": "ASUS RTX 2080 Ti XOC vendor image against the stock TU102 images",
        "set_tested": false,
    })
}

pub fn selector_evidence() -> Value {
    json!({
        "kind": "saved-get-selector-correlation",
        "source": "saved runtime GET capture",
        "comparisons": "36/36 fields across six Blackwell rows",
        "set_tested": false,
        "format": "Blackwell rail30/05/41/02 and VFE30/0e/1d/ff/19",
    })
}

pub fn ocp_evidence() -> Value {
    json!({
        "kind": "saved-get-policy-monitor-correlation",
        "source": "saved runtime GET capture",
        "format": "GB20x power40/38-or-3d/66/14 rows13/14; class6 monitor",
        "set_tested": false,
        "indices_matched": "134/134",
        "units_basis": "saved GET INFO+8 is 1 (mA) on rows 13/14",
    })
}

pub fn structural_row_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed Blackwell structural row comparison",
        "scope": "RTX PRO 6000 Blackwell Workstation Edition 98.02.81.00.07, RTX 5060 Ti 98.06.39.00.B2, RTX 5070 98.05.28.00.1B, RTX PRO 4500 Blackwell 98.03.A2.00.01",
        "set_tested": false,
        "runtime_get": false,
    })
}

pub fn notebook_ocp_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed Blackwell notebook table layout",
        "scope": "RTX 5080 Laptop GPU 98.03.5C.00.F2 (10de:2c59), RTX 5090 Laptop GPU 98.03.5C.00.72 (10de:2c18)",
        "set_tested": false,
        "runtime_get": false,
        "format": "GB20x notebook rows13/14 type7; monitors 27/28",
        "observation": "rows 13/14 equal the GET-reviewed Max-Q rows byte for byte (range bytes excluded); monitors 27/28 -> power channels and devices byte-identical to the reviewed NVVDD/MSVDD outputs; any image with the notebook power layout and the two-row rail table whose rows and chains match is recognized, whatever its device; the chain is checked on GET-reviewed desktop IDs too",
    })
}

pub fn desktop_ocp_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed Blackwell structural row comparison",
        "scope": "RTX PRO 4500 Blackwell 98.03.A2.00.01 (10de:2c31)",
        "set_tested": false,
        "runtime_get": false,
        "format": "GB20x desktop rows13/14 type7; monitors 13/12",
        "observation": "rows 13/14 equal the GET-reviewed desktop rows byte for byte (range bytes excluded); monitors 13/12 -> power channels and devices byte-identical to the reviewed NVVDD/MSVDD outputs; accepted only on the listed device IDs",
    })
}

pub fn single_rail_ocp_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed Blackwell structural row comparison",
        "scope": "RTX PRO 6000 Blackwell Workstation Edition 98.02.81.00.07, RTX 5060 Ti 98.06.39.00.B2, RTX 5070 98.05.28.00.1B, RTX PRO 4500 Blackwell 98.03.A2.00.01",
        "set_tested": false,
        "runtime_get": false,
        "format": "GB20x single-rail row13 type7; monitor 26",
        "observation": "row13 monitor 26 -> power channel 26 (P+0x3c) and power device 9 (P+0x28) are byte-identical to the NVVDD output channel 13 (27 on Max-Q) and its device in all seven GET-reviewed sources; the MSVDD channel and device are disabled",
    })
}

pub fn notebook_single_rail_ocp_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed Blackwell notebook table layout",
        "scope": "RTX 5050 Laptop GPU 98.07.29.00.7E (10de:2d98)",
        "set_tested": false,
        "runtime_get": false,
        "format": "GB20x notebook single-rail row13 type7; monitor 26",
        "observation": "the notebook power layout on the one-row (NVVDD) rail table; row13 equals the single-rail row of the RTX PRO 6000 Workstation, RTX 5060 Ti and RTX 5070 byte for byte (range bytes excluded), and monitor 26 -> power channel 26 (P+0x3c) and power device 9 (P+0x28) are byte-identical to the NVVDD output channel and device of all seven GET-reviewed sources; any image with this layout and rail table whose row and chain match is recognized, whatever its device; row14 is not read as an MSVDD limit; no saved GET, and runtime SET and enforcement are untested on these laptops",
    })
}

/// Helper to merge extra JSON key-value pairs into a cloned JSON object (equivalent to Python `dict(base, ...)`).
pub fn extend_json_object(mut base: Value, extra: Value) -> Value {
    if let (Some(dst), Value::Object(src)) = (base.as_object_mut(), extra) {
        for (k, v) in src {
            dst.insert(k, v);
        }
    }
    base
}

/// Convenience helper checking whether `bindings` contains a key.
pub fn has_binding_key(bindings: &[FieldBinding], key: &str) -> bool {
    bindings.iter().any(|b| b.descriptor.key == key)
}

/// Computes `min` and `max` bounds over a slice of `u32`, returning `None` if empty.
pub fn min_max_u32(values: &[u32]) -> Option<(u32, u32)> {
    let first = *values.first()?;
    Some(
        values
            .iter()
            .copied()
            .fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v))),
    )
}
