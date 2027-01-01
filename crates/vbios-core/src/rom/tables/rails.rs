//! Voltage rail tables, VFE equations, VMIN trees/clones, follow-OV, fixed rails, and external VFE index names.

use crate::errors::{FormatError, FormatResult};
use crate::families::Family;
use crate::rom::structure::{
    quadratic_span, read_f32, read_u32, vfe_clamp_state, vfe_free_slot, vfe_range, vfe_range_with, vfe_referrers,
    vfe_tree, VfeClampState, VfeLinkKind, VFE_CRITERION_EQUATION, VFE_UNCLAMPED,
};
use crate::rom::tables::constants::{
    equation_index_layout, ADA_RAIL_HEADER, ADA_ROLE_OFFSETS, ADA_ROW_SELECTOR_BYTES, ADA_VFE_PREFIX, ADA_VMIN_OFFSET,
    AMPERE_RAIL_HEADERS, AMPERE_RAIL_NAMES, AMPERE_VFE_PREFIX, EQUATION_INDEX_POINTERS, TURING_BOOT_OFFSET,
    TURING_MARGIN_OFFSET, TURING_RAIL_HEADER, TURING_ROLE_OFFSETS, TURING_VFE_PREFIX, TURING_VMIN_OFFSET,
    VFE_FUSE_VARIABLE,
};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One rail row entry discovered by [`TableRom::rails_layout`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailEntryInfo {
    pub index: usize,
    pub name: &'static str,
    pub row: usize,
    /// Selectors in canonical role order (`REL`, `ALT`, `OV`, and `VMIN` on Ada/Ampere).
    pub selectors: Vec<(&'static str, u8)>,
}

impl RailEntryInfo {
    /// Looks up a selector byte by role name (`"REL"`, `"ALT"`, `"OV"`, `"VMIN"`).
    pub fn selector(&self, role: &str) -> Option<u8> {
        self.selectors.iter().find_map(|&(k, v)| (k == role).then_some(v))
    }

    /// Returns the selectors as a sorted map.
    pub fn selector_map(&self) -> BTreeMap<String, u8> {
        self.selectors.iter().map(|&(k, v)| (k.to_string(), v)).collect()
    }
}

/// Validated voltage rail and VFE table layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailsLayout {
    pub rails: Vec<RailEntryInfo>,
    pub vfe: usize,
    pub base: usize,
    pub count: usize,
}

/// Input variable metadata attached to a [`RailLimit`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailInputVariable {
    pub index: usize,
    pub offset: usize,
    #[serde(rename = "type")]
    pub var_type: u8,
    pub meaning: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thermal_channel: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units_inferred: Option<String>,
}

/// Validated REL voltage limit equation for one rail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailLimit {
    pub rail_index: usize,
    pub rail_name_inferred: String,
    pub rail_entry: usize,
    pub rel_equation_index_inferred: usize,
    pub equation_offset: usize,
    pub equation_type: u8,
    pub output_minimum_uv: f64,
    pub output_maximum_uv: f64,
    pub maximum_offset: usize,
    pub equation_coefficients: [f64; 3],
    pub equation_kind: String,
    pub editable_ceiling: bool,
    pub thermal_derating_preserved: bool,
    pub input_variable: RailInputVariable,
}

/// One selector role (`REL`, `ALT`, `OV`, `VMIN`) of a logic rail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailEquation {
    pub logical_rail_id: String,
    pub rail_index: usize,
    pub rail_entry: usize,
    pub role: String,
    pub selector_offset: usize,
    pub selector_width_bits: u8,
    pub selector_raw: u8,
    pub absent: bool,
    pub boot_voltage_uv: u32,
    pub equation_offset: Option<usize>,
    pub maximum_offset: Option<usize>,
    pub equation_size: usize,
    pub output_minimum_uv: Option<f64>,
    pub output_maximum_uv: Option<f64>,
    pub layout_recognized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub equation_type: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_unit_code: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_flags: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub equation_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editable_ceiling: Option<bool>,
}

/// Ada constant equation sharing the evaluated VMIN equation (`coupled` / `decoupled` clone state).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VminClone {
    pub state: String,
    pub referrer: usize,
    pub referrer_offset: usize,
    pub slot: usize,
    pub slot_offset: usize,
    pub stock_uv: f64,
    pub clone: [u8; 25],
    pub constant_uv: f64,
    pub memory_mhz: Vec<u16>,
    pub idle_memory_mhz: u16,
}

/// Ada/Ampere VMIN equation tree or per-chip quadratic clamp descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VminTree {
    pub state: String,
    pub kind: String,
    pub pinned_uv: Option<f64>,
    pub nodes: usize,
    pub stock_clamp: [u8; 8],
}

/// Evaluated VMIN equation state for one rail (`row + 7` on Ada/Ampere, `row + 9` on Turing).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailVmin {
    pub logical_rail_id: String,
    pub rail_index: usize,
    pub rail_entry: usize,
    pub selector_offset: usize,
    pub selector_raw: u8,
    pub equation_offset: Option<usize>,
    pub equation_size: usize,
    pub equation_type: Option<u8>,
    pub value_uv: Option<f64>,
    pub pinned: bool,
    pub rel_lowest_uv: Option<f64>,
    pub added_uv: Option<(f64, f64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highest_uv: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree: Option<VminTree>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clone: Option<VminClone>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

/// Turing boot voltage equation selector (`1x` rail row byte 8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailBootEquation {
    pub logical_rail_id: String,
    pub rail_index: usize,
    pub selector_offset: usize,
    pub selector_raw: u8,
    pub equation_offset: usize,
    pub equation_size: usize,
}

/// Dedicated NVVDD OV constant equation usable for flat follow-OV (`REL = ALT = OV`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowOvEquation {
    pub index: usize,
    pub offset: usize,
    pub value_uv: f64,
    pub dedicated: bool,
}

/// Result of [`TableRom::follow_ov_equation`]: either a dedicated equation or a refusal diagnostic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FollowOvResult {
    Equation(FollowOvEquation),
    Diagnostic(String),
}

impl FollowOvResult {
    /// Returns the equation descriptor when dedicated.
    pub fn as_equation(&self) -> Option<&FollowOvEquation> {
        match self {
            Self::Equation(eq) => Some(eq),
            Self::Diagnostic(_) => None,
        }
    }

    /// Returns the refusal diagnostic string when unavailable.
    pub fn as_diagnostic(&self) -> Option<&str> {
        match self {
            Self::Equation(_) => None,
            Self::Diagnostic(msg) => Some(msg),
        }
    }
}

