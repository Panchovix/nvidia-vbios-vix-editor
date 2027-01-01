//! Import the editable values of chosen sections from another ROM of the same family, through `edit()`.

use crate::editor::api::{edit_with_registries, inspect_image_with};
use crate::editor::registry::common::{value_to_decimal, VMIN_FIXED_SEMANTICS};
use crate::editor::registry::default_registry;
use crate::editor::sections::{field_section, technical_field_keys, IMPORT_SECTION_NAMES};
use crate::editor::types::{EditResult, FieldChanges, FieldRegistry};
use crate::errors::{VbiosError, VbiosResult};
use crate::rom::image::BiosImage;
use rust_decimal::Decimal;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Error code emitted by callers (such as the CLI) when non-dry-run import applies zero fields.
pub const CODE_NOTHING_TO_IMPORT: &str = "NOTHING_TO_IMPORT";

/// Sections one ROM can give another: neither `'other'` nor `'advanced'`.
pub const IMPORT_SECTIONS: &[&str] = IMPORT_SECTION_NAMES;

/// Standard hardware-safety note attached to every import report.
pub const NOTE: &str = "Values are copied as stored numbers, not adapted to this board: fan speeds, power and current limits and voltage limits from another board can exceed this board's hardware (fans rated for a lower speed, fewer power connectors, another power stage or GPU), and a clock offset from another board may not be stable on this one.";

/// Descriptor attributes that must agree for a key to mean the same quantity in both ROMs.
pub const IDENTITY: &[&str] = &["units", "memory_mhz", "notebook_tgp", "equation_type"];

/// Board-specific keys never copied between ROMs.
pub const BOARD_KEYS: &[&str] = &["fan_channels"];

/// Product-specific keys never copied and never listed as unchanged.
pub const PRODUCT_KEYS: &[&str] = &["max_operating_temp_c"];

/// Copies of one limit kept as separate fields that belong to a shared dependent set.
const LINKED: &[(&str, &str)] = &[("input_current_policy7_limit_ma", "input-current-12v")];

/// Skip reasons that leave a target value differing from the donor's, holding back the rest of its dependent set.
const HOLDING: &[&str] = &[
    "opt_in",
    "read_only",
    "read_only_in_donor",
    "read_only_in_target",
    "different_meaning",
    "out_of_bounds",
];

/// Builds the canonical `NOTHING_TO_IMPORT` error carrying the completed import report as `details`.
pub fn nothing_to_import_error(report: Value) -> VbiosError {
    VbiosError::with_details(
        CODE_NOTHING_TO_IMPORT,
        "no value of these sections can be imported from the donor",
        report,
    )
}

fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Exact equivalent of Python regex `r'fan_(\d+_(min|max)_(rpm|pct)|(\d+|extra_\d+)_curve_\d+_(temp_c|rpm|pct))'`.
pub fn is_fan_curve_key(key: &str) -> bool {
    let Some(rest) = key.strip_prefix("fan_") else {
        return false;
    };
    // Branch 1: `<digits>_(min|max)_(rpm|pct)`
    if let Some((num, tail)) = rest.split_once('_') {
        if is_ascii_digits(num) && matches!(tail, "min_rpm" | "max_rpm" | "min_pct" | "max_pct") {
            return true;
        }
    }
    // Branch 2: `(<digits>|extra_<digits>)_curve_<digits>_(temp_c|rpm|pct)`
    let Some((prefix, after_curve)) = rest.split_once("_curve_") else {
        return false;
    };
    let prefix_ok = is_ascii_digits(prefix) || prefix.strip_prefix("extra_").is_some_and(is_ascii_digits);
    if !prefix_ok {
        return false;
    }
    let Some((pt, unit)) = after_curve.split_once('_') else {
        return false;
    };
    is_ascii_digits(pt) && matches!(unit, "temp_c" | "rpm" | "pct")
}

/// Exact equivalent of Python regex `r'(fan_(\d+|extra_\d+))_zero_rpm_(low|high)_temp_c'`,
/// returning `Some("fan-zero-rpm-<group1>")`.
pub fn zero_rpm_pair_set(key: &str) -> Option<String> {
    let prefix = key
        .strip_suffix("_zero_rpm_low_temp_c")
        .or_else(|| key.strip_suffix("_zero_rpm_high_temp_c"))?;
    let rest = prefix.strip_prefix("fan_")?;
    let ok = is_ascii_digits(rest) || rest.strip_prefix("extra_").is_some_and(is_ascii_digits);
    ok.then(|| format!("fan-zero-rpm-{prefix}"))
}

