//! Override profile helpers, sense-level helpers, and unified Ada/Ampere/Turing policy field builder.

use crate::editor::registry::common::{
    ada, can_edit, experimental_flag, field, format_g, json_f64, json_i64, SENSE_TOP_LEVEL_W,
};
use crate::editor::registry::power_current::evidence::ada_profile_evidence;
use crate::editor::registry::power_current::limits::{
    ampere_policy, connector_power, input_current, power_thresholds, slot_power,
};
use crate::editor::types::{Encoding, FieldBinding};
use crate::errors::VbiosResult;
use crate::rom::blackwell::{
    PowerProfile as BwPowerProfile, PowerProfileEntry as BwProfileEntry, PowerProfileField, SelectedTopProfile,
};
use crate::rom::image::{BiosImage, RomBackend};
use crate::rom::tables::{
    AdaConnectorPolicy, AdaPolicy, AmperePolicy, PowerProfile as TablePowerProfile, ProfileBinding, SameChannelRow,
    SummedCapRow, TableRom, TOP_SENSE_CODE,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Unified view of a table-based power policy row (`AdaPolicy`, `AdaConnectorPolicy`, `AmperePolicy`).
#[derive(Debug, Clone)]
pub struct PolicyRow {
    pub policy_type: u8,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub vbios_row_index: usize,
    pub immutable_row_sha256: String,
    pub units: String,
    pub channel_index: usize,
    pub default_offset: usize,
    pub maximum_offset: usize,
    pub same_channel_rows: Vec<SameChannelRow>,
    pub summed_cap_rows: Vec<SummedCapRow>,
}

impl From<AdaPolicy> for PolicyRow {
    fn from(p: AdaPolicy) -> Self {
        Self {
            policy_type: p.policy_type,
            minimum_raw: p.minimum_raw,
            default_raw: p.default_raw,
            maximum_raw: p.maximum_raw,
            vbios_row_index: p.vbios_row_index,
            immutable_row_sha256: p.immutable_row_sha256,
            units: p.units,
            channel_index: p.channel_index,
            default_offset: p.default_offset,
            maximum_offset: p.maximum_offset,
            same_channel_rows: p.same_channel_rows,
            summed_cap_rows: Vec::new(),
        }
    }
}

impl From<AdaConnectorPolicy> for PolicyRow {
    fn from(p: AdaConnectorPolicy) -> Self {
        Self {
            policy_type: p.policy_type,
            minimum_raw: p.minimum_raw,
            default_raw: p.default_raw,
            maximum_raw: p.maximum_raw,
            vbios_row_index: p.vbios_row_index,
            immutable_row_sha256: p.immutable_row_sha256,
            units: p.units,
            channel_index: p.channel_index,
            default_offset: p.default_offset,
            maximum_offset: p.maximum_offset,
            same_channel_rows: p.same_channel_rows,
            summed_cap_rows: Vec::new(),
        }
    }
}

impl From<AmperePolicy> for PolicyRow {
    fn from(p: AmperePolicy) -> Self {
        Self {
            policy_type: p.policy_type,
            minimum_raw: p.minimum_raw,
            default_raw: p.default_raw,
            maximum_raw: p.maximum_raw,
            vbios_row_index: p.vbios_row_index,
            immutable_row_sha256: p.immutable_row_sha256,
            units: p.units,
            channel_index: p.channel_index,
            default_offset: p.default_offset,
            maximum_offset: p.maximum_offset,
            same_channel_rows: p.same_channel_rows,
            summed_cap_rows: p.summed_cap_rows,
        }
    }
}

/// Optional extra options passed to [`ada_policy_fields`].
pub struct AdaPolicyOptions<'a> {
    pub group: &'a str,
    pub evidence: Vec<Value>,
    pub reasons: (String, String),
    pub upper_raw: u32,
    pub blocked: Option<String>,
    pub raised_risk: Option<&'a str>,
    pub extras: Vec<(String, Value)>,
}

