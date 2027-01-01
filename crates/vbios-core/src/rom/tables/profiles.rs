//! Power override profile table (`P+0xF4`), sense selection chain, and binding bounds.

use crate::errors::{FormatError, FormatResult};
use crate::families::Family;
use crate::rom::structure::read_u32;
use crate::rom::tables::constants::{
    ada_profile_field_name, ADA_SELECTION_HEADERS, PROFILE_BYTES, PROFILE_HEADER, SELECTION_UNUSED, TOP_SENSE_CODE,
    UNREACHED_PROFILE_FACTOR,
};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One entry inside an Ada power override profile (`P+0xF4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerProfileEntry {
    pub policy: usize,
    pub field: String,
    pub value_raw: u32,
    pub value_offset: usize,
}

/// One enabled Ada power override profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerProfile {
    pub index: usize,
    pub offset: usize,
    pub entries: Vec<PowerProfileEntry>,
}

/// Enabled power override profile applied at the top sense code, annotated with selection method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopPowerProfile {
    pub index: usize,
    pub offset: usize,
    pub entries: Vec<PowerProfileEntry>,
    pub selection_code: u8,
    pub selection_power_raw: u32,
    pub selected_by: String,
}

/// Selected top-level power override profile without the `selected_by` tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedPowerProfile {
    pub index: usize,
    pub offset: usize,
    pub entries: Vec<PowerProfileEntry>,
    pub selection_code: u8,
    pub selection_power_raw: u32,
}

/// How Ada override profiles bind a set of power policy rows during base-table edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBinding {
    pub top: usize,
    pub top_direct: Option<usize>,
    pub tied: BTreeMap<String, Vec<usize>>,
    pub differs: BTreeMap<String, Vec<(usize, u32)>>,
    pub differs_entries: BTreeMap<String, Vec<(usize, u32, Vec<usize>)>>,
    pub base_levels: BTreeMap<String, Vec<u8>>,
    pub values: Vec<u64>,
    pub defaults: Vec<u64>,
    pub ceilings: Vec<u64>,
    pub rated_ceilings: Vec<(usize, u32)>,
    pub entries: BTreeMap<String, Vec<(usize, u32)>>,
    pub outside: Vec<usize>,
    pub unreached: Vec<usize>,
}

type SelectionChain = (BTreeMap<u8, Option<usize>>, BTreeMap<u8, Vec<usize>>);

impl TableRom {
    /// Offset of the power profile table (`P+0xF4`), or `None` when absent on this BIT version / Ampere null pointer.
    pub fn profile_table(&self) -> FormatResult<Option<usize>> {
        let token = &self.data.tokens[&'P'];
        if token.size < 0xF8 {
            return Ok(None);
        }
        if self.family == Family::Ampere && read_u32(&self.blob, token.data + 0xF4)? == 0 {
            return Ok(None);
        }
        Ok(Some(self.pointer('P', 0xF4)?))
    }

    /// Enabled override profiles of the power profile table (`P+0xF4`), decoded on Ada only.
    pub fn power_profiles(&self) -> FormatResult<Vec<PowerProfile>> {
        let Some(at) = self.profile_table()? else {
            return Ok(Vec::new());
        };
        if self.blob[at..at + 10] != PROFILE_HEADER {
            return Err(FormatError::new("unvalidated power profile header"));
        }
        self.owner(at, PROFILE_BYTES)?;
        if self.blob[at + 0xFE..at + PROFILE_BYTES].iter().all(|&b| b == 0) {
            return Ok(Vec::new());
        }
        if self.family != Family::Ada {
            return Err(FormatError::new("nonempty override profiles are reviewed on Ada only"));
        }
        let count = self.power_rows()?.len();
        let mut profiles = Vec::new();
        for i in 0..16 {
            let row = at + 0xFE + i * 0x49;
            if self.blob[row..row + 0x49].iter().all(|&b| b == 0) {
                continue;
            }
            if self.blob[row] != 1 {
                return Err(FormatError::new("unsupported Ada override profile flag"));
            }
            let mut entries = Vec::new();
            let mut seen: BTreeSet<(usize, u32)> = BTreeSet::new();
            let mut ended = false;
            for j in 0..8 {
                let entry = row + 1 + j * 9;
                if self.blob[entry..entry + 9].iter().all(|&b| b == 0) {
                    ended = true;
                    continue;
                }
                let selector = read_u32(&self.blob, entry + 1)?;
                let value = read_u32(&self.blob, entry + 5)?;
                let policy = (selector & 0xFF) as usize;
                let field = selector >> 8;
                let field_name = ada_profile_field_name(field);
                if ended || self.blob[entry] != 1 || field_name.is_none() || policy >= count {
                    return Err(FormatError::new("unsupported Ada override profile entry"));
                }
                if !seen.insert((policy, field)) {
                    return Err(FormatError::new("duplicate Ada override profile entry"));
                }
                entries.push(PowerProfileEntry {
                    policy,
                    field: field_name.unwrap().to_string(),
                    value_raw: value,
                    value_offset: entry + 5,
                });
            }
            if entries.is_empty() {
                return Err(FormatError::new("Ada override profile without entries"));
            }
            profiles.push(PowerProfile {
                index: i,
                offset: row,
                entries,
            });
        }
        self.profile_selection_with(&profiles)?;
        Ok(profiles)
    }

    /// Maps sense code (`0..=3`) to the profile index selected by row 1 (thresholds), or `None`.
    pub fn profile_selection(&self) -> FormatResult<BTreeMap<u8, Option<usize>>> {
        let profiles = self.power_profiles()?;
        self.profile_selection_with(&profiles)
    }

    /// Same as [`TableRom::profile_selection`], reusing already-decoded `profiles`.
    pub fn profile_selection_with(&self, profiles: &[PowerProfile]) -> FormatResult<BTreeMap<u8, Option<usize>>> {
        Ok(self.profile_chain(profiles)?.0)
    }

    /// Maps sense code (`0..=3`) to the ordered profile indices applied at that code (direct first, then threshold).
    pub fn profile_levels(&self) -> FormatResult<BTreeMap<u8, Vec<usize>>> {
        let profiles = self.power_profiles()?;
        self.profile_levels_with(&profiles)
    }

    /// Same as [`TableRom::profile_levels`], reusing already-decoded `profiles`.
    pub fn profile_levels_with(&self, profiles: &[PowerProfile]) -> FormatResult<BTreeMap<u8, Vec<usize>>> {
        Ok(self.profile_chain(profiles)?.1)
    }

    fn profile_chain(&self, profiles: &[PowerProfile]) -> FormatResult<SelectionChain> {
        let at = self
            .profile_table()?
            .ok_or_else(|| FormatError::new("requested table is absent"))?;
        self.owner(at, 0xFE)?;
        let b = &self.blob;
        let starts = [at + 0x0A, at + 0x0A + 0x3D, at + 0x0A + 0x3D * 2, at + 0x0A + 0x3D * 3];
        let mut unused_row = [0u8; 0x3D];
        for j in 0..8 {
            unused_row[5 + 7 * j..12 + 7 * j].copy_from_slice(&SELECTION_UNUSED);
        }
        if b[starts[0]..starts[0] + 5] != ADA_SELECTION_HEADERS[0]
            || b[starts[1]..starts[1] + 5] != ADA_SELECTION_HEADERS[1]
            || b[starts[2]..starts[2] + 0x3D] != unused_row
            || b[starts[3]..starts[3] + 0x3D] != unused_row
        {
            return Err(FormatError::new("unrecognized Ada override profile selection rows"));
        }

        let parse_entries = |row: usize| -> FormatResult<Vec<(u8, u32, u8)>> {
            let mut out = Vec::new();
            let mut ended = false;
            for j in 0..8 {
                let e = &b[row + 5 + 7 * j..row + 12 + 7 * j];
                if e == SELECTION_UNUSED {
                    ended = true;
                    continue;
                }
                if ended || e[0] != 1 {
                    return Err(FormatError::new("unrecognized Ada override profile selection entry"));
                }
                out.push((e[1], read_u32(e, 2)?, e[6]));
            }
            Ok(out)
        };

        let sense = parse_entries(starts[0])?;
        let thresholds = parse_entries(starts[1])?;
        let mut codes: Vec<u8> = sense.iter().map(|&(_, _, c)| c).collect();
        codes.sort_unstable();
        if codes != [0, 1, 2, 3]
            || sense.iter().any(|&(p, _, code)| p != 0xFF && p != code)
            || thresholds.iter().any(|&(_, _, param)| param != 0xFF)
        {
            return Err(FormatError::new("unrecognized Ada override profile selection entry"));
        }
        let values: Vec<u32> = thresholds.iter().map(|&(_, v, _)| v).collect();
        if values.is_empty() || !values.windows(2).all(|w| w[0] < w[1]) {
            return Err(FormatError::new("Ada override profile thresholds are not ascending"));
        }

        let mut held: BTreeMap<usize, BTreeSet<(usize, &str)>> = BTreeMap::new();
        for p in profiles {
            let set = p
                .entries
                .iter()
                .map(|e| (e.policy, e.field.as_str()))
                .collect::<BTreeSet<_>>();
            held.insert(p.index, set);
        }

        let mut levels: BTreeMap<u8, Option<usize>> = BTreeMap::new();
        let mut applied: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        for (direct, vote, code) in sense {
            let selected = if vote != 0 {
                thresholds
                    .iter()
                    .filter(|&&(_, value, _)| value <= vote)
                    .map(|&(p, _, _)| p as usize)
                    .next_back()
            } else {
                None
            };
            levels.insert(code, selected);
            let applied_vec = match selected {
                Some(sel) => vec![sel],
                None => Vec::new(),
            };
            if let Some(sel) = selected {
                if !held.contains_key(&sel) {
                    return Err(FormatError::new(format!(
                        "Ada override profile threshold selected at code {code} names disabled profile {sel}"
                    )));
                }
            }
            if direct == 0xFF || vote == 0 || Some(direct as usize) == selected {
                applied.insert(code, applied_vec);
                continue;
            }
            let direct_idx = direct as usize;
            let Some(sel) = selected else {
                return Err(FormatError::new(format!(
                    "Ada override direct profile {direct_idx} at code {code} is disabled or row 1 selects no profile there"
                )));
            };
            if !held.contains_key(&direct_idx) {
                return Err(FormatError::new(format!(
                    "Ada override direct profile {direct_idx} at code {code} is disabled or row 1 selects no profile there"
                )));
            }
            if !held[&direct_idx].is_disjoint(&held[&sel]) {
                return Err(FormatError::new(format!(
                    "Ada override profiles {direct_idx} (direct) and {sel} (threshold) both set a limit at code {code}"
                )));
            }
            applied.insert(code, vec![direct_idx, sel]);
        }

        Ok((levels, applied))
    }

    /// Enabled profiles applied at [`TOP_SENSE_CODE`] in order (direct first, then threshold).
    pub fn top_power_profiles(&self) -> FormatResult<Vec<TopPowerProfile>> {
        let profiles = self.power_profiles()?;
        if profiles.is_empty() {
            return Ok(Vec::new());
        }
        let (levels, applied) = self.profile_chain(&profiles)?;
        let at = self
            .profile_table()?
            .ok_or_else(|| FormatError::new("requested table is absent"))?
            + 0x0A
            + 5;
        let vote = (0..8)
            .find_map(|j| (self.blob[at + 7 * j + 6] == TOP_SENSE_CODE).then(|| read_u32(&self.blob, at + 7 * j + 2)))
            .transpose()?
            .ok_or_else(|| FormatError::new("unrecognized Ada override profile selection entry"))?;

        let mut out = Vec::new();
        for &index in &applied[&TOP_SENSE_CODE] {
            let p = profiles
                .iter()
                .find(|p| p.index == index)
                .ok_or_else(|| FormatError::new("referenced override profile is missing"))?;
            let selected_by = if levels[&TOP_SENSE_CODE] == Some(index) {
                "threshold"
            } else {
                "direct"
            };
            out.push(TopPowerProfile {
                index: p.index,
                offset: p.offset,
                entries: p.entries.clone(),
                selection_code: TOP_SENSE_CODE,
                selection_power_raw: vote,
                selected_by: selected_by.to_string(),
            });
        }
        Ok(out)
    }

    /// Enabled profile row 1 selects at [`TOP_SENSE_CODE`], or `None`.
    pub fn top_power_profile(&self) -> FormatResult<Option<SelectedPowerProfile>> {
        let top = self.top_power_profiles()?;
        Ok(top
            .into_iter()
            .find(|p| p.selected_by == "threshold")
            .map(|p| SelectedPowerProfile {
                index: p.index,
                offset: p.offset,
                entries: p.entries,
                selection_code: p.selection_code,
                selection_power_raw: p.selection_power_raw,
            }))
    }

    /// Top-level Ada profiles whose every entry equals the base power row value it replaces.
    pub fn matching_power_profiles(&self) -> FormatResult<Vec<SelectedPowerProfile>> {
        let rows = self.power_rows()?;
        let top = self.top_power_profiles()?;
        Ok(top
            .into_iter()
            .filter(|p| {
                p.entries.iter().all(|e| {
                    let row = &rows[e.policy];
                    let base_val = if e.field == "maximum" {
                        row.maximum_raw
                    } else {
                        row.default_raw
                    };
                    e.value_raw == base_val
                })
            })
            .map(|p| SelectedPowerProfile {
                index: p.index,
                offset: p.offset,
                entries: p.entries,
                selection_code: p.selection_code,
                selection_power_raw: p.selection_power_raw,
            })
            .collect())
    }

    /// Computes how Ada override profiles bind the given `policies` during base-table edits.
    pub fn profile_binding(&self, policies: &[usize]) -> FormatResult<Option<ProfileBinding>> {
        let profiles = self.power_profiles()?;
        if profiles.is_empty() {
            return Ok(None);
        }
        let top = self.top_power_profiles()?;
        if !top.iter().any(|p| p.selected_by == "threshold") {
            return Err(FormatError::new(
                "the top sense level of the Ada override profiles selects no profile",
            ));
        }
        let rows = self.power_rows()?;
        let levels = self.profile_levels_with(&profiles)?;
        let policy_set: BTreeSet<usize> = policies.iter().copied().collect();
        let top_indices: BTreeSet<usize> = top.iter().map(|p| p.index).collect();

        let mut tied: BTreeMap<String, Vec<usize>> =
            BTreeMap::from([("maximum".to_string(), Vec::new()), ("default".to_string(), Vec::new())]);
        let mut differs: BTreeMap<String, Vec<(usize, u32)>> =
            BTreeMap::from([("maximum".to_string(), Vec::new()), ("default".to_string(), Vec::new())]);
        let mut differs_entries: BTreeMap<String, Vec<(usize, u32, Vec<usize>)>> =
            BTreeMap::from([("maximum".to_string(), Vec::new()), ("default".to_string(), Vec::new())]);
        let mut entries: BTreeMap<String, Vec<(usize, u32)>> =
            BTreeMap::from([("maximum".to_string(), Vec::new()), ("default".to_string(), Vec::new())]);
        let mut values: Vec<u64> = Vec::new();
        let mut defaults: Vec<u64> = Vec::new();
        let mut ceilings: Vec<u64> = Vec::new();
        let mut rated_ceilings: BTreeSet<(usize, u32)> = BTreeSet::new();
        let mut outside: BTreeSet<usize> = BTreeSet::new();

        let reached: BTreeSet<usize> = levels.values().flat_map(|v| v.iter().copied()).collect();
        for p in &profiles {
            for e in &p.entries {
                if !policy_set.contains(&e.policy) {
                    continue;
                }
                let row = &rows[e.policy];
                let value = e.value_raw;
                if top_indices.contains(&p.index) {
                    let base_val = if e.field == "maximum" {
                        row.maximum_raw
                    } else {
                        row.default_raw
                    };
                    if value == base_val {
                        tied.get_mut(&e.field)
                            .unwrap()
                            .extend(self.copy_offsets(e.value_offset, 4)?);
                        continue;
                    }
                    differs.get_mut(&e.field).unwrap().push((p.index, value));
                    differs_entries.get_mut(&e.field).unwrap().push((
                        e.policy,
                        value,
                        self.copy_offsets(e.value_offset, 4)?,
                    ));
                    if e.field == "default" {
                        values.push(value as u64);
                        if row.maximum_raw < value {
                            outside.insert(p.index);
                        }
                    }
                    continue;
                }
                entries.get_mut(&e.field).unwrap().push((p.index, value));
                let factor: u64 = if reached.contains(&p.index) {
                    1
                } else {
                    UNREACHED_PROFILE_FACTOR as u64
                };
                let val64 = value as u64;
                values.push(val64 / factor);
                ceilings.push(val64 * factor);
                if e.field == "default" {
                    defaults.push(val64 / factor);
                }
                if (row.minimum_raw as u64) > val64 * factor
                    || (row.maximum_raw as u64) < val64 / factor
                    || (e.field == "default" && (row.default_raw as u64) < val64 / factor)
                {
                    outside.insert(p.index);
                }
            }
        }

        let by_index: BTreeMap<usize, &PowerProfile> = profiles.iter().map(|p| (p.index, p)).collect();
        for applied in levels.values() {
            let mut held: BTreeMap<(usize, &str), (usize, u32)> = BTreeMap::new();
            for &idx in applied {
                let p = by_index[&idx];
                for e in &p.entries {
                    if policy_set.contains(&e.policy) {
                        held.insert((e.policy, e.field.as_str()), (p.index, e.value_raw));
                    }
                }
            }
            for (&(policy, field), &(index, value)) in &held {
                if field != "maximum"
                    || held.contains_key(&(policy, "default"))
                    || (top_indices.contains(&index) && value == rows[policy].maximum_raw)
                {
                    continue;
                }
                rated_ceilings.insert((index, value));
            }
        }

        let at = self
            .profile_table()?
            .ok_or_else(|| FormatError::new("requested table is absent"))?
            + 0x0A
            + 5;
        let mut votes: BTreeMap<u8, u32> = BTreeMap::new();
        for j in 0..levels.len() {
            let code = self.blob[at + 7 * j + 6];
            let vote = read_u32(&self.blob, at + 7 * j + 2)?;
            votes.insert(code, vote);
        }

        let mut base_levels: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for name in ["maximum", "default"] {
            let mut codes = Vec::new();
            for (&code, applied) in &levels {
                if votes.get(&code).copied().unwrap_or(0) == 0 {
                    continue;
                }
                let applied_pairs: BTreeSet<(usize, &str)> = applied
                    .iter()
                    .flat_map(|&idx| by_index[&idx].entries.iter())
                    .map(|e| (e.policy, e.field.as_str()))
                    .collect();
                let all_replaced = policy_set.iter().all(|&pol| applied_pairs.contains(&(pol, name)));
                if !all_replaced {
                    codes.push(code);
                }
            }
            codes.sort_unstable();
            base_levels.insert(name.to_string(), codes);
        }

        let top_threshold = top.iter().find(|p| p.selected_by == "threshold").unwrap().index;
        let top_direct = top.iter().find(|p| p.selected_by == "direct").map(|p| p.index);
        let unreached: Vec<usize> = profiles
            .iter()
            .map(|p| p.index)
            .filter(|idx| !reached.contains(idx) && !top_indices.contains(idx))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        Ok(Some(ProfileBinding {
            top: top_threshold,
            top_direct,
            tied,
            differs,
            differs_entries,
            base_levels,
            values,
            defaults,
            ceilings,
            rated_ceilings: rated_ceilings.into_iter().collect(),
            entries,
            outside: outside.into_iter().collect(),
            unreached,
        }))
    }
}