fn dependent_set(field: &Value) -> Option<String> {
    let key = field.get("key").and_then(Value::as_str).unwrap_or("");
    if is_fan_curve_key(key) {
        return Some("fan-curve".to_string());
    }
    if let Some(pair) = zero_rpm_pair_set(key) {
        return Some(pair);
    }
    if let Some(&(_, linked)) = LINKED.iter().find(|&&(k, _)| k == key) {
        return Some(linked.to_string());
    }
    field
        .get("ordering_group")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn import_unit(field: &Value) -> String {
    if field.get("units").and_then(Value::as_str) == Some("mV") {
        return "voltage".to_string();
    }
    dependent_set(field).unwrap_or_else(|| field.get("key").and_then(Value::as_str).unwrap_or("").to_string())
}

fn blame_unit(exc: &VbiosError, unit_of: &BTreeMap<String, String>) -> Option<String> {
    let mut key = exc
        .details
        .get("field")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    if key.is_none()
        && exc.code == "SEPARATE_EDIT_REQUIRED"
        && exc
            .details
            .get("fields")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            == Some("runtime_voltage_offsets")
    {
        key = Some("runtime_voltage_offsets".to_string());
    }
    key.and_then(|k| unit_of.get(&k).cloned())
}

fn equation_sharing(report: &Value) -> BTreeMap<String, BTreeSet<String>> {
    let hidden = technical_field_keys(report);
    let mut shared: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    if let Some(fields) = report.get("fields").and_then(Value::as_array) {
        for f in fields {
            let Some(key) = f.get("key").and_then(Value::as_str) else {
                continue;
            };
            if hidden.contains(key) {
                continue;
            }
            if let Some(off) = f.get("equation_offset").and_then(Value::as_i64) {
                shared.entry(off).or_default().insert(key.to_string());
            }
        }
    }
    let mut out = BTreeMap::new();
    for keys in shared.values() {
        for key in keys {
            out.insert(key.clone(), keys.clone());
        }
    }
    out
}

fn is_unrecognized_family(family: Option<&str>) -> bool {
    matches!(family, None | Some("") | Some("unknown"))
}

fn identity_of(image: &BiosImage, report: &Value) -> Value {
    let family = report
        .get("architecture")
        .and_then(|a| a.get("family"))
        .cloned()
        .unwrap_or(Value::Null);
    json!({
        "file": image.name(),
        "sha256": image.sha256(),
        "pci_device": report.get("pci_device").cloned().unwrap_or(Value::Null),
        "family": family,
        "format": report.get("format").cloned().unwrap_or(Value::Null),
        "versions": report.get("versions").cloned().unwrap_or_else(|| json!([])),
    })
}

fn kind_text(identity: &Value) -> String {
    let family = identity.get("family").and_then(Value::as_str);
    if is_unrecognized_family(family) {
        return "not a recognized ROM".to_string();
    }
    let fam = family.unwrap();
    let fmt = identity
        .get("format")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("unrecognized format");
    format!("{fam} ({fmt})")
}

fn field_amount(field: Option<&Value>) -> Option<Decimal> {
    field?.get("current").and_then(value_to_decimal)
}

fn is_stock_tree(field: Option<&Value>) -> bool {
    field
        .and_then(|f| f.get("vmin_tree"))
        .and_then(|t| t.get("state"))
        .and_then(Value::as_str)
        == Some("stock")
}

fn tree_kind(field: &Value) -> Option<&str> {
    field
        .get("vmin_tree")
        .and_then(|t| t.get("kind"))
        .and_then(Value::as_str)
}

fn json_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() != Some(0) && n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Copies editable values of `sections` from `donor` onto `target` via [`crate::editor::api::edit`].
///
/// Returns `(report, Some(edit_result))` when at least one field is applied, or `(report, None)`
/// when nothing is applied.
pub fn import_fields(
    target: &BiosImage,
    donor: &BiosImage,
    sections: &[&str],
    include_opt_in: bool,
    dry_run: bool,
) -> VbiosResult<(Value, Option<EditResult>)> {
    import_fields_with_registries(target, donor, sections, include_opt_in, dry_run, None, None)
}

/// Variant of [`import_fields`] accepting explicit registries (useful for synthetic testing).
pub fn import_fields_with_registries(
    target: &BiosImage,
    donor: &BiosImage,
    sections_in: &[&str],
    include_opt_in: bool,
    dry_run: bool,
    field_registry: Option<&FieldRegistry>,
    reviewed_override: Option<&FieldRegistry>,
) -> VbiosResult<(Value, Option<EditResult>)> {
    // Deduplicate sections preserving caller order.
    let mut sections: Vec<String> = Vec::new();
    for &s in sections_in {
        if !sections.iter().any(|existing| existing == s) {
            sections.push(s.to_string());
        }
    }
    let unknown: Vec<String> = sections
        .iter()
        .filter(|s| !IMPORT_SECTIONS.contains(&s.as_str()))
        .cloned()
        .collect();
    if sections.is_empty() || !unknown.is_empty() {
        return Err(VbiosError::with_details(
            "INVALID_SECTIONS",
            format!("choose sections among {}", IMPORT_SECTIONS.join(", ")),
            json!({
                "sections": unknown,
                "allowed": IMPORT_SECTIONS,
            }),
        ));
    }

    let default_reg;
    let reg = match field_registry {
        Some(r) => r,
        None => {
            default_reg = default_registry();
            &default_reg
        }
    };
    let ours_report = inspect_image_with(target, reg);
    let theirs_report = inspect_image_with(donor, reg);
    let ours = identity_of(target, &ours_report);
    let theirs = identity_of(donor, &theirs_report);

    let ours_family = ours.get("family").and_then(Value::as_str);
    let theirs_family = theirs.get("family").and_then(Value::as_str);
    let ours_format = ours.get("format").and_then(Value::as_str);
    let theirs_format = theirs.get("format").and_then(Value::as_str);
    if is_unrecognized_family(ours_family) || (ours_family, ours_format) != (theirs_family, theirs_format) {
        return Err(VbiosError::with_details(
            "FAMILY_MISMATCH",
            format!(
                "import needs a ROM of the same family and format: this ROM is {}, the donor is {}",
                kind_text(&ours),
                kind_text(&theirs)
            ),
            json!({ "target": ours, "donor": theirs }),
        ));
    }

    let mut warnings: Vec<Value> = Vec::new();
    if ours.get("pci_device") != theirs.get("pci_device") {
        let theirs_pci = theirs.get("pci_device").and_then(Value::as_str).unwrap_or("None");
        let ours_pci = ours.get("pci_device").and_then(Value::as_str).unwrap_or("None");
        warnings.push(json!({
            "code": "DIFFERENT_DEVICE",
            "message": format!(
                "the donor is another product of this family (PCI {theirs_pci}; this ROM: PCI {ours_pci}); its values were set for that product"
            ),
        }));
    }

    let our_fields_list = ours_report
        .get("fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let their_fields_list = theirs_report
        .get("fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut our_fields: BTreeMap<String, Value> = BTreeMap::new();
    let mut their_fields: BTreeMap<String, Value> = BTreeMap::new();
    let mut ordered_keys: Vec<String> = Vec::new();
    for f in our_fields_list {
        if let Some(k) = f.get("key").and_then(Value::as_str) {
            if !our_fields.contains_key(k) {
                ordered_keys.push(k.to_string());
            }
            our_fields.insert(k.to_string(), f);
        }
    }
    for f in their_fields_list {
        if let Some(k) = f.get("key").and_then(Value::as_str) {
            if !our_fields.contains_key(k) && !their_fields.contains_key(k) {
                ordered_keys.push(k.to_string());
            }
            their_fields.insert(k.to_string(), f);
        }
    }
    let order: BTreeMap<String, usize> = ordered_keys.iter().enumerate().map(|(i, k)| (k.clone(), i)).collect();

    let mut hidden = technical_field_keys(&ours_report);
    hidden.extend(technical_field_keys(&theirs_report));
    let our_equations = equation_sharing(&ours_report);
    let their_equations = equation_sharing(&theirs_report);

    let mut proposal: Vec<(String, Value)> = Vec::new();
    let mut entries: BTreeMap<String, Value> = BTreeMap::new();
    let mut left: Vec<Value> = Vec::new();
    let mut unchanged: Vec<String> = Vec::new();

    for key in &ordered_keys {
        let mine = our_fields.get(key);
        let other = their_fields.get(key);
        let field = mine.or(other).expect("key came from our_fields or their_fields");
        let section = field_section(field);
        if hidden.contains(key) || !sections.iter().any(|s| s == section) {
            continue;
        }
        let opted_out = !include_opt_in
            && !is_fan_curve_key(key)
            && [mine, other]
                .into_iter()
                .flatten()
                .any(|f| json_truthy(f.get("opt_in")));
        let mine_editable = mine.is_some_and(|f| f.get("editable").and_then(Value::as_bool) == Some(true));
        let other_editable = other.is_some_and(|f| f.get("editable").and_then(Value::as_bool) == Some(true));
        let any_editable = mine_editable || other_editable;
        let both = mine.is_some() && other.is_some();
        let same = match (mine, other) {
            (Some(m), Some(o)) => {
                IDENTITY.iter().all(|&attr| {
                    let mv = m.get(attr).filter(|v| !v.is_null());
                    let ov = o.get(attr).filter(|v| !v.is_null());
                    match (mv.and_then(value_to_decimal), ov.and_then(value_to_decimal)) {
                        (Some(md), Some(od)) => md == od,
                        _ => mv == ov,
                    }
                }) && our_equations.get(key) == their_equations.get(key)
                    && tree_kind(m) == tree_kind(o)
            }
            _ => false,
        };
        if both && field_amount(mine) == field_amount(other) {
            if same && mine_editable && !opted_out && !PRODUCT_KEYS.contains(&key.as_str()) {
                unchanged.push(key.clone());
            }
            continue;
        }
        if (opted_out || !any_editable) && !both {
            continue;
        }
        if both
            && other.and_then(|o| o.get("value_semantics")).and_then(Value::as_str) == Some(VMIN_FIXED_SEMANTICS)
            && is_stock_tree(mine)
        {
            continue;
        }
        let entry = json!({
            "field": key,
            "section": section,
            "label": field.get("label").and_then(Value::as_str).unwrap_or(key),
            "units": field.get("units").cloned().unwrap_or(Value::Null),
            "target": mine.and_then(|m| m.get("current")).cloned().unwrap_or(Value::Null),
            "donor": other.and_then(|o| o.get("current")).cloned().unwrap_or(Value::Null),
        });
        entries.insert(key.clone(), entry.clone());

        let donor_current = other.and_then(|o| o.get("current")).filter(|v| !v.is_null());
        let reason = if opted_out {
            Some("opt_in")
        } else if !any_editable {
            Some("read_only")
        } else if other.is_none() {
            Some("absent_in_donor")
        } else if mine.is_none() {
            Some("absent_in_target")
        } else if BOARD_KEYS.contains(&key.as_str()) {
            Some("board_specific")
        } else if PRODUCT_KEYS.contains(&key.as_str()) {
            Some("product_specific")
        } else if is_stock_tree(other) && donor_current.is_none() {
            Some(if same { "per_chip_in_donor" } else { "different_meaning" })
        } else if !(other_editable || is_stock_tree(other)) || donor_current.is_none() {
            Some("read_only_in_donor")
        } else if !mine_editable {
            Some("read_only_in_target")
        } else if !same {
            Some("different_meaning")
        } else {
            None
        };

        if let Some(reason_str) = reason {
            let mut item = entry;
            item.as_object_mut()
                .unwrap()
                .insert("reason".to_string(), json!(reason_str));
            left.push(item);
        } else {
            proposal.push((
                key.clone(),
                other.and_then(|o| o.get("current")).cloned().unwrap_or(Value::Null),
            ));
        }
    }

    // Ada `stored_base_maximum` partner pull-in from unchanged.
    let proposed_groups: BTreeSet<String> = proposal
        .iter()
        .filter_map(|(k, _)| {
            our_fields
                .get(k)
                .and_then(|f| f.get("ordering_group"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .collect();
    let pull_in: Vec<String> = unchanged
        .iter()
        .filter(|k| {
            our_fields.get(*k).is_some_and(|m| {
                m.get("stored_base_maximum").is_some_and(|v| !v.is_null())
                    && m.get("ordering_group")
                        .and_then(Value::as_str)
                        .is_some_and(|g| proposed_groups.contains(g))
            })
        })
        .cloned()
        .collect();
    for key in pull_in {
        unchanged.retain(|k| k != &key);
        let mine = &our_fields[&key];
        let donor_cur = their_fields[&key].get("current").cloned().unwrap_or(Value::Null);
        let entry = json!({
            "field": key,
            "section": field_section(mine),
            "label": mine.get("label").and_then(Value::as_str).unwrap_or(&key),
            "units": mine.get("units").cloned().unwrap_or(Value::Null),
            "target": mine.get("current").cloned().unwrap_or(Value::Null),
            "donor": donor_cur,
        });
        entries.insert(key.clone(), entry);
        proposal.push((key, donor_cur));
    }

    let set_of = |key: &str| -> Option<String> {
        for f in [our_fields.get(key), their_fields.get(key)].into_iter().flatten() {
            if let Some(name) = dependent_set(f) {
                return Some(name);
            }
        }
        None
    };

    let mut held: Vec<Value> = Vec::new();
    let mut holding: BTreeSet<String> = BTreeSet::new();

    let hold = |entries_left: &[Value],
                proposal: &mut Vec<(String, Value)>,
                held: &mut Vec<Value>,
                holding: &mut BTreeSet<String>| {
        let mut holders: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for entry in entries_left {
            let reason = entry.get("reason").and_then(Value::as_str).unwrap_or("");
            let field_key = entry.get("field").and_then(Value::as_str).unwrap_or("");
            if HOLDING.contains(&reason) {
                if let Some(set_name) = set_of(field_key) {
                    holders.entry(set_name).or_default().push(field_key.to_string());
                }
            }
        }
        let mut kept_proposal = Vec::with_capacity(proposal.len());
        for (key, val) in proposal.drain(..) {
            if let Some(partners) = set_of(&key).and_then(|s| holders.get(&s)) {
                let mut item = entries[&key].clone();
                let obj = item.as_object_mut().unwrap();
                obj.insert("reason".to_string(), json!("held_back"));
                obj.insert("partners".to_string(), json!(partners));
                held.push(item);
                holding.extend(partners.iter().cloned());
            } else {
                kept_proposal.push((key, val));
            }
        }
        *proposal = kept_proposal;
    };

    hold(&left, &mut proposal, &mut held, &mut holding);

    // Pre-edit bounds check (using encoding bounds for joint ordering groups).
    let mut group_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (key, _) in &proposal {
        if let Some(g) = our_fields
            .get(key)
            .and_then(|f| f.get("ordering_group"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            *group_counts.entry(g.to_string()).or_insert(0) += 1;
        }
    }
    let mut out: Vec<Value> = Vec::new();
    let mut in_bounds = Vec::with_capacity(proposal.len());
    for (key, val) in proposal {
        let field = &our_fields[&key];
        let group = field
            .get("ordering_group")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let bounds = &field["bounds"];
        let is_joint = group.is_some_and(|g| group_counts.get(g).copied().unwrap_or(0) > 1);
        let (low, high) = if is_joint {
            (
                bounds.get("encoding_minimum").cloned().unwrap_or(Value::Null),
                bounds.get("encoding_maximum").cloned().unwrap_or(Value::Null),
            )
        } else {
            (
                bounds.get("minimum").cloned().unwrap_or(Value::Null),
                bounds.get("maximum").cloned().unwrap_or(Value::Null),
            )
        };
        let after = value_to_decimal(&val);
        let too_low = matches!((after, value_to_decimal(&low)), (Some(a), Some(l)) if a < l);
        let too_high = matches!((after, value_to_decimal(&high)), (Some(a), Some(h)) if a > h);
        if too_low || too_high {
            let mut item = entries[&key].clone();
            let obj = item.as_object_mut().unwrap();
            obj.insert("reason".to_string(), json!("out_of_bounds"));
            obj.insert("bounds".to_string(), json!({ "minimum": low, "maximum": high }));
            out.push(item);
        } else {
            in_bounds.push((key, val));
        }
    }
    let proposal = in_bounds;
    let mut proposal = proposal;
    hold(&out, &mut proposal, &mut held, &mut holding);

    // Group proposed fields into atomic edit units preserving discovery order.
    let unit_of: BTreeMap<String, String> = our_fields.iter().map(|(k, f)| (k.clone(), import_unit(f))).collect();
    let mut unit_order: Vec<String> = Vec::new();
    let mut units: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
    let mut proposal_map: BTreeMap<String, Value> = BTreeMap::new();
    for (key, val) in proposal {
        let unit_name = unit_of[&key].clone();
        if !units.contains_key(&unit_name) {
            unit_order.push(unit_name.clone());
        }
        units.entry(unit_name).or_default().push((key.clone(), val.clone()));
        proposal_map.insert(key, val);
    }

    let attempt = |names: &[String]| -> VbiosResult<EditResult> {
        let mut req: FieldChanges = Map::new();
        for name in names {
            for (k, v) in &units[name] {
                req.insert(k.clone(), v.clone());
            }
        }
        edit_with_registries(target, &req, dry_run, field_registry, reviewed_override)
    };

    let mut pending: Vec<String> = unit_order;
    let mut result: Option<EditResult> = None;
    let mut refused: Vec<(String, VbiosError)> = Vec::new();
    while !pending.is_empty() {
        match attempt(&pending) {
            Ok(res) => {
                result = Some(res);
                break;
            }
            Err(exc) => {
                if let Some(blamed) = blame_unit(&exc, &unit_of) {
                    if let Some(pos) = pending.iter().position(|n| n == &blamed) {
                        pending.remove(pos);
                        refused.push((blamed, exc));
                        continue;
                    }
                }
                let mut kept: Vec<String> = Vec::new();
                for name in &pending {
                    let mut candidate = kept.clone();
                    candidate.push(name.clone());
                    match attempt(&candidate) {
                        Ok(res) => {
                            result = Some(res);
                            kept.push(name.clone());
                        }
                        Err(err) => {
                            refused.push((name.clone(), err));
                        }
                    }
                }
                pending = kept;
                break;
            }
        }
    }

    let opted: BTreeSet<String> = left
        .iter()
        .filter(|e| e.get("reason").and_then(Value::as_str) == Some("opt_in"))
        .filter_map(|e| e.get("field").and_then(Value::as_str).map(ToString::to_string))
        .collect();

    let mut skipped: Vec<Value> = Vec::new();
    for entry in left.into_iter().chain(out) {
        let reason = entry.get("reason").and_then(Value::as_str).unwrap_or("");
        let key = entry.get("field").and_then(Value::as_str).unwrap_or("");
        if reason != "read_only" || holding.contains(key) {
            skipped.push(entry);
        }
    }
    skipped.extend(held);
    for (name, exc) in refused {
        let lifting_partners: Option<Vec<String>> = if exc.code == "ZERO_RPM_ABOVE_CURVE" {
            let joint: BTreeSet<String> = exc
                .details
                .get("joint_fields")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).map(ToString::to_string).collect())
                .unwrap_or_default();
            let partners: Vec<String> = ordered_keys
                .iter()
                .filter(|k| opted.contains(*k) && (joint.contains(*k) || k.as_str() == "fan_zero_rpm"))
                .cloned()
                .collect();
            (!partners.is_empty()).then_some(partners)
        } else {
            None
        };
        for (key, _) in &units[&name] {
            let mut item = entries[key].clone();
            let obj = item.as_object_mut().unwrap();
            obj.insert("reason".to_string(), json!("refused"));
            obj.insert("code".to_string(), json!(exc.code));
            obj.insert("message".to_string(), json!(exc.message));
            if let Some(ref partners) = lifting_partners {
                obj.insert("partners".to_string(), json!(partners));
            }
            skipped.push(item);
        }
    }
    skipped.sort_by_key(|e| {
        e.get("field")
            .and_then(Value::as_str)
            .and_then(|k| order.get(k))
            .copied()
            .unwrap_or(usize::MAX)
    });

    let mut applied_keys: Vec<String> = if result.is_some() {
        pending
            .iter()
            .flat_map(|name| units[name].iter().map(|(k, _)| k.clone()))
            .collect()
    } else {
        Vec::new()
    };
    applied_keys.sort_by_key(|k| order.get(k).copied().unwrap_or(usize::MAX));

    let mut changes_out = Map::new();
    let mut applied_entries = Vec::with_capacity(applied_keys.len());
    for key in &applied_keys {
        changes_out.insert(key.clone(), proposal_map[key].clone());
        applied_entries.push(entries[key].clone());
    }

    let report = json!({
        "schema_version": 1,
        "target": ours,
        "donor": theirs,
        "sections": sections,
        "include_opt_in": include_opt_in,
        "changes": Value::Object(changes_out),
        "applied": applied_entries,
        "skipped": skipped,
        "unchanged": unchanged,
        "warnings": warnings,
        "note": NOTE,
    });

    Ok((report, result))
}