/// Returns `true` when every override profile decodes.
pub fn profiles_decoded(parser: &RomBackend) -> bool {
    match parser {
        RomBackend::Blackwell(bw) => bw.power_profiles().is_ok(),
        RomBackend::Table(table) => table.power_profiles().is_ok(),
    }
}

/// Reason prefix of a field bound to the GB20x top-level override profile instead of the base table.
pub fn top_profile_note(top: &SelectedTopProfile, base: &str) -> String {
    format!(
        "value of override profile {}, reached at the top level of the ROM selection table (code {} -> {} W; probably the highest 12V-2x6 sense level, inferred); the base table holds {} and is preserved; which copy the firmware enforces is not hardware-tested; ",
        top.index,
        top.selection_code,
        format_g(f64::from(top.selection_power_raw) / 1000.0),
        base
    )
}

/// Values of the same `(policy, field)` entry in every other profile.
pub fn top_profile_bounds(
    profiles: &[BwPowerProfile],
    top: &SelectedTopProfile,
    policies: &[usize],
    field_kind: PowerProfileField,
) -> Vec<u32> {
    profiles
        .iter()
        .filter(|p| p.index != top.index)
        .flat_map(|p| p.entries.iter())
        .filter(|e| policies.contains(&e.policy) && e.field == field_kind)
        .map(|e| e.value_raw)
        .collect()
}

/// Value offsets in `top` for `(policy, field)`.
pub fn top_profile_offsets(top: &SelectedTopProfile, policies: &[usize], field_kind: PowerProfileField) -> Vec<usize> {
    top.entries
        .iter()
        .filter(|e| policies.contains(&e.policy) && e.field == field_kind)
        .map(|e| e.value_offset)
        .collect()
}

/// Override profiles of the lower cable sense levels on non-notebook GB20x images.
pub fn sense_level_profiles(parser: &RomBackend) -> Vec<BwPowerProfile> {
    let RomBackend::Blackwell(bw) = parser else {
        return Vec::new();
    };
    if bw.notebook_power_layout().unwrap_or(false) {
        return Vec::new();
    }
    bw.sense_level_profiles()
        .into_iter()
        .map(|(_, _, profile)| profile)
        .collect()
}

/// Reason clause naming the lower cable sense levels a GB20x field also writes, or `""`.
pub fn sense_level_note(parser: &RomBackend, what: &str, policy: usize) -> String {
    let RomBackend::Blackwell(bw) = parser else {
        return String::new();
    };
    if sense_level_profiles(parser).is_empty() {
        return String::new();
    }
    let levels = bw.sense_level_profiles();
    if levels.is_empty() {
        return String::new();
    }
    let named: Vec<String> = levels
        .iter()
        .map(|(code, power, profile)| {
            let target = if policy == 8 {
                (8, PowerProfileField::Maximum)
            } else {
                (9, PowerProfileField::Default)
            };
            let now = profile
                .entries
                .iter()
                .rev()
                .find(|e| (e.policy, e.field) == target)
                .map(|e| {
                    let unit = if policy == 8 { "W" } else { "A" };
                    format!(", now {} {}", format_g(f64::from(e.value_raw) / 1000.0), unit)
                })
                .unwrap_or_default();
            format!(
                "{} (sense code {}, {} W in the selection table{})",
                profile.index,
                code,
                format_g(f64::from(*power) / 1000.0),
                now
            )
        })
        .collect();
    let plural = if levels.len() > 1 { "s" } else { "" };
    format!(
        "also writes {} of override profile{} {}, a lower cable sense level, when the value rises above the stored one (also back to a stock value), and caps them at a lower one; a cable or adapter is rated for the level its sense pins report; the level write is not hardware-tested; ",
        what,
        plural,
        named.join(" and ")
    )
}