/// Fixed-value analysis for one role (`REL` or `ALT`) of a rail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailFixedRole {
    pub role: String,
    pub selector_raw: u8,
    pub selector_offset: usize,
    pub equation_offset: usize,
    pub equation_kind: String,
    pub minimum_uv: f64,
    pub maximum_uv: f64,
    pub value_uv: f64,
    pub fixed: bool,
    pub lowest_uv: Option<f64>,
    pub highest_uv: Option<f64>,
    pub maximum_offset: usize,
    pub value_offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

/// Fixed-voltage summary for one rail (`REL`, `ALT`, `OV`, and boot voltage).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailFixed {
    pub rail_entry: usize,
    pub selectors: BTreeMap<String, u8>,
    pub roles: BTreeMap<String, Option<RailFixedRole>>,
    pub ov_uv: Option<f64>,
    pub boot_uv: u32,
}

type SelectorList = Vec<(&'static str, u8)>;
type AdaRailInfo = (usize, usize, usize, usize, SelectorList);

enum VminTreeCheck {
    NotApplicable,
    Diagnostic(String),
    Tree(VminTree),
}

/// Formats `v` identically to Python's `f"{v:g}"` (6 significant digits, trimmed zeros).
pub(crate) fn format_py_g(v: f64) -> String {
    if v.is_nan() {
        return "nan".to_string();
    }
    if v.is_infinite() {
        return if v.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    let sign = if v.is_sign_negative() { "-" } else { "" };
    let abs = v.abs();
    if abs == 0.0 {
        return format!("{sign}0");
    }
    let sci = format!("{abs:.5e}");
    let (mant, exp_str) = sci.split_once('e').unwrap();
    let exp: i32 = exp_str.parse().unwrap();
    if (-4..6).contains(&exp) {
        let decimals = (5 - exp).max(0) as usize;
        let fixed = format!("{abs:.decimals$}");
        let trimmed = if fixed.contains('.') {
            fixed.trim_end_matches('0').trim_end_matches('.')
        } else {
            fixed.as_str()
        };
        format!("{sign}{trimmed}")
    } else {
        let trimmed_mant = if mant.contains('.') {
            mant.trim_end_matches('0').trim_end_matches('.')
        } else {
            mant
        };
        let exp_sign = if exp < 0 { '-' } else { '+' };
        format!("{sign}{trimmed_mant}e{exp_sign}{:02}", exp.unsigned_abs())
    }
}

impl TableRom {
    /// Returns `(equation_size, link_width_bytes)`: `(25, 2)` on Ada, `(24, 1)` on Ampere and Turing.
    pub fn equation_layout(&self) -> (usize, usize) {
        if matches!(self.family, Family::Ampere | Family::Turing) {
            (24, 1)
        } else {
            (25, 2)
        }
    }

    fn role_offsets(&self) -> &'static [(&'static str, usize)] {
        if self.family == Family::Turing {
            &TURING_ROLE_OFFSETS
        } else {
            &ADA_ROLE_OFFSETS
        }
    }

    fn selectors_for_row(&self, row: usize, count: usize, nvvdd: bool) -> FormatResult<Vec<(&'static str, u8)>> {
        let b = &self.blob;
        if self.family == Family::Turing {
            let rel = b[row + 4];
            let alt = b[row + 5];
            let ov = b[row + 6];
            let boot = b[row + TURING_BOOT_OFFSET];
            let vmin = b[row + TURING_VMIN_OFFSET];
            let ordered = rel < boot && (alt == 0xFF || (rel < alt && alt < boot));
            let followed = rel == ov && (alt == 0xFF || alt == ov);
            if rel == 0xFF
                || ov == 0xFF
                || boot == 0xFF
                || vmin == 0xFF
                || (vmin as usize) >= count
                || ov == 0
                || boot != ov - 1
                || ov == 0xFF
                || vmin != ov + 1
                || !(ordered || followed)
                || b[row + TURING_MARGIN_OFFSET] != 0xFF
            {
                return Err(FormatError::new(
                    "unvalidated Turing rail selectors (expected REL < ALT < BOOT or REL = ALT = OV, BOOT = OV - 1, VMIN = OV + 1, no margin limit)",
                ));
            }
            return Ok(vec![("REL", rel), ("ALT", alt), ("OV", ov)]);
        }

        let mut selectors = Vec::with_capacity(ADA_ROLE_OFFSETS.len());
        for &(role, offset) in &ADA_ROLE_OFFSETS {
            selectors.push((role, b[row + offset]));
        }
        let rel = selectors[0].1;
        let alt = selectors[1].1;
        let ov = selectors[2].1;
        let vmin = selectors[3].1;
        let ordered = rel < vmin && ov > 0 && vmin == ov - 1 && (alt == 0xFF || (rel < alt && alt < vmin));
        let followed = nvvdd && rel == ov && (alt == 0xFF || alt == ov) && ov > 0 && vmin == ov - 1;
        if rel == 0xFF || ov == 0xFF || vmin == 0xFF || (ov as usize) >= count || !(ordered || followed) {
            let family = if self.family == Family::Ada { "Ada" } else { "Ampere" };
            return Err(FormatError::new(format!(
                "unvalidated {family} rail selectors (expected REL < ALT < VMIN = OV - 1)"
            )));
        }
        Ok(selectors)
    }

    fn ada_rail(&self) -> FormatResult<AdaRailInfo> {
        let rail = self.pointer('P', 0x68)?;
        let vfe = self.pointer('P', 0x20)?;
        let b = &self.blob;
        if b[rail..rail + 5] != ADA_RAIL_HEADER {
            return Err(FormatError::new(
                "unvalidated rail layout; expected single V20 logic rail",
            ));
        }
        if b[vfe..vfe + 5] != ADA_VFE_PREFIX {
            return Err(FormatError::new("unvalidated Ada VFE dimensions"));
        }
        self.owner(rail, 5 + 0x1F)?;
        let row = rail + 5;
        let count = (b[vfe + 5] as usize) | ((b[vfe + 10] as usize) << 8);
        let base = vfe + b[vfe + 1] as usize + (b[vfe + 2] as usize) * (b[vfe + 3] as usize);
        if count == 0 {
            return Err(FormatError::new("Ada VFE table has no equations"));
        }
        self.owner(vfe, (base - vfe) + 25 * count)?;
        let selectors = self.selectors_for_row(row, count, true)?;
        Ok((row, vfe, base, count, selectors))
    }

    /// Validates and returns the rail rows, VFE table offset, equation base, and equation count.
    pub fn rails_layout(&self) -> FormatResult<RailsLayout> {
        if !matches!(self.family, Family::Ampere | Family::Turing) {
            let (row, vfe, base, count, selectors) = self.ada_rail()?;
            return Ok(RailsLayout {
                rails: vec![RailEntryInfo {
                    index: 0,
                    name: "NVVDD",
                    row,
                    selectors,
                }],
                vfe,
                base,
                count,
            });
        }
        let rail = self.pointer('P', 0x68)?;
        let vfe = self.pointer('P', 0x20)?;
        let b = &self.blob;
        let header: [u8; 5] = b[rail..rail + 5].try_into().unwrap();
        let (name, rails_count, size, prefix, layout_desc) = if self.family == Family::Turing {
            let count = (header == TURING_RAIL_HEADER).then_some(1);
            (
                "Turing",
                count,
                0x0Eusize,
                &TURING_VFE_PREFIX,
                "one 1x rail of 14 bytes",
            )
        } else {
            let count = AMPERE_RAIL_HEADERS
                .iter()
                .find_map(|&(h, c)| (h == header).then_some(c));
            (
                "Ampere",
                count,
                0x11usize,
                &AMPERE_VFE_PREFIX,
                "one or two V20 rails of 17 bytes",
            )
        };
        let Some(rails_count) = rails_count else {
            return Err(FormatError::new(format!(
                "unvalidated {name} rail layout; expected {layout_desc}"
            )));
        };
        if &b[vfe..vfe + 5] != prefix {
            return Err(FormatError::new(format!("unvalidated {name} VFE dimensions")));
        }
        self.owner(rail, 5 + size * rails_count)?;
        let count = b[vfe + 5] as usize;
        let base = vfe + b[vfe + 1] as usize + (b[vfe + 2] as usize) * (b[vfe + 3] as usize);
        if count == 0 {
            return Err(FormatError::new(format!("{name} VFE table has no equations")));
        }
        self.owner(vfe, (base - vfe) + 24 * count)?;
        let mut rails = Vec::with_capacity(rails_count);
        for (i, &rail_name) in AMPERE_RAIL_NAMES.iter().enumerate().take(rails_count) {
            let row = rail + 5 + size * i;
            let selectors = self.selectors_for_row(row, count, i == 0)?;
            rails.push(RailEntryInfo {
                index: i,
                name: rail_name,
                row,
                selectors,
            });
        }
        Ok(RailsLayout {
            rails,
            vfe,
            base,
            count,
        })
    }

    fn ada_references(&self, base: usize, count: usize) -> Option<BTreeSet<usize>> {
        let b = &self.blob;
        let (size, width) = self.equation_layout();
        let none = (1usize << (8 * width)) - 1;
        let high = |e: &[u8], k: usize| -> usize {
            if width == 2 {
                (e[k] as usize) << 8
            } else {
                0
            }
        };
        let mut refs = BTreeSet::new();
        for i in 0..count {
            let e = &b[base + size * i..base + size * i + size];
            if e[0] == 0 {
                continue;
            }
            if e[0] > 4 {
                return None;
            }
            let mut links = Vec::with_capacity(4);
            links.push((e[2] as usize) | high(e, 24));
            if e[0] == 3 {
                links.push((e[15] as usize) | high(e, 19));
                links.push((e[16] as usize) | high(e, 20));
                if (e[23] & VFE_CRITERION_EQUATION) != 0 {
                    links.push((e[11] as usize) | ((e[12] as usize) << 8));
                }
            } else if e[0] == 2 {
                links.push((e[11] as usize) | high(e, 15));
                links.push((e[12] as usize) | high(e, 16));
            }
            for link in links {
                if link != none {
                    refs.insert(link);
                }
            }
        }
        Some(refs)
    }

    fn ada_equation_kind(
        &self,
        vfe: usize,
        base: usize,
        index: usize,
        refs: Option<&BTreeSet<usize>>,
        roles: &[u8],
    ) -> &'static str {
        let b = &self.blob;
        let (size, width) = self.equation_layout();
        let none = (1usize << (8 * width)) - 1;
        let at = base + size * index;
        if b[at] != 1 {
            return match b[at] {
                2 => "min-max",
                3 => "compare",
                4 => "fixed-point",
                _ => "unknown",
            };
        }
        if (b[at + 23] & 15) != 2 {
            return "non-voltage";
        }
        let lo = f32::from_le_bytes(b[at + 3..at + 7].try_into().unwrap()) as f64;
        let hi = f32::from_le_bytes(b[at + 7..at + 11].try_into().unwrap()) as f64;
        let c0 = f32::from_le_bytes(b[at + 11..at + 15].try_into().unwrap()) as f64;
        let c1 = f32::from_le_bytes(b[at + 15..at + 19].try_into().unwrap()) as f64;
        let c2 = f32::from_le_bytes(b[at + 19..at + 23].try_into().unwrap()) as f64;
        if ![lo, hi, c0, c1, c2].iter().all(|x| x.is_finite()) || !(0.0 <= lo && lo <= hi) {
            return "invalid";
        }
        let next = (b[at + 2] as usize) | if width == 2 { (b[at + 24] as usize) << 8 } else { 0 };
        if next != none {
            return "chained";
        }
        if refs.is_none_or(|r| r.contains(&index)) {
            return "shared";
        }
        if c1 == 0.0 && c2 == 0.0 {
            return "constant";
        }
        let variable = b[at + 1] as usize;
        if variable >= b[vfe + 3] as usize || b[vfe + b[vfe + 1] as usize + variable * (b[vfe + 2] as usize)] != 3 {
            return "non-temperature";
        }
        if roles.iter().filter(|&&r| (r as usize) == index).count() > 1 {
            "shared"
        } else {
            "temperature-derated"
        }
    }

    /// Parses and validates the REL voltage limit equation of every logic rail.
    pub fn rail_limits(&self) -> FormatResult<Vec<RailLimit>> {
        let layout = self.rails_layout()?;
        let b = &self.blob;
        let size = self.equation_layout().0;
        let refs = self.ada_references(layout.base, layout.count);
        let mut result = Vec::with_capacity(layout.rails.len());
        for rail in &layout.rails {
            let index = rail.selector("REL").unwrap() as usize;
            let equation = layout.base + index * size;
            self.owner(equation, size)?;
            if b[equation] == 3 {
                return Err(FormatError::new(
                    "REL equation is a compare expression on fused inputs; read-only",
                ));
            }
            if b[equation] != 1 || (b[equation + 23] & 15) != 2 {
                return Err(FormatError::new("REL equation is not a quadratic voltage output"));
            }
            let lo = read_f32(b, equation + 3)? as f64;
            let hi = read_f32(b, equation + 7)? as f64;
            let c0 = read_f32(b, equation + 11)? as f64;
            let c1 = read_f32(b, equation + 15)? as f64;
            let c2 = read_f32(b, equation + 19)? as f64;
            if ![lo, hi, c0, c1, c2].iter().all(|x| x.is_finite()) || !(0.0 <= lo && lo <= hi) {
                return Err(FormatError::new("invalid REL equation bounds/coefficients"));
            }
            let var_index = b[equation + 1] as usize;
            if var_index >= b[layout.vfe + 3] as usize {
                return Err(FormatError::new("REL variable index exceeds VFE variable table"));
            }
            let variable = layout.vfe + b[layout.vfe + 1] as usize + var_index * (b[layout.vfe + 2] as usize);
            self.owner(variable, 25)?;
            let constant = c1 == 0.0 && c2 == 0.0;
            if b[variable] != 3 && !constant {
                return Err(FormatError::new(
                    "unvalidated REL input variable (expected temperature)",
                ));
            }
            let role_vals: Vec<u8> = rail.selectors.iter().map(|&(_, v)| v).collect();
            let kind = self.ada_equation_kind(layout.vfe, layout.base, index, refs.as_ref(), &role_vals);
            let sensed = if b[variable] == 3 {
                RailInputVariable {
                    index: var_index,
                    offset: variable,
                    var_type: 3,
                    meaning: "sensed temperature".to_string(),
                    thermal_channel: Some(b[variable + 9]),
                    units_inferred: Some("degrees Celsius".to_string()),
                }
            } else {
                RailInputVariable {
                    index: var_index,
                    offset: variable,
                    var_type: b[variable],
                    meaning: "not read by a constant equation".to_string(),
                    thermal_channel: None,
                    units_inferred: None,
                }
            };
            result.push(RailLimit {
                rail_index: rail.index,
                rail_name_inferred: rail.name.to_string(),
                rail_entry: rail.row,
                rel_equation_index_inferred: index,
                equation_offset: equation,
                equation_type: b[equation],
                output_minimum_uv: lo,
                output_maximum_uv: hi,
                maximum_offset: equation + 7,
                equation_coefficients: [c0, c1, c2],
                equation_kind: kind.to_string(),
                editable_ceiling: kind == "temperature-derated",
                thermal_derating_preserved: true,
                input_variable: sensed,
            });
        }
        Ok(result)
    }

    /// Parses the `REL`/`ALT`/`OV`/`VMIN` selector roles of every logic rail.
    pub fn rail_equations(&self) -> FormatResult<Vec<RailEquation>> {
        let layout = self.rails_layout()?;
        let refs = self.ada_references(layout.base, layout.count);
        let size = self.equation_layout().0;
        let role_offsets = self.role_offsets();
        let mut result = Vec::with_capacity(layout.rails.len() * role_offsets.len());
        for rail in &layout.rails {
            let role_vals: Vec<u8> = rail.selectors.iter().map(|&(_, v)| v).collect();
            let boot_voltage_uv = read_u32(&self.blob, rail.row)?;
            for &(role, offset) in role_offsets {
                let selector = rail.selector(role).unwrap();
                let absent = selector == 0xFF;
                let mut item = RailEquation {
                    logical_rail_id: rail.name.to_string(),
                    rail_index: rail.index,
                    rail_entry: rail.row,
                    role: role.to_string(),
                    selector_offset: rail.row + offset,
                    selector_width_bits: 8,
                    selector_raw: selector,
                    absent,
                    boot_voltage_uv,
                    equation_offset: None,
                    maximum_offset: None,
                    equation_size: size,
                    output_minimum_uv: None,
                    output_maximum_uv: None,
                    layout_recognized: false,
                    equation_type: None,
                    output_unit_code: None,
                    output_flags: None,
                    equation_kind: None,
                    editable_ceiling: None,
                };
                if !absent {
                    let sel = selector as usize;
                    let at = layout.base + sel * size;
                    let kind = self.ada_equation_kind(layout.vfe, layout.base, sel, refs.as_ref(), &role_vals);
                    item.equation_offset = Some(at);
                    item.maximum_offset = Some(at + 7);
                    item.equation_type = Some(self.blob[at]);
                    item.output_unit_code = Some(self.blob[at + 23] & 15);
                    item.output_flags = Some(self.blob[at + 23]);
                    item.equation_kind = Some(kind.to_string());
                    if self.blob[at] == 1 && (self.blob[at + 23] & 15) == 2 {
                        let lo = read_f32(&self.blob, at + 3)? as f64;
                        let hi = read_f32(&self.blob, at + 7)? as f64;
                        if lo.is_finite() && hi.is_finite() && lo <= hi {
                            item.output_minimum_uv = Some(lo);
                            item.output_maximum_uv = Some(hi);
                            item.layout_recognized = true;
                        }
                    }
                    item.editable_ceiling = Some(matches!(role, "REL" | "ALT") && kind == "temperature-derated");
                }
                result.push(item);
            }
        }
        Ok(result)
    }

    fn vmin_clone(&self, row: usize, base: usize, count: usize, selector: usize) -> Option<VminClone> {
        if self.family != Family::Ada {
            return None;
        }
        let b = &self.blob;
        let size = 25usize;
        let none = 0xFFFFusize;
        let who = vfe_referrers(b, base, size, 2, count).ok()?;
        let named = self.clock_programming_vfe().ok()?;
        let memory = self.dram_points().ok()?.points;

        let equation = |i: usize| -> [u8; 25] { b[base + size * i..base + size * i + size].try_into().unwrap() };

        let is_constant = |i: usize| -> bool {
            let e = equation(i);
            let lo = f32::from_le_bytes(e[3..7].try_into().unwrap()) as f64;
            let hi = f32::from_le_bytes(e[7..11].try_into().unwrap()) as f64;
            let c0 = f32::from_le_bytes(e[11..15].try_into().unwrap()) as f64;
            let c1 = f32::from_le_bytes(e[15..19].try_into().unwrap()) as f64;
            let c2 = f32::from_le_bytes(e[19..23].try_into().unwrap()) as f64;
            e[0] == 1
                && (e[23] & 15) == 2
                && c0.is_finite()
                && lo == hi
                && hi == c0
                && c1 == 0.0
                && c2 == 0.0
                && who.get(&i).is_none_or(|v| v.is_empty())
        };

        let vmin = equation(selector);
        let users = who.get(&selector).map(|v| v.as_slice()).unwrap_or(&[]);
        let (state, referrer, slot, clone, stock) = if users.len() == 1 && users[0].1 == VfeLinkKind::Next {
            let referrer = users[0].0;
            let ref_eq = equation(referrer);
            if referrer == selector
                || !is_constant(referrer)
                || ((ref_eq[2] as usize) | ((ref_eq[24] as usize) << 8)) != selector
            {
                return None;
            }
            let slot = (0..count).find(|&i| b[base + size * i] == 0)?;
            if slot >= none || equation(slot).as_slice() != vfe_free_slot(size).as_slice() {
                return None;
            }
            let stock = f32::from_le_bytes(vmin[3..7].try_into().unwrap()) as f64;
            ("coupled", referrer, slot, vmin, stock)
        } else if users.is_empty() {
            let mut found = Vec::new();
            for i in 0..count {
                if b[base + size * i] != 1 || !is_constant(i) {
                    continue;
                }
                let e = equation(i);
                let slot = (e[2] as usize) | ((e[24] as usize) << 8);
                if slot == none
                    || slot == selector
                    || slot == i
                    || slot >= count
                    || who.get(&slot).map(|v| v.as_slice()) != Some(&[(i, VfeLinkKind::Next)])
                {
                    continue;
                }
                let copy_eq = equation(slot);
                let lo = f32::from_le_bytes(copy_eq[3..7].try_into().unwrap()) as f64;
                let hi = f32::from_le_bytes(copy_eq[7..11].try_into().unwrap()) as f64;
                if copy_eq[..3] == vmin[..3]
                    && copy_eq[11..] == vmin[11..]
                    && lo.is_finite()
                    && lo == hi
                    && lo.trunc() == lo
                {
                    found.push((i, slot, copy_eq, lo));
                }
            }
            if found.len() != 1 {
                return None;
            }
            let (referrer, slot, clone, stock) = found[0];
            ("decoupled", referrer, slot, clone, stock)
        } else {
            return None;
        };

        let rows: BTreeSet<usize> = ADA_ROW_SELECTOR_BYTES
            .filter(|&k| k != ADA_VMIN_OFFSET)
            .map(|k| b[row + k] as usize)
            .collect();
        let slot_users = who.get(&slot).map(|v| v.as_slice()).unwrap_or(&[]);
        if (!slot_users.is_empty() && slot_users != [(referrer, VfeLinkKind::Next)])
            || rows.contains(&selector)
            || rows.contains(&referrer)
            || rows.contains(&slot)
            || named.values().any(|&v| v == selector || v == slot)
        {
            return None;
        }

        let kept: Vec<u16> = memory
            .iter()
            .filter(|p| named.get(&p.index) == Some(&referrer))
            .map(|p| p.mhz)
            .collect();
        let other: Vec<u16> = memory
            .iter()
            .filter(|p| named.get(&p.index) != Some(&referrer))
            .map(|p| p.mhz)
            .collect();
        if kept.is_empty() || other.len() != 1 || other[0] >= *kept.iter().min().unwrap() {
            return None;
        }

        let constant_uv = f32::from_le_bytes(
            b[base + size * referrer + 11..base + size * referrer + 15]
                .try_into()
                .unwrap(),
        ) as f64;
        Some(VminClone {
            state: state.to_string(),
            referrer,
            referrer_offset: base + size * referrer,
            slot,
            slot_offset: base + size * slot,
            stock_uv: stock,
            clone,
            constant_uv,
            memory_mhz: kept,
            idle_memory_mhz: other[0],
        })
    }

    /// Maps VFE equation index -> list of external table names (`clock programming`, `FLL`, `voltage policy`) that name it.
    pub fn equation_index_names(&self) -> FormatResult<BTreeMap<usize, Vec<String>>> {
        if !matches!(self.family, Family::Ada | Family::Ampere | Family::Turing) {
            return Err(FormatError::new(
                "tables naming VFE equations are reviewed on Ada, Ampere and Turing only",
            ));
        }
        let b = &self.blob;
        let ada = self.family == Family::Ada;
        let mut names: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        let mut record = |index: usize, table: &str| {
            names.entry(index).or_default().push(table.to_string());
        };

        for &(table, (token, ptr_off)) in &EQUATION_INDEX_POINTERS {
            let Some(entry) = self.data.tokens.get(&token) else {
                continue;
            };
            if ptr_off + 4 > entry.size || read_u32(b, entry.data + ptr_off)? == 0 {
                continue;
            }
            let at = self.pointer(token, ptr_off)?;
            let layout = equation_index_layout(self.family, table).unwrap();
            let header = b[at + 1] as usize;
            if b[at] != layout.version || (b[at + 2] as usize) != layout.entry_size || !layout.headers.contains(&header)
            {
                return Err(FormatError::new(format!(
                    "the {table} table ({token}+{ptr_off:#x}) has an unreviewed layout"
                )));
            }
            let count = b[at + 3] as usize;
            let mut stride = layout.entry_size;
            let mut vf = 0usize;
            if table == "clock programming" {
                let c1 = b[at + 4] as usize;
                let s1 = b[at + 5] as usize;
                let c2 = b[at + 6] as usize;
                let s2 = b[at + 7] as usize;
                vf = c2 * s2
                    + if layout.version == 0x35 {
                        (b[at + 8] as usize) * (b[at + 9] as usize)
                    } else {
                        0
                    };
                stride = layout.entry_size + c1 * s1 + vf;
            }
            self.owner(at, header + stride * count)?;
            if table == "FLL" && header > 6 {
                let idx = (b[at + 6] as usize) | if ada { (b[at + 7] as usize) << 8 } else { 0 };
                record(idx, table);
            }
            for i in 0..count {
                let e = at + header + stride * i;
                if table == "clock programming" {
                    if layout.version == 0x40 {
                        for k in [3usize, 4usize] {
                            let idx = (b[e + k] as usize) | if ada { (b[e + k + 10] as usize) << 8 } else { 0 };
                            record(idx, table);
                        }
                    }
                    let sub = &b[e + stride - vf..e + stride];
                    for k in 0..vf {
                        record(sub[k] as usize, table);
                        if k + 1 < vf {
                            record((sub[k] as usize) | ((sub[k + 1] as usize) << 8), table);
                        }
                    }
                } else if table == "FLL" {
                    record(b[e + 9] as usize, table);
                    if ada {
                        record((b[e + 9] as usize) | ((b[e + 10] as usize) << 8), table);
                        record((b[e + 9] as usize) | ((b[e + 15] as usize) << 8), table);
                    }
                } else if b[e] != 1 {
                    for k in 1usize..5 {
                        record(b[e + k] as usize, table);
                        if k < 4 {
                            record((b[e + k] as usize) | ((b[e + k + 1] as usize) << 8), table);
                        }
                    }
                }
            }
        }
        Ok(names)
    }

    fn vmin_tree(
        &self,
        rails: &[RailEntryInfo],
        row: usize,
        base: usize,
        count: usize,
        selector: usize,
        refs: Option<&BTreeSet<usize>>,
    ) -> VminTreeCheck {
        let b = &self.blob;
        let (size, width) = self.equation_layout();
        let none = (1usize << (8 * width)) - 1;
        let at = base + size * selector;
        let kind = match b[at] {
            2 => "min-max",
            3 => "compare",
            1 => "per-chip",
            _ => return VminTreeCheck::NotApplicable,
        };
        let link = (b[at + 2] as usize) | if width == 2 { (b[at + 24] as usize) << 8 } else { 0 };
        let mut stock: Option<[u8; 8]> = None;
        if kind == "min-max" || kind == "compare" {
            let out_ok = if kind == "min-max" {
                b[at + 23] == 2
            } else {
                b[at + 23] == 2 || b[at + 23] == (2 | VFE_CRITERION_EQUATION)
            };
            if !out_ok {
                return VminTreeCheck::NotApplicable;
            }
            if link != none {
                return VminTreeCheck::Diagnostic("is an equation tree with a next equation".to_string());
            }
        } else {
            let Ok(vfe) = self.pointer('P', 0x20) else {
                return VminTreeCheck::NotApplicable;
            };
            let variables = vfe + b[vfe + 1] as usize;
            let variable_size = b[vfe + 2] as usize;
            if b[at + 23] != 2
                || b[at + 1] >= b[vfe + 3]
                || b[variables + variable_size * (b[at + 1] as usize)] != VFE_FUSE_VARIABLE
            {
                return VminTreeCheck::NotApplicable;
            }
            let Some(span) = quadratic_span(b, at, variables, variable_size) else {
                return VminTreeCheck::NotApplicable;
            };
            if span.0 >= span.1 {
                return VminTreeCheck::NotApplicable;
            }
            let mut packed = [0u8; 8];
            packed[0..4].copy_from_slice(&(span.0 as f32).to_le_bytes());
            packed[4..8].copy_from_slice(&(span.1 as f32).to_le_bytes());
            stock = Some(packed);
        }

        let (mut state, value) = match vfe_clamp_state(b, at) {
            VfeClampState::Unclamped => (Some("unclamped"), None),
            VfeClampState::Pinned(v) => (Some("pinned"), Some(v)),
            VfeClampState::Other => (None, None),
        };
        let what = if kind != "per-chip" {
            "equation tree"
        } else {
            "per-chip equation (a quadratic on a fused input)"
        };
        if kind == "per-chip" {
            let stock_bytes = stock.unwrap();
            if b[at + 3..at + 11] == stock_bytes {
                state = Some("unclamped");
            } else if state != Some("pinned") {
                let lo = f32::from_le_bytes(b[at + 3..at + 7].try_into().unwrap()) as f64;
                let hi = f32::from_le_bytes(b[at + 7..at + 11].try_into().unwrap()) as f64;
                let span0 = f32::from_le_bytes(stock_bytes[0..4].try_into().unwrap()) as f64;
                let span1 = f32::from_le_bytes(stock_bytes[4..8].try_into().unwrap()) as f64;
                return VminTreeCheck::Diagnostic(format!(
                    "is a {what} whose clamp ({} to {} mV) is not its own range over that input ({} to {} mV), so a fixed value could not be set back to the stock bytes",
                    format_py_g(lo / 1000.0),
                    format_py_g(hi / 1000.0),
                    format_py_g(span0 / 1000.0),
                    format_py_g(span1 / 1000.0),
                ));
            }
        }
        let Some(state_str) = state else {
            return VminTreeCheck::Diagnostic(format!("is an {what} whose root has an unreviewed output clamp"));
        };
        let width_row = if self.family == Family::Ada { 0x1F } else { 0x11 };
        let others: Vec<usize> = rails
            .iter()
            .flat_map(|r| (4..width_row).map(move |k| (r.row, k)))
            .filter(|&(r, k)| (r, k) != (row, ADA_VMIN_OFFSET) && (b[r + k] as usize) == selector)
            .map(|(_, k)| k)
            .collect();
        let article = if kind != "per-chip" { "an" } else { "a" };
        if refs.is_none_or(|r| r.contains(&selector)) {
            return VminTreeCheck::Diagnostic(format!("is {article} {what} that another equation uses"));
        }
        if let Some(&other_byte) = others.first() {
            return VminTreeCheck::Diagnostic(format!(
                "is {article} {what}, and rail row byte {other_byte} also holds its index ({selector}), so it may select it too"
            ));
        }
        let (names, nodes) = match (
            self.equation_index_names(),
            vfe_tree(b, base, size, width, count, selector),
        ) {
            (Ok(names), Ok(nodes)) => (names, nodes),
            (Err(exc), _) | (_, Err(exc)) => {
                return VminTreeCheck::Diagnostic(format!(
                    "is {article} {what}, but {}, so another user of it cannot be ruled out",
                    exc.message
                ));
            }
        };
        if let Some(tables) = names.get(&selector) {
            return VminTreeCheck::Diagnostic(format!("is {article} {what} that the {} table also names", tables[0]));
        }
        VminTreeCheck::Tree(VminTree {
            state: if state_str == "unclamped" {
                "stock".to_string()
            } else {
                "pinned".to_string()
            },
            kind: kind.to_string(),
            pinned_uv: value,
            nodes: nodes.len(),
            stock_clamp: stock.unwrap_or(VFE_UNCLAMPED),
        })
    }

    /// Evaluates the VMIN equation per rail (`row + 7` on Ada/Ampere, `row + 9` on Turing).
    pub fn rail_vmin(&self) -> FormatResult<Vec<RailVmin>> {
        let layout = self.rails_layout()?;
        let refs = self.ada_references(layout.base, layout.count);
        let (size, width) = self.equation_layout();
        let roles = self.rail_equations()?;
        let turing = self.family == Family::Turing;
        let offset = if turing { TURING_VMIN_OFFSET } else { ADA_VMIN_OFFSET };
        let b = &self.blob;

        let mut result = Vec::with_capacity(layout.rails.len());
        for rail in &layout.rails {
            let selector = b[rail.row + offset];
            let rel_idx = rail.selector("REL").unwrap() as usize;
            let rel = vfe_range_with(b, layout.base, size, width, layout.count, rel_idx, &[], true, None);
            let mut item = RailVmin {
                logical_rail_id: rail.name.to_string(),
                rail_index: rail.index,
                rail_entry: rail.row,
                selector_offset: rail.row + offset,
                selector_raw: selector,
                equation_offset: None,
                equation_size: size,
                equation_type: None,
                value_uv: None,
                pinned: false,
                rel_lowest_uv: rel.map(|r| r.0),
                added_uv: None,
                minimum_offset: None,
                maximum_offset: None,
                highest_uv: None,
                tree: None,
                clone: None,
                diagnostic: None,
            };
            if selector == 0xFF || (selector as usize) >= layout.count {
                item.diagnostic = Some("is absent or outside the equation table".to_string());
                result.push(item);
                continue;
            }
            let sel = selector as usize;
            let at = layout.base + sel * size;
            self.owner(at, size)?;
            let lo = read_f32(b, at + 3)? as f64;
            let hi = read_f32(b, at + 7)? as f64;
            let link = (b[at + 2] as usize) | if width == 2 { (b[at + 24] as usize) << 8 } else { 0 };
            item.equation_offset = Some(at);
            item.equation_type = Some(b[at]);
            item.added_uv = vfe_range_with(b, layout.base, size, width, layout.count, link, &[sel], true, None);

            let selected = roles.iter().any(|r| r.equation_offset == Some(at))
                || layout
                    .rails
                    .iter()
                    .any(|other| other.row != rail.row && b[other.row + offset] == selector)
                || (turing && b[rail.row + TURING_BOOT_OFFSET] == selector);
            let voltage = b[at] == 1 && (b[at + 23] & 15) == 2;
            let pins = lo.is_finite() && lo == hi;
            let tree = if turing {
                VminTreeCheck::NotApplicable
            } else {
                self.vmin_tree(&layout.rails, rail.row, layout.base, layout.count, sel, refs.as_ref())
            };
            let clone = if voltage && pins && refs.is_some() && matches!(tree, VminTreeCheck::NotApplicable) {
                self.vmin_clone(rail.row, layout.base, layout.count, sel)
            } else {
                None
            };

            match tree {
                VminTreeCheck::Tree(t) => {
                    let span = vfe_range_with(b, layout.base, size, width, layout.count, sel, &[], true, None);
                    item.minimum_offset = Some(at + 3);
                    item.maximum_offset = Some(at + 7);
                    item.highest_uv = span.map(|s| s.1);
                    if t.state == "pinned" {
                        item.value_uv = t.pinned_uv;
                        item.pinned = true;
                    }
                    item.tree = Some(t);
                }
                VminTreeCheck::Diagnostic(msg) => {
                    item.diagnostic = Some(msg);
                }
                VminTreeCheck::NotApplicable => {
                    if !voltage {
                        item.diagnostic = Some("is not a float voltage output".to_string());
                    } else if !pins {
                        item.diagnostic = Some("has a clamp that does not pin its value".to_string());
                    } else if refs.is_none() || (refs.as_ref().unwrap().contains(&sel) && clone.is_none()) || selected {
                        item.diagnostic = Some("is used by another equation or role".to_string());
                    } else {
                        item.value_uv = Some(lo);
                        item.pinned = true;
                        item.minimum_offset = Some(at + 3);
                        item.maximum_offset = Some(at + 7);
                        item.clone = clone;
                    }
                }
            }
            result.push(item);
        }
        Ok(result)
    }

    /// Turing: per rail, the boot voltage equation selected by `1x` row byte 8; other families return empty.
    pub fn rail_boot_equations(&self) -> FormatResult<Vec<RailBootEquation>> {
        if self.family != Family::Turing {
            return Ok(Vec::new());
        }
        let layout = self.rails_layout()?;
        let size = self.equation_layout().0;
        Ok(layout
            .rails
            .iter()
            .map(|rail| {
                let raw = self.blob[rail.row + TURING_BOOT_OFFSET];
                RailBootEquation {
                    logical_rail_id: rail.name.to_string(),
                    rail_index: rail.index,
                    selector_offset: rail.row + TURING_BOOT_OFFSET,
                    selector_raw: raw,
                    equation_offset: layout.base + size * (raw as usize),
                    equation_size: size,
                }
            })
            .collect())
    }

    /// Returns `(offset, size)` of the voltage rail table (`P+0x68`) in the primary chain.
    pub fn rail_table(&self) -> FormatResult<(usize, usize)> {
        let rail = self.pointer('P', 0x68)?;
        let header: [u8; 5] = self.blob[rail..rail + 5].try_into().unwrap();
        let rows = match self.family {
            Family::Ada => (header == ADA_RAIL_HEADER).then_some(1),
            Family::Turing => (header == TURING_RAIL_HEADER).then_some(1),
            _ => AMPERE_RAIL_HEADERS
                .iter()
                .find_map(|&(h, count)| (h == header).then_some(count)),
        };
        let Some(rows) = rows else {
            return Err(FormatError::new("unvalidated rail layout"));
        };
        let size = 5 + (self.blob[rail + 2] as usize) * rows;
        self.owner(rail, size)?;
        Ok((rail, size))
    }

    /// Value (uV) of a constant voltage equation at `at`, or `None`.
    pub fn constant_equation(&self, at: usize) -> FormatResult<Option<f64>> {
        let (size, width) = self.equation_layout();
        let none = (1usize << (8 * width)) - 1;
        let b = &self.blob;
        if at.checked_add(size).is_none_or(|e| e > b.len()) {
            return Err(FormatError::new(format!(
                "read outside image at {at:#x} ({size} bytes)"
            )));
        }
        let lo = read_f32(b, at + 3)? as f64;
        let hi = read_f32(b, at + 7)? as f64;
        let c0 = read_f32(b, at + 11)? as f64;
        let c1 = read_f32(b, at + 15)? as f64;
        let c2 = read_f32(b, at + 19)? as f64;
        let next = (b[at + 2] as usize) | if width == 2 { (b[at + 24] as usize) << 8 } else { 0 };
        if b[at] != 1
            || (b[at + 23] & 15) != 2
            || next != none
            || !lo.is_finite()
            || !(lo == hi && hi == c0)
            || c1 != 0.0
            || c2 != 0.0
        {
            return Ok(None);
        }
        Ok(Some(lo))
    }

    /// Checks whether the NVVDD OV equation is a dedicated constant voltage equation for follow-OV.
    pub fn follow_ov_equation(&self) -> FormatResult<FollowOvResult> {
        let layout = self.rails_layout()?;
        let b = &self.blob;
        let size = self.equation_layout().0;
        let row = layout.rails[0].row;
        let index = layout.rails[0].selector("OV").unwrap() as usize;
        let Some(value) = self.constant_equation(layout.base + size * index)? else {
            return Ok(FollowOvResult::Diagnostic(
                "the OV equation is not a constant voltage equation".to_string(),
            ));
        };
        let Some(refs) = self.ada_references(layout.base, layout.count) else {
            return Ok(FollowOvResult::Diagnostic(
                "the VFE table holds an equation kind the editor does not read".to_string(),
            ));
        };
        if refs.contains(&index) {
            return Ok(FollowOvResult::Diagnostic(
                "another VFE equation uses the OV equation".to_string(),
            ));
        }
        let mut selectors: Vec<usize> = self.role_offsets().iter().map(|&(_, k)| k).collect();
        if self.family == Family::Turing {
            selectors.push(TURING_BOOT_OFFSET);
            selectors.push(TURING_VMIN_OFFSET);
        } else {
            selectors.push(ADA_VMIN_OFFSET);
        }
        let own: BTreeSet<usize> = self
            .role_offsets()
            .iter()
            .filter(|&&(role, _)| matches!(role, "REL" | "ALT" | "OV"))
            .map(|&(_, off)| row + off)
            .collect();
        for rail in &layout.rails {
            for &k in &selectors {
                if !own.contains(&(rail.row + k)) && (b[rail.row + k] as usize) == index {
                    return Ok(FollowOvResult::Diagnostic(format!(
                        "the {} rail row byte {} also selects the OV equation",
                        rail.name, k
                    )));
                }
            }
        }
        let names = match self.equation_index_names() {
            Ok(names) => names,
            Err(exc) => {
                return Ok(FollowOvResult::Diagnostic(format!(
                    "{}, so other users of the OV equation cannot be ruled out",
                    exc.message
                )));
            }
        };
        if let Some(tables) = names.get(&index) {
            return Ok(FollowOvResult::Diagnostic(format!(
                "the {} table also names the OV equation",
                tables[0]
            )));
        }
        Ok(FollowOvResult::Equation(FollowOvEquation {
            index,
            offset: layout.base + size * index,
            value_uv: value,
            dedicated: true,
        }))
    }

    /// Analyzes fixed `REL`/`ALT` constant equations and `OV`/boot voltage for rail `rail`.
    pub fn rail_fixed(&self, rail: usize) -> FormatResult<Option<RailFixed>> {
        if !matches!(self.family, Family::Ada | Family::Ampere | Family::Turing) {
            return Ok(None);
        }
        let layout = self.rails_layout()?;
        if rail >= layout.rails.len() {
            return Err(FormatError::new("rail index exceeds rail table"));
        }
        let target = &layout.rails[rail];
        let row = target.row;
        let refs = self.ada_references(layout.base, layout.count);
        let (size, width) = self.equation_layout();
        let none = (1usize << (8 * width)) - 1;
        let b = &self.blob;
        let turing = self.family == Family::Turing;

        let mut selected: Vec<(String, u8)> = Vec::new();
        for other in &layout.rails {
            let mut pairs: Vec<(&str, u8)> = other
                .selectors
                .iter()
                .map(|&(k, v)| (if k == "VMIN" { "VMIN slot" } else { k }, v))
                .collect();
            if turing {
                pairs.push(("boot voltage", b[other.row + TURING_BOOT_OFFSET]));
            }
            pairs.push((
                "evaluated VMIN",
                b[other.row + if turing { TURING_VMIN_OFFSET } else { ADA_VMIN_OFFSET }],
            ));
            for (what, v) in pairs {
                let label = if other.row == row && matches!(what, "REL" | "ALT" | "OV") {
                    what.to_string()
                } else if other.row == row {
                    format!("the {what}")
                } else {
                    format!("the {} {what}", other.name)
                };
                selected.push((label, v));
            }
        }

        let span = |index: usize| -> FormatResult<(Option<f64>, Option<f64>)> {
            let at = layout.base + size * index;
            let lo = read_f32(b, at + 3)? as f64;
            let hi = read_f32(b, at + 7)? as f64;
            let mut bounded = vfe_range(b, layout.base, size, width, layout.count, index);
            let unlinked = ((b[at + 2] as usize) | if width == 2 { (b[at + 24] as usize) << 8 } else { 0 }) == none;
            if bounded.is_none() && (b[at + 23] & 15) == 2 && unlinked && -1e30 < lo && lo <= hi && hi < 1e30 {
                bounded = Some((lo, hi));
            }
            Ok(match bounded {
                Some((l, h)) => (Some(l), Some(h)),
                None => (None, None),
            })
        };

        let role_offset_map: BTreeMap<&str, usize> = self.role_offsets().iter().copied().collect();
        let mut roles: BTreeMap<String, Option<RailFixedRole>> = BTreeMap::new();
        for role in ["REL", "ALT"] {
            let index = target.selector(role).unwrap();
            if index == 0xFF {
                roles.insert(role.to_string(), None);
                continue;
            }
            let idx = index as usize;
            let at = layout.base + size * idx;
            let lo = read_f32(b, at + 3)? as f64;
            let hi = read_f32(b, at + 7)? as f64;
            let value = read_f32(b, at + 11)? as f64;
            let kind = self.ada_equation_kind(layout.vfe, layout.base, idx, refs.as_ref(), &[]);
            let shared: Vec<&str> = selected
                .iter()
                .filter(|(what, other)| what != role && *other == index)
                .map(|(what, _)| what.as_str())
                .collect();
            let diagnostic = if kind == "shared" {
                Some("is used by another equation".to_string())
            } else if kind != "constant" {
                Some(format!("is not a constant (a {kind} equation)"))
            } else if value != hi {
                Some("does not hold its constant at its clamp maximum".to_string())
            } else if !shared.is_empty() {
                Some(format!("is also selected by {}", shared.join(" and ")))
            } else {
                None
            };
            let (lowest, highest) = span(idx)?;
            roles.insert(
                role.to_string(),
                Some(RailFixedRole {
                    role: role.to_string(),
                    selector_raw: index,
                    selector_offset: row + role_offset_map[role],
                    equation_offset: at,
                    equation_kind: kind.to_string(),
                    minimum_uv: lo,
                    maximum_uv: hi,
                    value_uv: value,
                    fixed: diagnostic.is_none(),
                    lowest_uv: lowest,
                    highest_uv: highest,
                    maximum_offset: at + 7,
                    value_offset: at + 11,
                    diagnostic,
                }),
            );
        }

        let ov_idx = target.selector("OV").unwrap() as usize;
        let ov_at = layout.base + size * ov_idx;
        let ov_lo = read_f32(b, ov_at + 3)? as f64;
        let ov_hi = read_f32(b, ov_at + 7)? as f64;
        let ov_val = read_f32(b, ov_at + 11)? as f64;
        let ov_constant = self.ada_equation_kind(layout.vfe, layout.base, ov_idx, refs.as_ref(), &[]) == "constant"
            && ov_lo == ov_hi
            && ov_hi == ov_val;

        Ok(Some(RailFixed {
            rail_entry: row,
            selectors: target.selector_map(),
            roles,
            ov_uv: ov_constant.then_some(ov_val),
            boot_uv: read_u32(b, row)?,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::format_py_g;

    #[test]
    fn format_py_g_matches_python_general_format() {
        assert_eq!(format_py_g(0.0), "0");
        assert_eq!(format_py_g(-0.0), "-0");
        assert_eq!(format_py_g(545.0), "545");
        assert_eq!(format_py_g(640.5), "640.5");
        assert_eq!(format_py_g(1234.567), "1234.57");
        assert_eq!(format_py_g(999999.9), "1e+06");
        assert_eq!(format_py_g(1_000_000.0), "1e+06");
        assert_eq!(format_py_g(0.0001), "0.0001");
        assert_eq!(format_py_g(0.00001), "1e-05");
        assert_eq!(format_py_g(-725.25), "-725.25");
        assert_eq!(format_py_g(f64::INFINITY), "inf");
        assert_eq!(format_py_g(f64::NEG_INFINITY), "-inf");
        assert_eq!(format_py_g(f64::NAN), "nan");
    }
}