/// Entries of the lower sense level profiles on `policies` and `field_kind`.
pub fn level_entries<'a>(
    levels: &'a [BwPowerProfile],
    policies: &[usize],
    field_kind: PowerProfileField,
) -> Vec<&'a BwProfileEntry> {
    levels
        .iter()
        .flat_map(|p| p.entries.iter())
        .filter(|e| policies.contains(&e.policy) && e.field == field_kind)
        .collect()
}

/// Rated value of the Ada 12 V input-current thresholds 0 and 1 when both hold it, else `None`.
pub fn ada_input_rated_ma(table: &TableRom) -> Option<u32> {
    let i0 = table.ada_policy("input_current_0").ok().flatten()?;
    let i1 = table.ada_policy("input_current_1").ok().flatten()?;
    (i0.default_raw == i1.default_raw).then_some(i0.default_raw)
}

/// `(profile_index, value)` of the lowest maximum an override profile sets on Ada 12 V input-current
/// thresholds at a sense level leaving their rated value to the base, or `None`.
pub fn ada_input_rated_cap(table: &TableRom) -> Option<(usize, u32)> {
    let mut rows = Vec::new();
    if let Ok(Some(i0)) = table.ada_policy("input_current_0") {
        rows.push(i0.vbios_row_index);
    }
    if let Ok(Some(i1)) = table.ada_policy("input_current_1") {
        rows.push(i1.vbios_row_index);
    }
    if rows.is_empty() {
        return None;
    }
    let binding = table.profile_binding(&rows).ok()??;
    binding.rated_ceilings.iter().copied().min_by_key(|c| c.1)
}

fn format_row_list(rows: &[usize]) -> String {
    if rows.len() == 1 {
        format!("row {}", rows[0])
    } else {
        let init: Vec<String> = rows[..rows.len() - 1].iter().map(ToString::to_string).collect();
        format!("rows {} and {}", init.join(", "), rows[rows.len() - 1])
    }
}

/// `'row 6'` or `'rows 6, 9 and 10'`: sorted unique power rows an override profile sets.
pub fn profile_rows(profile: &TablePowerProfile) -> String {
    let rows: Vec<usize> = profile
        .entries
        .iter()
        .map(|e| e.policy)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    format_row_list(&rows)
}

/// Reason clause of the TGP fields on the direct profile the top sense level applies first.
pub fn direct_profile_note(
    image: &BiosImage,
    parser: &RomBackend,
    table: &TableRom,
    index: usize,
) -> VbiosResult<String> {
    let profiles = table.power_profiles()?;
    let profile = profiles
        .iter()
        .find(|p| p.index == index)
        .expect("direct profile index must exist in decoded profiles");
    let mut rows: BTreeMap<usize, usize> = BTreeMap::new();
    for e in &profile.entries {
        for at in table.copy_offsets(e.value_offset, 4)? {
            rows.insert(at, e.policy);
        }
    }
    let mut keys: Vec<String> = Vec::new();
    let mut written: BTreeSet<usize> = BTreeSet::new();
    for resolver in [slot_power, connector_power, input_current, power_thresholds] {
        let Ok(found) = resolver(image, parser) else {
            continue;
        };
        for b in found {
            if b.descriptor.editable {
                let overlap: Vec<usize> = b.offsets.iter().copied().filter(|at| rows.contains_key(at)).collect();
                if !overlap.is_empty() {
                    keys.push(b.descriptor.key);
                    written.extend(overlap);
                }
            }
        }
    }
    let kept: Vec<usize> = rows
        .iter()
        .filter(|(at, _)| !written.contains(at))
        .map(|(_, &pol)| pol)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut note = format!(
        "; at that level the firmware first applies direct profile {} (sense entry byte 1), which sets other limits ({})",
        index,
        profile_rows(profile)
    );
    if !keys.is_empty() {
        let joined = if keys.len() > 1 {
            format!("{} and {}", keys[..keys.len() - 1].join(", "), keys[keys.len() - 1])
        } else {
            keys[0].clone()
        };
        let suffix = if keys.len() > 1 { "" } else { "s" };
        note.push_str(&format!(" that {joined} write{suffix} with their base rows"));
    }
    if !kept.is_empty() && !keys.is_empty() {
        note.push_str(&format!(
            "; its entries on {} are kept as stored",
            format_row_list(&kept)
        ));
    } else if !kept.is_empty() {
        note.push_str(" and is kept as stored");
    }
    Ok(note)
}

/// Reason clause of a TGP field on an Ada image whose override profiles follow the cable sense inputs.
pub fn ada_profile_note(table: &TableRom, binding: &ProfileBinding, first: &str, ceiling: bool) -> VbiosResult<String> {
    let bounding: BTreeSet<usize> = binding
        .entries
        .values()
        .flat_map(|found| found.iter().map(|&(idx, _)| idx))
        .collect();
    let others: Vec<usize> = bounding.iter().copied().collect();
    let mut codes: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    let mut direct: BTreeSet<usize> = BTreeSet::new();
    for (code, applied) in table.profile_levels()? {
        for &index in &applied {
            if bounding.contains(&index) {
                codes.entry(index).or_default().push(code);
                if applied.len() == 2 && index == applied[0] {
                    direct.insert(index);
                }
            }
        }
    }
    let named = |found: &[u8]| -> String {
        if found.len() == 1 {
            format!("code {}", found[0])
        } else {
            let parts: Vec<String> = found.iter().map(ToString::to_string).collect();
            format!("codes {}", parts.join(", "))
        }
    };
    let label = |index: usize| -> String {
        if direct.contains(&index) {
            format!("{index} (direct)")
        } else {
            format!("{index}")
        }
    };
    let only = if codes.len() < others.len() { "only " } else { "" };
    let reached = if codes.is_empty() {
        "; no sense code selects them".to_string()
    } else if codes.len() == 1 {
        let (&index, found) = codes.iter().next().unwrap();
        format!("; {only}{} is selected, at {}", label(index), named(found))
    } else {
        let parts: Vec<String> = codes
            .iter()
            .map(|(&index, found)| format!("{} at {}", label(index), named(found)))
            .collect();
        format!("; {only}{} are selected", parts.join(" and "))
    };
    let tied_key = if ceiling { "maximum" } else { "default" };
    let held = if !binding.tied[tied_key].is_empty() {
        "holds the same value and is written with it (a selected profile replaces the base value, so raising the base alone would likely be undone; static analysis)".to_string()
    } else {
        format!(
            "holds no TGP {} entry, so the base value applies there",
            if ceiling { "maximum" } else { "rated" }
        )
    };
    let others_str = others.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    let bound_suffix = if ceiling {
        " from below only: it has no upper bound but the encoding"
    } else {
        ""
    };
    let mut note = format!(
        "this ROM sets its power limits from the 16-pin cable sense inputs; override profile {}, used at the top level (code {}, most likely a {} W cable; inferred, not tested), {}{}; the other profiles ({}{}) keep their own limits and bound this value{}; ",
        binding.top, TOP_SENSE_CODE, SENSE_TOP_LEVEL_W, held, first, others_str, reached, bound_suffix
    );
    if ceiling {
        note.push_str(&format!(
            "going past {SENSE_TOP_LEVEL_W} W exceeds that cable rating and is your call; "
        ));
        let rated = ada_input_rated_ma(table);
        let cap = ada_input_rated_cap(table);
        if let Some(rated_ma) = rated {
            let watts_approx = (f64::from(rated_ma) * 12.0 / 1000.0).round_ties_even() as i64;
            note.push_str(&format!(
                "the 12 V input current thresholds (rated {} A, about {} W at 12 V) may also limit, though whether they bind is not known (one RTX 4090, 95.02.18.C0.75, reached about 670 W with them rated 45 A; one report): raise input_current_rated_ma (opt-in) with it if the power stops short; ",
                format_g(f64::from(rated_ma) / 1000.0),
                watts_approx
            ));
        }
        if let (Some(_), Some((cap_idx, cap_ma))) = (rated, cap) {
            note.push_str(&format!(
                "override profile {} sets their maximum to {} A at its lower sense level and leaves the rated value to the base, so a rated value above that runs under that maximum there; how the firmware treats that is not known (not analysed) and the editor leaves it to you; ",
                cap_idx,
                format_g(f64::from(cap_ma) / 1000.0)
            ));
        }
    }
    Ok(note)
}

/// Builds the paired `(maximum, rated)` fields for Ada/Ampere/Turing power policy rows written in every chain.
pub fn ada_policy_fields(
    image: &BiosImage,
    parser: &RomBackend,
    table: &TableRom,
    items: &[PolicyRow],
    keys: (&str, &str),
    labels: (&str, &str),
    opts: AdaPolicyOptions<'_>,
) -> VbiosResult<Vec<FieldBinding>> {
    let watts = items[0].units == "mW";
    let (scale, units): (i64, &str) = if watts { (1000, "W") } else { (1, "mA") };
    let scale_f = scale as f64;
    let editable = can_edit(image, parser);

    let maxima: BTreeSet<u32> = items.iter().map(|i| i.maximum_raw).collect();
    let rated: BTreeSet<u32> = items.iter().map(|i| i.default_raw).collect();
    let raw: Vec<Value> = items
        .iter()
        .map(|i| {
            json!({
                "minimum": i.minimum_raw,
                "rated": i.default_raw,
                "maximum": i.maximum_raw,
                "units": i.units,
            })
        })
        .collect();
    let own: BTreeSet<usize> = items.iter().map(|i| i.vbios_row_index).collect();

    let mut others_map: BTreeMap<usize, &SameChannelRow> = BTreeMap::new();
    for item in items {
        for o in &item.same_channel_rows {
            if !own.contains(&o.row) {
                others_map.insert(o.row, o);
            }
        }
    }
    let others: Vec<&SameChannelRow> = others_map.into_values().collect();

    let threshold = items[0].policy_type == 5;
    let mut extras = opts.extras;
    if threshold {
        extras.push(("policy_class".to_string(), json!("hardware-threshold")));
    }
    if !others.is_empty() {
        let rows_json: Vec<Value> = others
            .iter()
            .map(|o| {
                json!({
                    "row": o.row,
                    "parameter_byte_0": o.parameter_byte_0,
                    "minimum": o.minimum_raw,
                    "rated": o.default_raw,
                    "maximum": o.maximum_raw,
                    "units": o.units,
                })
            })
            .collect();
        extras.push(("same_channel_rows".to_string(), Value::Array(rows_json)));
    }

    let mut summed_map: BTreeMap<usize, &SummedCapRow> = BTreeMap::new();
    for item in items {
        for o in &item.summed_cap_rows {
            summed_map.insert(o.row, o);
        }
    }
    let summed: Vec<&SummedCapRow> = summed_map.into_values().collect();
    if !summed.is_empty() {
        let rows_json: Vec<Value> = summed
            .iter()
            .map(|o| {
                json!({
                    "row": o.row,
                    "power_channel": o.channel_index,
                    "summed_channels": o.summed_channels,
                    "minimum": o.minimum_raw,
                    "rated": o.default_raw,
                    "maximum": o.maximum_raw,
                    "units": o.units,
                })
            })
            .collect();
        extras.push(("summed_cap_rows".to_string(), Value::Array(rows_json)));
    }

    let amount = |value: u32| -> String { format!("{} {}", format_g(f64::from(value) / scale_f), units) };

    let (mut max_reason_ok, mut rated_reason_ok) = opts.reasons;
    if !summed.is_empty() {
        let own_field = ampere_policy(table, "connector_sum")?;
        let mut suffix = String::new();
        for o in &summed {
            let channels_str = o
                .summed_channels
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let raise_note = if own_field.as_ref().is_some_and(|f| f.row == o.row) {
                " (raise connector_sum_power_rated_w and connector_sum_power_max_w too)"
            } else {
                ""
            };
            suffix.push_str(&format!(
                "; row {} caps the sum of power channels {} at {} rated, {} maximum, and may bind first: raising this limit alone may have no effect{}",
                o.row,
                channels_str,
                amount(o.default_raw),
                amount(o.maximum_raw),
                raise_note
            ));
        }
        max_reason_ok.push_str(&suffix);
        rated_reason_ok.push_str(&suffix);
    }

    let mut differ = if !others.is_empty() {
        let kind = if threshold { "hardware threshold" } else { "policy row" };
        let parts: Vec<String> = others
            .iter()
            .map(|o| {
                format!(
                    "row {} (parameter byte 0 = {}, rated {}, maximum {})",
                    o.row,
                    o.parameter_byte_0,
                    amount(o.default_raw),
                    amount(o.maximum_raw)
                )
            })
            .collect();
        let verb = if others.len() == 1 {
            format!(" is another {kind}")
        } else {
            format!(" are other {kind}s")
        };
        format!(
            "read-only: {}{} of the same class and unit on this power channel; which row binds is unknown, so editing this row alone may have no effect",
            parts.join("; "),
            verb
        )
    } else {
        "read-only: the rows of this policy hold different values".to_string()
    };

    let mut one_max = maxima.len() == 1 && others.is_empty();
    let mut one_rated = rated.len() == 1 && others.is_empty();
    let mut max_lower: u64 = u64::from(*rated.iter().next_back().unwrap());
    let mut rated_lower: u64 = u64::from(items.iter().map(|i| i.minimum_raw).max().unwrap());
    let rated_upper: u64 = u64::from(*maxima.iter().next().unwrap());
    let mut differ_max: Option<String> = None;
    let mut differ_rated: Option<String> = None;
    let mut top_maximum: Option<u32> = None;
    let mut tied_maximum: Vec<usize> = Vec::new();
    let mut tied_default: Vec<usize> = Vec::new();
    let mut evidence = opts.evidence;

    if !profiles_decoded(parser) {
        one_max = false;
        one_rated = false;
        differ = "read-only: the power override profiles do not decode, so a profile may override this policy; editing it alone may have no effect".to_string();
    } else if ada(parser) {
        let row_indices: Vec<usize> = items.iter().map(|i| i.vbios_row_index).collect();
        let mut binding = match table.profile_binding(&row_indices) {
            Ok(b) => b,
            Err(_) => {
                one_max = false;
                one_rated = false;
                differ = "read-only: the top cable sense level selects no override profile, so which values apply there is unknown; editing this policy alone may have no effect".to_string();
                None
            }
        };
        if let Some(ref b) = binding {
            if !b.outside.is_empty() {
                let several = b.outside.len() > 1;
                let list = b.outside.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
                differ = format!(
                    "read-only: override profile{} {} of a lower cable sense level hold{} a value outside the stored range of this policy, so the stored values could not be requested again",
                    if several { "s" } else { "" },
                    list,
                    if several { "" } else { "s" }
                );
                binding = None;
                one_max = false;
                one_rated = false;
            }
        }
        if let Some(b) = binding {
            tied_maximum = b.tied["maximum"].clone();
            tied_default = b.tied["default"].clone();
            for &v in &b.values {
                max_lower = max_lower.max(v);
            }
            for &v in &b.defaults {
                rated_lower = rated_lower.max(v);
            }

            let top_differs = |found: &[(usize, u32)], what: &str| -> String {
                let indices: Vec<String> = found
                    .iter()
                    .map(|&(idx, _)| idx)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(|i| i.to_string())
                    .collect();
                let vals: Vec<String> = found
                    .iter()
                    .map(|&(_, v)| v)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(amount)
                    .collect();
                format!(
                    "read-only: at the top cable sense level (code {}) override profile {} replaces {} with {}, not the base value; editing the base alone would likely be undone there, and the editor keeps that profile as stored",
                    TOP_SENSE_CODE,
                    indices.join(", "),
                    what,
                    vals.join(", ")
                )
            };

            let raised = &b.differs_entries["maximum"];
            let above: BTreeSet<u32> = raised.iter().map(|&(_, value, _)| value).collect();
            let raised_policies: BTreeSet<usize> = raised.iter().map(|&(policy, _, _)| policy).collect();
            let max_base = *maxima.iter().next_back().unwrap();
            if let Some(risk) = opts.raised_risk.filter(|_| {
                !raised.is_empty()
                    && others.is_empty()
                    && maxima.len() == 1
                    && above.len() == 1
                    && *above.iter().next().unwrap() > max_base
                    && raised_policies == own
                    && b.base_levels["maximum"].is_empty()
            }) {
                let top_val = *above.iter().next().unwrap();
                top_maximum = Some(top_val);
                for (_, _, found_offsets) in raised {
                    tied_maximum.extend_from_slice(found_offsets);
                }
                let _ = risk;
            } else if !b.differs["maximum"].is_empty() {
                differ_max = Some(top_differs(&b.differs["maximum"], "this ceiling"));
            }
            if !b.differs["default"].is_empty() {
                differ_rated = Some(top_differs(&b.differs["default"], "this rated value"));
            }

            let cap = b.rated_ceilings.iter().copied().min_by_key(|c| c.1);
            if !b.values.is_empty() || !tied_maximum.is_empty() || !tied_default.is_empty() {
                evidence.push(ada_profile_evidence());
            }

            let replaced = |found: &[(usize, u32)], what: &str, holder: &str| -> String {
                if found.is_empty() {
                    return String::new();
                }
                let indices: Vec<String> = found
                    .iter()
                    .map(|&(idx, _)| idx)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(|i| i.to_string())
                    .collect();
                let vals: Vec<String> = found
                    .iter()
                    .map(|&(_, v)| v)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(amount)
                    .collect();
                let several = indices.len() > 1;
                format!(
                    "; at {} cable sense level{} override profile{} {} replace{} {} with {}, so {} stays at or above that",
                    if several { "lower" } else { "a lower" },
                    if several { "s" } else { "" },
                    if several { "s" } else { "" },
                    indices.join(", "),
                    if several { "" } else { "s" },
                    what,
                    vals.join(", "),
                    holder
                )
            };

            max_reason_ok.push_str(&replaced(&b.entries["maximum"], "this value", "it"));
            max_reason_ok.push_str(&replaced(&b.entries["default"], "the rated value", "this ceiling"));
            rated_reason_ok.push_str(&replaced(&b.entries["default"], "this value", "it"));
            if let Some((cap_idx, cap_val)) = cap {
                rated_reason_ok.push_str(&format!(
                    "; override profile {} sets the ceiling to {} at its cable sense level and leaves the rated value to the base, so a value above that runs under that ceiling there; how the firmware treats that is not known (not analysed) and the editor leaves it to you",
                    cap_idx,
                    amount(cap_val)
                ));
            }
            if top_maximum.is_some() {
                let diff_indices: Vec<String> = b.differs["maximum"]
                    .iter()
                    .map(|&(i, _)| i)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .map(|i| i.to_string())
                    .collect();
                max_reason_ok.push_str(&format!(
                    "; at the top cable sense level (code {}) override profile {} replaces the base ceiling ({}) with this value: the edit writes both, so they end equal; the base ceiling is in force at no other level either, since every other level that votes replaces it too and a code without a vote fails the power setup (inferred, static analysis); {}",
                    TOP_SENSE_CODE,
                    diff_indices.join(", "),
                    amount(max_base),
                    opts.raised_risk.unwrap()
                ));
                rated_reason_ok.push_str(&format!(
                    "; above the base ceiling ({}) it needs {} in the same edit",
                    amount(max_base),
                    keys.0
                ));
            }
        }
    }

    if let Some(blocked_reason) = opts.blocked {
        one_max = false;
        one_rated = false;
        differ = blocked_reason;
    }

    let max_reason = if let Some(dm) = differ_max.filter(|_| one_max) {
        one_max = false;
        dm
    } else if one_max {
        max_reason_ok
    } else {
        differ.clone()
    };

    let rated_reason = if let Some(dr) = differ_rated.filter(|_| one_rated) {
        one_rated = false;
        dr
    } else if one_rated {
        rated_reason_ok
    } else {
        differ
    };

    let shown: Option<u32> = if top_maximum.is_some() {
        top_maximum
    } else if maxima.len() == 1 {
        Some(*maxima.iter().next_back().unwrap())
    } else {
        None
    };

    let mut max_offsets = Vec::new();
    let mut default_offsets = Vec::new();
    for item in items {
        max_offsets.extend(table.copy_offsets(item.maximum_offset, 4)?);
        default_offsets.extend(table.copy_offsets(item.default_offset, 4)?);
    }
    max_offsets.extend(tied_maximum);
    default_offsets.extend(tied_default);

    let policy_indices: Vec<usize> = items.iter().map(|i| i.vbios_row_index).collect();
    let sha_list: Vec<String> = items.iter().map(|i| i.immutable_row_sha256.clone()).collect();
    let raw_bounds = if raw.len() == 1 {
        raw.into_iter().next().unwrap()
    } else {
        Value::Array(raw)
    };
    let enc_max = json_f64(f64::from(opts.upper_raw) / scale_f);

    let mut max_builder = field(keys.0, labels.0, units)
        .current_opt_f64(shown.map(|v| f64::from(v) / scale_f))
        .bounds_f64((max_lower as f64) / scale_f, f64::from(opts.upper_raw) / scale_f)
        .editable(editable && one_max)
        .evidence(evidence.clone())
        .offsets(max_offsets)
        .encoding(Encoding::U32)
        .scale_i64(scale)
        .stored_units(items[0].units.clone())
        .value_semantics("stored-policy-maximum")
        .writable_status_opt(if one_max { None } else { Some("unsupported") })
        .reason(max_reason)
        .ordering_group(opts.group, json_i64(0), enc_max.clone())
        .experimental_opt(experimental_flag(parser, keys.0));
    if top_maximum.is_some() {
        let base_max = *maxima.iter().next_back().unwrap();
        max_builder = max_builder.extra("stored_base_maximum", json_f64(f64::from(base_max) / scale_f));
    }
    max_builder = max_builder
        .extra("policy_indices", json!(policy_indices))
        .extra("power_channel", json!(items[0].channel_index))
        .extra("immutable_row_sha256", json!(sha_list))
        .extra("raw_bounds", raw_bounds.clone())
        .extras(extras.clone());

    let rated_current = (rated.len() == 1).then(|| f64::from(*rated.iter().next_back().unwrap()) / scale_f);
    let rated_builder = field(keys.1, labels.1, units)
        .current_opt_f64(rated_current)
        .bounds_f64((rated_lower as f64) / scale_f, (rated_upper as f64) / scale_f)
        .editable(editable && one_rated)
        .evidence(evidence)
        .offsets(default_offsets)
        .encoding(Encoding::U32)
        .scale_i64(scale)
        .stored_units(items[0].units.clone())
        .value_semantics("stored-policy-rated-default")
        .writable_status_opt(if one_rated { None } else { Some("unsupported") })
        .reason(rated_reason)
        .ordering_group(opts.group, json_i64(0), enc_max)
        .experimental_opt(experimental_flag(parser, keys.1))
        .extra("policy_indices", json!(policy_indices))
        .extra("power_channel", json!(items[0].channel_index))
        .extra("immutable_row_sha256", json!(sha_list))
        .extra("raw_bounds", raw_bounds)
        .extras(extras);

    Ok(vec![max_builder.build(), rated_builder.build()])
}
