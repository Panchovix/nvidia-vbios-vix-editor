//! Output OCP, PCIe slot power, auxiliary/external connector power, connector sum power,
//! 12 V input current, and hardware power/current threshold resolvers.

use crate::editor::registry::common::{
    ada, ada_structural_evidence, ampere, can_edit, desktop_ocp_evidence, experimental_flag, extend_json_object, field,
    format_g, json_f64, json_i64, notebook_ocp_evidence, notebook_single_rail_ocp_evidence, ocp_evidence,
    rail_identity, single_rail_ocp_evidence, structural_row_evidence, third_party_evidence, turing, REVIEWED_GB20X_IDS,
    TURING_UNTESTED,
};
use crate::editor::registry::power_current::evidence::{
    ada_connector_input_evidence, ada_input_evidence, ada_nvvdd_current_evidence, ada_runtime_evidence,
    ada_slot_evidence, ampere_connector_current_evidence, ampere_connector_evidence, ampere_connector_sum_evidence,
    ampere_input_evidence, ampere_nvvdd_current_evidence, ampere_nvvdd_power_evidence, ampere_slot_current_evidence,
    ampere_slot_evidence, connector_input_channel_evidence, connector_input_report, input_current_evidence,
    slot_power_evidence, slot_power_tested, turing_connector_current_evidence, turing_connector_evidence,
    turing_nvvdd_limit_evidence, turing_slot_class1_evidence, turing_slot_current_evidence, turing_slot_evidence,
    ADA_INPUT_CURRENT_TESTED, AMPERE_UNLIMITED_RAW, CONNECTOR_INPUT_RATING, INPUT_CURRENT_TESTED,
    TURING_CONNECTOR_TESTED,
};
use crate::editor::registry::power_current::profiles::{
    ada_policy_fields, level_entries, profiles_decoded, sense_level_note, sense_level_profiles, top_profile_bounds,
    top_profile_note, top_profile_offsets, AdaPolicyOptions, PolicyRow,
};
use crate::editor::types::{Encoding, FieldBinding};
use crate::errors::{FormatResult, VbiosError, VbiosResult};
use crate::rom::blackwell::{PowerProfileField, CONNECTOR_INPUT_CHANNEL};
use crate::rom::image::{BiosImage, RomBackend};
use crate::rom::tables::{AmperePolicy, SameChannelRow, TableRom};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Returns `true` for a power row that stores the Ampere/Ada no-limit sentinel (`5001000`).
pub fn ampere_unlimited(default_raw: u32, maximum_raw: u32) -> bool {
    default_raw == AMPERE_UNLIMITED_RAW && maximum_raw == AMPERE_UNLIMITED_RAW
}

/// Returns the single Ampere/Turing power row matching `role`, or `None`.
pub fn ampere_policy(table: &TableRom, role: &str) -> FormatResult<Option<AmperePolicy>> {
    let items = table.ampere_policies(role)?;
    Ok((items.len() == 1).then(|| items.into_iter().next().unwrap()))
}

struct AmpereNvvddPowerItem {
    item: AmperePolicy,
    other_thresholds: Vec<SameChannelRow>,
}

fn ampere_nvvdd_power(table: &TableRom) -> FormatResult<Option<AmpereNvvddPowerItem>> {
    let blob = table.blob();
    let items: Vec<AmperePolicy> = table
        .ampere_policies("nvvdd_power")?
        .into_iter()
        .filter(|i| blob[i.offset + 14] == 0)
        .collect();
    let Some(mut item) = items.into_iter().next() else {
        return Ok(None);
    };
    let mut same = Vec::new();
    let mut other_thresholds = Vec::new();
    for o in item.same_channel_rows {
        if o.parameter_byte_0 == 0 {
            same.push(o);
        } else {
            other_thresholds.push(o);
        }
    }
    item.same_channel_rows = same;
    Ok(Some(AmpereNvvddPowerItem { item, other_thresholds }))
}

fn ampere_nvvdd_power_threshold(
    image: &BiosImage,
    parser: &RomBackend,
    table: &TableRom,
) -> VbiosResult<Vec<FieldBinding>> {
    let Some(found) = ampere_nvvdd_power(table)? else {
        return Ok(Vec::new());
    };
    let others = found.other_thresholds;
    let item = found.item;
    let mut note = String::new();
    for o in &others {
        note.push_str(&format!(
            "; row {} is another class-5 mW row on this channel (threshold index {}, {} W rated, {} W maximum; meaning unknown, no field): it is not counted as a second limit, since one RTX 3050 ran above its value without a slowdown once this row was raised",
            o.row,
            o.parameter_byte_0,
            format_g(f64::from(o.default_raw) / 1000.0),
            format_g(f64::from(o.maximum_raw) / 1000.0)
        ));
    }
    let mut extras = vec![
        ("opt_in".to_string(), json!(true)),
        ("threshold_index".to_string(), json!(0)),
    ];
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
        extras.push(("other_threshold_rows".to_string(), Value::Array(rows_json)));
    }
    let test = "one RTX 3050 (GA106, 37.5 W stock) slowed its core clock to about 2/3 at this threshold, reported as HW slowdown / HW thermal at low temperature; with rated and maximum raised together through another override tool the slowdown went from 78 % of a FurMark run to 21 % at 45 W, and at 50 W the GPU dropped off the bus in 2 of 4 runs, so it may protect the core VRM; not tested with this editor";
    let row_idx = item.row;
    let ch_idx = item.channel_index;
    ada_policy_fields(
        image,
        parser,
        table,
        &[PolicyRow::from(item)],
        ("nvvdd_power_threshold_max_w", "nvvdd_power_threshold_rated_w"),
        ("NVVDD output power threshold ceiling", "NVVDD output power threshold (rated)"),
        AdaPolicyOptions {
            group: "nvvdd-power-threshold",
            evidence: ampere_nvvdd_power_evidence(),
            reasons: (
                format!(
                    "experimental, opt-in: ceiling of the NVVDD output power hardware threshold (row {row_idx}, class 5 mW on NVVDD channel {ch_idx}, threshold index 0); raise it with the rated value; {test}{note}; stored value, not a hardware-safe rating"
                ),
                format!(
                    "experimental, opt-in: NVVDD output power hardware threshold (row {row_idx}, class 5 mW on NVVDD channel {ch_idx}, threshold index 0); a trip shows as a hardware slowdown, not as a power limit; {test}{note}; stored value, not a hardware-safe rating"
                ),
            ),
            upper_raw: 0x7FFF_FFFF,
            blocked: None,
            raised_risk: None,
            extras,
        },
    )
}

fn ampere_nvvdd_current(image: &BiosImage, parser: &RomBackend, table: &TableRom) -> VbiosResult<Vec<FieldBinding>> {
    let mut limits: Vec<AmperePolicy> = Vec::new();
    for item in table.ampere_policies("nvvdd_current")? {
        if item.maximum_raw < AMPERE_UNLIMITED_RAW && table.power_channel(item.channel_index)?[14] == 6 {
            limits.push(item);
        }
    }
    limits.sort_by_key(|i| i.maximum_raw);
    if limits.is_empty() {
        return Ok(Vec::new());
    }
    let mut iter = limits.into_iter();
    let mut item = iter.next().unwrap();
    let remaining: Vec<AmperePolicy> = iter.collect();

    let mut unlimited = Vec::new();
    let mut real_same = Vec::new();
    for o in item.same_channel_rows {
        if ampere_unlimited(o.default_raw, o.maximum_raw) {
            unlimited.push(o);
        } else {
            real_same.push(o);
        }
    }
    item.same_channel_rows = real_same;

    let mut skipped: BTreeSet<usize> = BTreeSet::new();
    skipped.insert(item.row);
    for o in item.same_channel_rows.iter().chain(unlimited.iter()) {
        skipped.insert(o.row);
    }

    struct OtherNvvddRow {
        row: usize,
        class: u8,
        power_channel: usize,
        minimum: u32,
        rated: u32,
        maximum: u32,
        units: String,
    }
    let others: Vec<OtherNvvddRow> = table
        .ampere_nvvdd_rows()?
        .into_iter()
        .filter(|r| !skipped.contains(&r.row) && !ampere_unlimited(r.default_raw, r.maximum_raw))
        .map(|r| OtherNvvddRow {
            row: r.row,
            class: r.policy_type,
            power_channel: r.channel_index,
            minimum: r.minimum_raw,
            rated: r.default_raw,
            maximum: r.maximum_raw,
            units: r.limit_unit,
        })
        .collect();

    let amount = |raw: u32, units: &str| -> String {
        let u = if units == "mA" { "A" } else { "W" };
        format!("{} {}", format_g(f64::from(raw) / 1000.0), u)
    };

    let rivals: Vec<&AmperePolicy> = remaining.iter().filter(|i| !skipped.contains(&i.row)).collect();
    let blocked = if rivals.is_empty() {
        None
    } else {
        let parts: Vec<String> = rivals
            .iter()
            .map(|i| {
                format!(
                    "row {} (power channel {}, rated {}, maximum {})",
                    i.row,
                    i.channel_index,
                    amount(i.default_raw, "mA"),
                    amount(i.maximum_raw, "mA")
                )
            })
            .collect();
        let verb = if rivals.len() == 1 {
            " is another class-0 mA row"
        } else {
            " are other class-0 mA rows"
        };
        Some(format!(
            "read-only: {}{} on an NVVDD output current channel; which row binds is unknown, so editing this row alone may have no effect",
            parts.join("; "),
            verb
        ))
    };

    let mut note = String::new();
    for o in &unlimited {
        note.push_str(&format!(
            "; row {} on the same channel holds that value as rated and maximum and is not counted as a second limit",
            o.row
        ));
    }
    let threshold_row = ampere_nvvdd_power(table)?.map(|t| t.item.row);
    for o in &others {
        let which_ch = if o.power_channel == item.channel_index {
            "this"
        } else {
            "another"
        };
        let detail = if threshold_row == Some(o.row) {
            "the NVVDD output power hardware threshold, nvvdd_power_threshold_rated_w".to_string()
        } else if o.class == 5 {
            "a hardware threshold, meaning unknown, no field".to_string()
        } else {
            "meaning unknown, no field".to_string()
        };
        note.push_str(&format!(
            "; row {} is a class-{} {} row on {} NVVDD channel ({}; {} rated, {} maximum; {}) and may bind first",
            o.row,
            o.class,
            o.units,
            which_ch,
            o.power_channel,
            amount(o.rated, &o.units),
            amount(o.maximum, &o.units),
            detail
        ));
    }
    if others.iter().any(|o| o.class == 5) {
        note.push_str("; a hardware threshold that trips shows as a hardware slowdown (HW slowdown / HW thermal), not as a power limit (seen on one RTX 3050 with row 16)");
    }

    let limit = "whether the firmware enforces it is unproven on Ampere; it likely protects the core VRM, which was sized for the stock value; not hardware-tested; once it is raised, the read-only reliability voltage ceiling (nvvdd_rel_max_mv) may be the next limit; values stay below 5001 A, the no-limit value of Ampere power rows, so this row stays a limit";

    let mut extras = vec![("opt_in".to_string(), json!(true))];
    if !unlimited.is_empty() {
        let rows_json: Vec<Value> = unlimited
            .iter()
            .map(|o| {
                json!({
                    "row": o.row,
                    "minimum": o.minimum_raw,
                    "rated": o.default_raw,
                    "maximum": o.maximum_raw,
                    "units": o.units,
                })
            })
            .collect();
        extras.push(("unlimited_rows".to_string(), Value::Array(rows_json)));
    }
    if !others.is_empty() {
        let rows_json: Vec<Value> = others
            .iter()
            .map(|o| {
                json!({
                    "row": o.row,
                    "class": o.class,
                    "power_channel": o.power_channel,
                    "minimum": o.minimum,
                    "rated": o.rated,
                    "maximum": o.maximum,
                    "units": o.units,
                })
            })
            .collect();
        extras.push(("other_nvvdd_rows".to_string(), Value::Array(rows_json)));
    }

    let row_idx = item.row;
    ada_policy_fields(
        image,
        parser,
        table,
        &[PolicyRow::from(item)],
        ("nvvdd_output_ocp_max_ma", "nvvdd_output_ocp_rated_ma"),
        ("NVVDD output current limit ceiling", "NVVDD output current limit (rated)"),
        AdaPolicyOptions {
            group: "nvvdd-output-ocp",
            evidence: ampere_nvvdd_current_evidence(),
            reasons: (
                format!(
                    "experimental, opt-in: ceiling of the NVVDD output current limit (row {row_idx}, class 0 mA, the lowest such row on the NVVDD output current channel); SET and enforcement untested; {limit}{note}; stored value, not a hardware-safe VRM rating"
                ),
                format!(
                    "experimental, opt-in: rated NVVDD output current limit (row {row_idx}, class 0 mA on the NVVDD output current channel); a power cap below the board power ceiling may come from it; {limit}{note}; stored value, not a hardware-safe VRM rating"
                ),
            ),
            upper_raw: AMPERE_UNLIMITED_RAW - 1,
            blocked,
            raised_risk: None,
            extras,
        },
    )
}

/// Per-rail output OCP limits (`nvvdd_output_ocp_*`, `msvdd_output_ocp_*`).
pub fn output_ocp(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    match parser {
        RomBackend::Table(table) if turing(parser) => {
            let items = table.ampere_policies("nvvdd_current_limit")?;
            if items.len() != 1 {
                return Ok(Vec::new());
            }
            let threshold_items = table.ampere_policies("nvvdd_threshold")?;
            let others: Vec<Value> = threshold_items
                .iter()
                .map(|t| {
                    json!({
                        "row": t.vbios_row_index,
                        "power_channel": t.channel_index,
                        "minimum": t.minimum_raw,
                        "rated": t.default_raw,
                        "maximum": t.maximum_raw,
                        "units": "mA",
                    })
                })
                .collect();
            let mut note = String::new();
            for t in &threshold_items {
                note.push_str(&format!(
                    "; row {} is a class-5 mA threshold on another NVVDD channel ({}; {} A rated, {} A maximum; meaning unknown, no field) and may bind first",
                    t.vbios_row_index,
                    t.channel_index,
                    format_g(f64::from(t.default_raw) / 1000.0),
                    format_g(f64::from(t.maximum_raw) / 1000.0)
                ));
            }
            let mut extras = vec![("opt_in".to_string(), json!(true))];
            if !others.is_empty() {
                extras.push(("nvvdd_threshold_rows".to_string(), Value::Array(others)));
            }
            let rows: Vec<PolicyRow> = items.into_iter().map(PolicyRow::from).collect();
            ada_policy_fields(
                image,
                parser,
                table,
                &rows,
                ("nvvdd_output_ocp_max_ma", "nvvdd_output_ocp_rated_ma"),
                ("NVVDD output current limit ceiling", "NVVDD output current limit (rated)"),
                AdaPolicyOptions {
                    group: "nvvdd-output-ocp",
                    evidence: turing_nvvdd_limit_evidence(),
                    reasons: (
                        format!(
                            "experimental, opt-in: ceiling of the NVVDD output current limit (row 13, class 10, not described in nvgpu); SET and enforcement untested; {TURING_UNTESTED}{note}; stored value, not a hardware-safe VRM rating"
                        ),
                        format!(
                            "experimental, opt-in: rated NVVDD output current limit (row 13, class 10 on the NVVDD current sensor channel); whether the firmware enforces it is unknown; it guards the VRM, so keep it unless a load log shows the NVVDD current near it; {TURING_UNTESTED}{note}; stored value, not a hardware-safe VRM rating"
                        ),
                    ),
                    upper_raw: 0x7FFF_FFFF,
                    blocked: None,
                    raised_risk: None,
                    extras,
                },
            )
        }
        RomBackend::Table(table) if ampere(parser) => ampere_nvvdd_current(image, parser, table),
        RomBackend::Table(table) if ada(parser) => {
            let Some(mut item) = table.ada_policy("nvvdd_current")? else {
                return Ok(Vec::new());
            };
            let blob = table.blob();
            let has_class1 = table.power_rows()?.iter().any(|r| {
                r.policy_type == 1
                    && r.limit_unit == "mA"
                    && r.row != item.vbios_row_index
                    && usize::from(blob[r.offset + 1]) == item.channel_index
            });
            if has_class1 {
                let mut unlimited = Vec::new();
                let mut real_same = Vec::new();
                for o in item.same_channel_rows {
                    if ampere_unlimited(o.default_raw, o.maximum_raw) {
                        unlimited.push(o);
                    } else {
                        real_same.push(o);
                    }
                }
                item.same_channel_rows = real_same;
                let limit = "whether the firmware enforces it is unproven on Ada (no Ada GET of this row, and it is absent from the runtime policy list of the RTX 2000 Ada, whose row 12 is class 0); the ASUS ROG Strix RTX 4090 XOC image raises it to 1000 A; it likely protects the core VRM, which was sized for the stock value; not hardware-tested; once it is raised, the reliability voltage ceiling (REL) may be the next limit; values stay below 5001 A, the no-limit value of these rows, so this row stays a limit";
                let mut note = String::new();
                for o in &unlimited {
                    note.push_str(&format!(
                        "; row {} on the same channel holds that value as rated and maximum and is not counted as a second limit",
                        o.row
                    ));
                }
                let mut extras = vec![("opt_in".to_string(), json!(true))];
                if !unlimited.is_empty() {
                    let rows_json: Vec<Value> = unlimited
                        .iter()
                        .map(|o| {
                            json!({
                                "row": o.row,
                                "minimum": o.minimum_raw,
                                "rated": o.default_raw,
                                "maximum": o.maximum_raw,
                                "units": o.units,
                            })
                        })
                        .collect();
                    extras.push(("unlimited_rows".to_string(), Value::Array(rows_json)));
                }
                let row_idx = item.vbios_row_index;
                return ada_policy_fields(
                    image,
                    parser,
                    table,
                    &[PolicyRow::from(item)],
                    ("nvvdd_output_ocp_max_ma", "nvvdd_output_ocp_rated_ma"),
                    ("NVVDD output current limit ceiling", "NVVDD output current limit (rated)"),
                    AdaPolicyOptions {
                        group: "nvvdd-output-ocp",
                        evidence: ada_nvvdd_current_evidence(),
                        reasons: (
                            format!(
                                "experimental, opt-in: ceiling of the NVVDD output current limit (row {row_idx}, class 0 mA on the NVVDD output current channel); SET and enforcement untested; {limit}{note}; stored value, not a hardware-safe VRM rating"
                            ),
                            format!(
                                "experimental, opt-in: rated NVVDD output current limit (row {row_idx}, class 0 mA on the NVVDD output current channel); {limit}{note}; stored value, not a hardware-safe VRM rating"
                            ),
                        ),
                        upper_raw: AMPERE_UNLIMITED_RAW - 1,
                        blocked: None,
                        raised_risk: None,
                        extras,
                    },
                );
            }
            let evidence = vec![
                extend_json_object(
                    ada_structural_evidence(),
                    json!({
                        "format": "Ada power row class 0 mA on channel 19 (NVVDD output current sensor, rail 1)",
                    }),
                ),
                extend_json_object(
                    ada_runtime_evidence(),
                    json!({
                        "observation": "row 13 is absent from the runtime policy list (mask 0x1c13f)",
                    }),
                ),
            ];
            Ok(vec![field(
                "nvvdd_output_ocp_max_ma",
                "NVVDD output current policy ceiling",
                "mA",
            )
            .current_i64(i64::from(item.maximum_raw))
            .bounds_values(None, None)
            .editable(false)
            .evidence(evidence)
            .writable_status("unsupported")
            .stored_units("mA")
            .value_semantics("stored-policy-maximum")
            .extra("policy_indices", json!([item.vbios_row_index]))
            .extra(
                "raw_bounds",
                json!({
                    "minimum": item.minimum_raw,
                    "rated": item.default_raw,
                    "maximum": item.maximum_raw,
                    "units": "mA",
                }),
            )
            .reason("read-only: class-0 NVVDD output-current policy; whether the firmware enforces it is unproven (absent from the runtime policy list of the RTX 2000 Ada)")
            .build()])
        }
        RomBackend::Blackwell(bw) => {
            let mut result = Vec::new();
            let rated_editable = profiles_decoded(parser);
            for item in bw.output_ocp_policies()? {
                let known = item.association_recognized;
                let editable = known && can_edit(image, parser);
                let base_ev = match item.association_basis.as_deref() {
                    Some("structural-channel") => single_rail_ocp_evidence(),
                    Some("structural-notebook") => notebook_ocp_evidence(),
                    Some("structural-desktop") => desktop_ocp_evidence(),
                    Some("structural-notebook-single-rail") => notebook_single_rail_ocp_evidence(),
                    _ => ocp_evidence(),
                };
                let evidence = vec![extend_json_object(
                    base_ev,
                    json!({ "immutable_row_sha256": item.immutable_row_sha256 }),
                )];
                let mut identity = rail_identity(parser, &item.logical_rail_id, None, item.power_monitor_rail_id, true);
                identity
                    .as_object_mut()
                    .unwrap()
                    .insert("vbios_policy_index".to_string(), json!(item.vbios_row_index));
                let rail_lower = item.logical_rail_id.to_ascii_lowercase();
                let ordering = known.then(|| (format!("{rail_lower}-output-ocp"), json_i64(0), json_i64(0x7FFF_FFFF)));
                let max_reason = if known {
                    "static maximum: widens what a runtime client may request; the boot OCP is the rated value; runtime SET and enforcement untested"
                } else if item.rail_absent {
                    "this recognized single-rail layout exposes only logic/NVVDD"
                } else {
                    "row shape/device/monitor association is outside reviewed evidence"
                };
                let writable_status = if editable {
                    "verified"
                } else if known {
                    "unsupported"
                } else {
                    "unknown"
                };
                result.push(
                    field(
                        format!("{rail_lower}_output_ocp_max_ma"),
                        format!("{} output OCP policy ceiling", item.logical_rail_id),
                        "mA",
                    )
                    .current_opt_i64(known.then_some(i64::from(item.maximum_raw)))
                    .bounds_opt_i64(
                        known.then_some(i64::from(item.default_raw)),
                        known.then_some(0x7FFF_FFFF),
                    )
                    .editable(editable)
                    .evidence(evidence.clone())
                    .offsets(if editable {
                        vec![item.maximum_offset]
                    } else {
                        Vec::new()
                    })
                    .encoding(if known { Encoding::U32 } else { Encoding::None })
                    .scale_i64(1)
                    .stored_units_opt(known.then(|| "mA".to_string()))
                    .writable_status(writable_status)
                    .value_semantics("stored-policy-maximum")
                    .extra("rail_identity", identity.clone())
                    .extra(
                        "factory_rated_ma",
                        if known { json!(item.default_raw) } else { Value::Null },
                    )
                    .extra(
                        "raw_bounds",
                        json!({
                            "minimum": item.minimum_raw,
                            "rated": item.default_raw,
                            "maximum": item.maximum_raw,
                            "units": item.units,
                        }),
                    )
                    .extra(
                        "policy_types",
                        json!({
                            "vbios": item.row_type,
                            "rm": item.rm_policy_type,
                            "api": item.api_policy_type,
                        }),
                    )
                    .extra(
                        "monitor",
                        json!({
                            "index": item.monitor_index,
                            "class": item.monitor_class,
                            "rail_id": item.power_monitor_rail_id,
                        }),
                    )
                    .ordering_group_opt(ordering)
                    .reason(max_reason)
                    .build(),
                );
                if known {
                    let mut rated_ev = evidence;
                    rated_ev.push(extend_json_object(
                        third_party_evidence(),
                        json!({
                            "observation": "rows13/14 rated values are the enforced OCP: lowering them to 100 A clamped GPC/XBAR under load; XOC images raise them to 2000/1000 A",
                        }),
                    ));
                    let rated_reason = match item.association_basis.as_deref() {
                        Some("saved-get") => {
                            "experimental: rated output OCP enforced from boot (saved GET current = rated); not hardware-tested; stored value, not a hardware-safe current rating"
                        }
                        Some("structural-notebook") => {
                            "experimental: rated output OCP; on the GET-reviewed sources it is enforced from boot (current = rated); this notebook image has the Max-Q rows and channel chains but no saved GET; not hardware-tested; stored value, not a hardware-safe current rating"
                        }
                        Some("structural-notebook-single-rail") => {
                            "experimental: rated output OCP; on the GET-reviewed sources it is enforced from boot (current = rated); this notebook image has the NVVDD row and channel chain of the single-rail images but no saved GET; not hardware-tested; stored value, not a hardware-safe current rating"
                        }
                        Some("structural-desktop") => {
                            "experimental: rated output OCP; on the GET-reviewed sources it is enforced from boot (current = rated); this image has their desktop rows and channel chains but no saved GET; not hardware-tested; stored value, not a hardware-safe current rating"
                        }
                        _ => {
                            "experimental: rated output OCP; on the GET-reviewed sources it is enforced from boot (current = rated); this image matches their NVVDD channel chain but has no saved GET; not hardware-tested; stored value, not a hardware-safe current rating"
                        }
                    };
                    result.push(
                        field(
                            format!("{rail_lower}_output_ocp_rated_ma"),
                            format!("{} output OCP rated limit", item.logical_rail_id),
                            "mA",
                        )
                        .current_i64(i64::from(item.default_raw))
                        .bounds_i64(i64::from(item.minimum_raw), i64::from(item.maximum_raw))
                        .editable(editable && rated_editable)
                        .evidence(rated_ev)
                        .offsets(vec![item.offset + 17])
                        .encoding(Encoding::U32)
                        .scale_i64(1)
                        .stored_units("mA")
                        .value_semantics("stored-policy-rated-default")
                        .extra("rail_identity", identity)
                        .extra("policy_indices", json!([item.vbios_row_index]))
                        .experimental(true)
                        .ordering_group(format!("{rail_lower}-output-ocp"), json_i64(0), json_i64(0x7FFF_FFFF))
                        .extra(
                            "policy_types",
                            json!({
                                "vbios": item.row_type,
                                "rm": item.rm_policy_type,
                                "api": item.api_policy_type,
                            }),
                        )
                        .reason(rated_reason)
                        .build(),
                    );
                }
            }
            Ok(result)
        }
        RomBackend::Table(_) => Ok(Vec::new()),
    }
}

/// PCIe slot power ceiling and rated threshold (`slot_power_*`).
pub fn slot_power(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    match parser {
        RomBackend::Table(table) => {
            let item: Option<PolicyRow> = if ada(parser) {
                table.ada_policy("slot_power")?.map(PolicyRow::from)
            } else {
                ampere_policy(table, "slot_power")?.map(PolicyRow::from)
            };
            let Some(item) = item else {
                return Ok(Vec::new());
            };
            let reasons = if turing(parser) && item.policy_type == 1 {
                (
                    format!(
                        "experimental: ceiling of the PCIe slot power policy, a class-1 policy like the TGP; SET and enforcement untested; {TURING_UNTESTED}; stored value, not a hardware-safe slot rating"
                    ),
                    format!(
                        "experimental: rated slot power limit, a class-1 policy like the TGP on the slot 12 V channel; at stock it held the slot input of one slot-powered GTX 1650 at 62.5 W (63 W rated) and the board near 66 W under a raised TGP; an edit of it is {TURING_UNTESTED}; the PCIe CEM rates the slot at 66 W (12 V) and 75 W in all; stored value, not a hardware-safe slot rating"
                    ),
                )
            } else if turing(parser) {
                (
                    format!(
                        "experimental: ceiling of the PCIe slot power policy; SET and enforcement untested; {TURING_UNTESTED}; stored value, not a hardware-safe slot rating"
                    ),
                    format!(
                        "experimental: rated slot power limit; on the RTX 2000 Ada the same row is enforced from boot (saved GET current = rated); with the connector limits it may cap the board power below a raised TGP; {TURING_UNTESTED}; the PCIe CEM rates the slot at 66 W (12 V) and 75 W in all; stored value, not a hardware-safe slot rating"
                    ),
                )
            } else {
                let tested = slot_power_tested(table.family().as_str());
                (
                    format!("ceiling of the PCIe slot power policy; {tested}; stored value, not a hardware-safe slot rating"),
                    format!("rated slot power limit; on the RTX 2000 Ada it is enforced from boot (saved GET current = rated) and caps a slot-powered board; {tested}; stored value, not a hardware-safe slot rating"),
                )
            };
            let evidence = if ada(parser) {
                ada_slot_evidence()
            } else if !turing(parser) {
                ampere_slot_evidence()
            } else if item.policy_type == 1 {
                turing_slot_class1_evidence()
            } else {
                turing_slot_evidence()
            };
            ada_policy_fields(
                image,
                parser,
                table,
                &[item],
                ("slot_power_max_w", "slot_power_rated_w"),
                ("PCIe slot power ceiling", "PCIe slot power limit (rated)"),
                AdaPolicyOptions {
                    group: "slot-power",
                    evidence,
                    reasons,
                    upper_raw: 0x7FFF_FFFF,
                    blocked: None,
                    raised_risk: None,
                    extras: Vec::new(),
                },
            )
        }
        RomBackend::Blackwell(bw) => {
            let item = bw.slot_power_policy()?;
            if !item.association_recognized {
                return Ok(Vec::new());
            }
            let editable = can_edit(image, parser) && profiles_decoded(parser);
            let index = item.vbios_row_index;
            let mut evidence = vec![
                extend_json_object(
                    slot_power_evidence(),
                    json!({ "immutable_row_sha256": item.immutable_row_sha256 }),
                ),
                extend_json_object(
                    third_party_evidence(),
                    json!({
                        "observation": "power-monitor channel 1 is the PCIe slot input (about 6 W of 555 W on a connector-powered 5090)",
                    }),
                ),
            ];
            let reviewed = index == 19;
            if !reviewed {
                evidence.insert(
                    0,
                    extend_json_object(
                        structural_row_evidence(),
                        json!({
                            "format": format!("GB20x power40/38-or-3d/66/14 row{index} type2; byte1 0; monitor index 1"),
                            "observation": "same immutable shape as the GET-reviewed SFF row19 slot policy",
                        }),
                    ),
                );
            }
            let enc_max = json_f64(f64::from(0x7FFF_FFFF_u32) / 1000.0);
            let tested = slot_power_tested("gb20x");
            let raw_bounds = json!({
                "minimum": item.minimum_raw,
                "rated": item.default_raw,
                "maximum": item.maximum_raw,
                "units": "mW",
            });
            let monitor = json!({ "index": item.monitor_index, "class": 8 });
            let rated_reason = if reviewed {
                format!(
                    "rated slot power limit enforced from boot (saved GET current = rated); {tested}; stored value, not a hardware-safe slot rating"
                )
            } else {
                format!(
                    "rated slot power limit; on the GET-reviewed SFF it is enforced from boot (current = rated); this image has no saved GET; {tested}; stored value, not a hardware-safe slot rating"
                )
            };
            Ok(vec![
                field("slot_power_max_w", "PCIe slot power ceiling", "W")
                    .current_f64(f64::from(item.maximum_raw) / 1000.0)
                    .bounds_f64(
                        f64::from(item.default_raw) / 1000.0,
                        f64::from(0x7FFF_FFFF_u32) / 1000.0,
                    )
                    .editable(editable)
                    .evidence(evidence.clone())
                    .offsets(vec![item.maximum_offset])
                    .encoding(Encoding::U32)
                    .scale_i64(1000)
                    .stored_units("mW")
                    .value_semantics("stored-policy-maximum")
                    .reason(format!(
                        "ceiling of the PCIe slot power policy; {tested}; stored value, not a hardware-safe slot rating"
                    ))
                    .experimental_opt(experimental_flag(parser, "slot_power_max_w"))
                    .ordering_group("slot-power", json_i64(0), enc_max.clone())
                    .extra("policy_indices", json!([index]))
                    .extra("vbios_policy_index", json!(index))
                    .extra("monitor", monitor.clone())
                    .extra("raw_bounds", raw_bounds.clone())
                    .build(),
                field("slot_power_rated_w", "PCIe slot power limit (rated)", "W")
                    .current_f64(f64::from(item.default_raw) / 1000.0)
                    .bounds_f64(
                        f64::from(item.minimum_raw) / 1000.0,
                        f64::from(item.maximum_raw) / 1000.0,
                    )
                    .editable(editable)
                    .evidence(evidence)
                    .offsets(vec![item.default_offset])
                    .encoding(Encoding::U32)
                    .scale_i64(1000)
                    .stored_units("mW")
                    .value_semantics("stored-policy-rated-default")
                    .reason(rated_reason)
                    .experimental_opt(experimental_flag(parser, "slot_power_rated_w"))
                    .ordering_group("slot-power", json_i64(0), enc_max)
                    .extra("policy_indices", json!([index]))
                    .extra("vbios_policy_index", json!(index))
                    .extra("monitor", monitor)
                    .extra("raw_bounds", raw_bounds)
                    .build(),
            ])
        }
    }
}

fn connector_input_limits(
    image: &BiosImage,
    parser: &RomBackend,
    threshold_rows: &[SameChannelRow],
    current_limit_rows: &[SameChannelRow],
) -> String {
    let keys = |resolver: fn(&BiosImage, &RomBackend) -> VbiosResult<Vec<FieldBinding>>| -> Vec<String> {
        resolver(image, parser)
            .map(|list| list.into_iter().map(|b| b.descriptor.key).collect())
            .unwrap_or_default()
    };
    let slot = keys(slot_power);
    let ic_keys = keys(input_current);
    let current: Vec<&str> = [
        "input_current_rated_ma",
        "input_current_max_ma",
        "input_current_policy7_limit_ma",
    ]
    .into_iter()
    .filter(|k| ic_keys.iter().any(|found| found == k))
    .collect();

    let mut parts = vec!["the board power limit".to_string()];
    if !slot.is_empty() {
        parts.push(format!("the PCIe slot limit ({})", slot.join(", ")));
    }
    if !current.is_empty() {
        let noun = if ada(parser) { "threshold" } else { "limit" };
        parts.push(format!("the 12 V input current {noun} ({})", current.join(", ")));
    }
    let mut text = if parts.len() > 1 {
        format!(
            "{} and {} still apply and may bind next",
            parts[..parts.len() - 1].join(", "),
            parts[parts.len() - 1]
        )
    } else {
        format!("{} still applies and may bind next", parts[0])
    };
    for row in threshold_rows {
        let approx_w = (f64::from(row.default_raw) * 12.0 / 1000.0).round_ties_even() as i64;
        text.push_str(&format!(
            "; row {}, a {} A current threshold (rated) on this connector input, about {} W at 12 V, has no field and may hold the connector first",
            row.row,
            format_g(f64::from(row.default_raw) / 1000.0),
            approx_w
        ));
    }
    for row in current_limit_rows {
        let approx_w = (f64::from(row.default_raw) * 12.0 / 1000.0).round_ties_even() as i64;
        text.push_str(&format!(
            "; row {}, a {} A current limit (class 0, enforcement unknown) on this connector input, about {} W at 12 V, has no field and may bind next",
            row.row,
            format_g(f64::from(row.default_raw) / 1000.0),
            approx_w
        ));
    }
    text
}

fn connector_input_power(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    match parser {
        RomBackend::Table(table) => {
            let Ok(items) = table.ada_connector_policies() else {
                return Ok(Vec::new());
            };
            if items.is_empty() {
                return Ok(Vec::new());
            }
            let mut result = Vec::new();
            for (idx, item) in items.into_iter().enumerate() {
                let number = idx + 1;
                let limits = connector_input_limits(image, parser, &item.threshold_rows, &item.current_limit_rows);
                let max_key = format!("connector_{number}_power_max_w");
                let rated_key = format!("connector_{number}_power_rated_w");
                let max_label = format!("Connector power channel {number} ceiling");
                let rated_label = format!("Connector power channel {number} limit (rated)");
                let where_str = format!("power channel {}, rail {:#04x}", item.channel_index, item.channel_rail);
                let reasons = (
                    format!(
                        "experimental, opt-in: ceiling of the per-connector input power policy of the auxiliary power connector ({where_str}); SET and enforcement untested; {CONNECTOR_INPUT_RATING}; {limits}; stored value, not a hardware-safe connector rating"
                    ),
                    format!(
                        "experimental, opt-in: rated limit of the per-connector input power policy of the auxiliary power connector ({where_str}); readings from one RTX 4070 with one 8-pin connector point to this policy holding that connector near 150 W under a raised board power limit (inferred); {CONNECTOR_INPUT_RATING}; {limits}; not hardware-tested; stored value, not a hardware-safe connector rating"
                    ),
                );
                let mut extras = vec![
                    ("opt_in".to_string(), json!(true)),
                    ("connector".to_string(), json!(number)),
                    ("channel_rail".to_string(), json!(item.channel_rail)),
                    ("power_input".to_string(), json!("auxiliary-connector")),
                ];
                if !item.threshold_rows.is_empty() {
                    let rows_json: Vec<Value> = item
                        .threshold_rows
                        .iter()
                        .map(|t| {
                            json!({
                                "row": t.row,
                                "parameter_byte_0": t.parameter_byte_0,
                                "minimum": t.minimum_raw,
                                "rated": t.default_raw,
                                "maximum": t.maximum_raw,
                                "units": t.units,
                            })
                        })
                        .collect();
                    extras.push(("threshold_rows".to_string(), Value::Array(rows_json)));
                }
                if !item.current_limit_rows.is_empty() {
                    let rows_json: Vec<Value> = item
                        .current_limit_rows
                        .iter()
                        .map(|t| {
                            json!({
                                "row": t.row,
                                "parameter_byte_0": t.parameter_byte_0,
                                "minimum": t.minimum_raw,
                                "rated": t.default_raw,
                                "maximum": t.maximum_raw,
                                "units": t.units,
                            })
                        })
                        .collect();
                    extras.push(("current_limit_rows".to_string(), Value::Array(rows_json)));
                }
                let blocked = if item.unrecognized_rows.is_empty() {
                    None
                } else {
                    let parts: Vec<String> = item
                        .unrecognized_rows
                        .iter()
                        .map(|o| {
                            format!(
                                "row {} (class 4 mW on power channel {}, rail {:#04x}, rated {} W, maximum {} W)",
                                o.row,
                                o.channel_index,
                                o.channel_rail,
                                format_g(f64::from(o.default_raw) / 1000.0),
                                format_g(f64::from(o.maximum_raw) / 1000.0)
                            )
                        })
                        .collect();
                    let verb = if item.unrecognized_rows.len() == 1 {
                        " is another connector input policy"
                    } else {
                        " are other connector input policies"
                    };
                    let rows_json: Vec<Value> = item
                        .unrecognized_rows
                        .iter()
                        .map(|o| {
                            json!({
                                "row": o.row,
                                "power_channel": o.channel_index,
                                "channel_rail": o.channel_rail,
                                "minimum": o.minimum_raw,
                                "rated": o.default_raw,
                                "maximum": o.maximum_raw,
                                "units": o.units,
                            })
                        })
                        .collect();
                    extras.push(("unrecognized_connector_rows".to_string(), Value::Array(rows_json)));
                    Some(format!(
                        "read-only: {}{} without a recognized shape; which connector limit binds is unknown, so editing this row alone may have no effect",
                        parts.join("; "),
                        verb
                    ))
                };
                let group = format!("connector-{number}-power");
                result.extend(ada_policy_fields(
                    image,
                    parser,
                    table,
                    &[PolicyRow::from(item)],
                    (&max_key, &rated_key),
                    (&max_label, &rated_label),
                    AdaPolicyOptions {
                        group: &group,
                        evidence: ada_connector_input_evidence(),
                        reasons,
                        upper_raw: 0x7FFF_FFFF,
                        blocked,
                        raised_risk: None,
                        extras,
                    },
                )?);
            }
            Ok(result)
        }
        RomBackend::Blackwell(bw) => {
            let Ok(items) = bw.connector_power_policies() else {
                return Ok(Vec::new());
            };
            if items.is_empty() {
                return Ok(Vec::new());
            }
            let decoded = profiles_decoded(parser);
            let editable = can_edit(image, parser) && decoded && items.len() == 1;
            let blocked_reason = if items.len() > 1 {
                let rows_str = items
                    .iter()
                    .map(|i| i.vbios_row_index.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(format!(
                    "read-only: rows {rows_str} all read the auxiliary connector input channel; which row binds is unknown, so editing one alone may have no effect"
                ))
            } else if !decoded {
                Some("read-only: the power override profiles do not decode, so a profile may override this policy; editing it alone may have no effect".to_string())
            } else {
                None
            };
            let enc_max = json_f64(f64::from(0x7FFF_FFFF_u32) / 1000.0);
            let mut result = Vec::new();
            for (idx, item) in items.iter().enumerate() {
                let number = idx + 1;
                let limits = connector_input_limits(image, parser, &[], &[]);
                let max_key = format!("connector_{number}_power_max_w");
                let rated_key = format!("connector_{number}_power_rated_w");
                let max_label = format!("Connector power channel {number} ceiling");
                let rated_label = format!("Connector power channel {number} limit (rated)");
                let where_str = format!("power channel {}, rail {:#04x}", item.monitor_index, item.channel_rail);
                let max_reason = blocked_reason.clone().unwrap_or_else(|| {
                    format!(
                        "experimental, opt-in: ceiling of the per-connector input power policy of the auxiliary power connector ({where_str}); SET and enforcement untested; {CONNECTOR_INPUT_RATING}; {limits}; stored value, not a hardware-safe connector rating"
                    )
                });
                let rated_reason = blocked_reason.clone().unwrap_or_else(|| {
                    format!(
                        "experimental, opt-in: rated limit of the per-connector input power policy of the auxiliary power connector ({where_str}); readings from one RTX 4070 with one 8-pin connector point to this policy holding that connector near 150 W under a raised board power limit (inferred); {CONNECTOR_INPUT_RATING}; {limits}; not hardware-tested; stored value, not a hardware-safe connector rating"
                    )
                });
                let index = item.vbios_row_index;
                let evidence = vec![
                    extend_json_object(
                        structural_row_evidence(),
                        json!({
                            "immutable_row_sha256": item.immutable_row_sha256,
                            "scope": "RTX PRO 4000 SFF 98.03.AA.00.02 (the GET-reviewed row 19 slot policy template); RTX 5060 Ti 98.06.1F.80.06 and 98.06.39.00.B2 (row 17)",
                            "format": format!("GB20x power40/38-or-3d/66/14 row{index} type2; byte1 0; monitor index {}", item.monitor_index),
                            "observation": "the shape of the GET-reviewed SFF row19 slot policy with its monitor byte excluded, on the auxiliary connector input channel; one such row (row 17, 150 W) on the RTX 5060 Ti images, none on the other GB20x images",
                        }),
                    ),
                    connector_input_channel_evidence(),
                    connector_input_report(),
                ];
                let group = format!("connector-{number}-power");
                let monitor = json!({ "index": item.monitor_index, "class": 8 });
                let raw_bounds = json!({
                    "minimum": item.minimum_raw,
                    "rated": item.default_raw,
                    "maximum": item.maximum_raw,
                    "units": "mW",
                });
                let shared_extras = vec![
                    ("opt_in".to_string(), json!(true)),
                    ("connector".to_string(), json!(number)),
                    ("channel_rail".to_string(), json!(item.channel_rail)),
                    ("power_input".to_string(), json!("auxiliary-connector")),
                    ("policy_indices".to_string(), json!([index])),
                    ("vbios_policy_index".to_string(), json!(index)),
                    ("monitor".to_string(), monitor),
                    ("power_channel".to_string(), json!(item.monitor_index)),
                    ("raw_bounds".to_string(), raw_bounds),
                ];
                result.push(
                    field(max_key, max_label, "W")
                        .current_f64(f64::from(item.maximum_raw) / 1000.0)
                        .bounds_f64(
                            f64::from(item.default_raw) / 1000.0,
                            f64::from(0x7FFF_FFFF_u32) / 1000.0,
                        )
                        .editable(editable)
                        .evidence(evidence.clone())
                        .offsets(vec![item.maximum_offset])
                        .encoding(Encoding::U32)
                        .scale_i64(1000)
                        .stored_units("mW")
                        .experimental(true)
                        .ordering_group(group.clone(), json_i64(0), enc_max.clone())
                        .value_semantics("stored-policy-maximum")
                        .reason(max_reason)
                        .extras(shared_extras.clone())
                        .build(),
                );
                result.push(
                    field(rated_key, rated_label, "W")
                        .current_f64(f64::from(item.default_raw) / 1000.0)
                        .bounds_f64(
                            f64::from(item.minimum_raw) / 1000.0,
                            f64::from(item.maximum_raw) / 1000.0,
                        )
                        .editable(editable)
                        .evidence(evidence)
                        .offsets(vec![item.default_offset])
                        .encoding(Encoding::U32)
                        .scale_i64(1000)
                        .stored_units("mW")
                        .experimental(true)
                        .ordering_group(group, json_i64(0), enc_max.clone())
                        .value_semantics("stored-policy-rated-default")
                        .reason(rated_reason)
                        .extras(shared_extras)
                        .build(),
                );
            }
            Ok(result)
        }
    }
}

/// Auxiliary external power connector limits (`connector_N_power_*`).
pub fn connector_power(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if ada(parser) || matches!(parser, RomBackend::Blackwell(_)) {
        return connector_input_power(image, parser);
    }
    let RomBackend::Table(table) = parser else {
        return Ok(Vec::new());
    };
    if !(ampere(parser) || turing(parser)) {
        return Ok(Vec::new());
    }
    let is_tu = turing(parser);
    let tested = if is_tu {
        TURING_CONNECTOR_TESTED
    } else {
        "not hardware-tested"
    };
    let prefix = if is_tu { "" } else { "experimental: " };
    let mut result = Vec::new();
    for (idx, item) in table.ampere_policies("connector_power")?.into_iter().enumerate() {
        let number = idx + 1;
        let rail = item.channel_rail;
        let max_key = format!("connector_{number}_power_max_w");
        let rated_key = format!("connector_{number}_power_rated_w");
        let max_label = format!("Connector power channel {number} ceiling");
        let rated_label = format!("Connector power channel {number} limit (rated)");
        let group = format!("connector-{number}-power");
        let max_tail = if is_tu {
            TURING_CONNECTOR_TESTED
        } else {
            "SET and enforcement untested"
        };
        let evidence = if is_tu {
            turing_connector_evidence()
        } else {
            ampere_connector_evidence()
        };
        result.extend(ada_policy_fields(
            image,
            parser,
            table,
            &[PolicyRow::from(item)],
            (&max_key, &rated_key),
            (&max_label, &rated_label),
            AdaPolicyOptions {
                group: &group,
                evidence,
                reasons: (
                    format!(
                        "{prefix}ceiling of the power policy of one external 12 V connector channel (rail {rail:#04x}); {max_tail}; stored value, not a hardware-safe connector rating"
                    ),
                    format!(
                        "{prefix}rated power limit of one external 12 V connector channel (rail {rail:#04x}); with the slot limit it may cap the board power below a raised TGP; {tested}; stored value, not a hardware-safe connector rating"
                    ),
                ),
                upper_raw: 0x7FFF_FFFF,
                blocked: None,
                raised_risk: None,
                extras: vec![
                    ("connector".to_string(), json!(number)),
                    ("channel_rail".to_string(), json!(rail)),
                ],
            },
        )?);
    }
    Ok(result)
}

/// Summed external connector power limits (`connector_sum_power_*`).
pub fn connector_sum_power(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let RomBackend::Table(table) = parser else {
        return Ok(Vec::new());
    };
    if !ampere(parser) {
        return Ok(Vec::new());
    }
    let Some(item) = ampere_policy(table, "connector_sum")? else {
        return Ok(Vec::new());
    };
    let channels = table.summed_channels(item.channel_index)?;
    let names = channels.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    let rail = item.channel_rail;
    ada_policy_fields(
        image,
        parser,
        table,
        &[PolicyRow::from(item)],
        ("connector_sum_power_max_w", "connector_sum_power_rated_w"),
        ("Connector power sum ceiling", "Connector power sum limit (rated)"),
        AdaPolicyOptions {
            group: "connector-sum-power",
            evidence: ampere_connector_sum_evidence(),
            reasons: (
                format!(
                    "experimental: ceiling of the power policy on the sum of the external 12 V connector channels (power channels {names}); SET and enforcement untested; stored value, not a hardware-safe connector rating"
                ),
                format!(
                    "experimental: rated power limit of the sum of the external 12 V connector channels (power channels {names}); with the per-connector and slot limits it may cap the board power below a raised TGP; not hardware-tested; stored value, not a hardware-safe connector rating"
                ),
            ),
            upper_raw: 0x7FFF_FFFF,
            blocked: None,
            raised_risk: None,
            extras: vec![
                ("summed_channels".to_string(), json!(channels)),
                ("channel_rail".to_string(), json!(rail)),
            ],
        },
    )
}

/// 12 V board input current limits and policy 7 linked limit (`input_current_*`).
pub fn input_current(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    match parser {
        RomBackend::Table(table) => {
            let items: Vec<PolicyRow> = if ada(parser) {
                let Some(i0) = table.ada_policy("input_current_0")? else {
                    return Ok(Vec::new());
                };
                let Some(i1) = table.ada_policy("input_current_1")? else {
                    return Ok(Vec::new());
                };
                vec![PolicyRow::from(i0), PolicyRow::from(i1)]
            } else {
                let found = table.ampere_policies("input_current")?;
                if found.is_empty() {
                    return Ok(Vec::new());
                }
                found.into_iter().map(PolicyRow::from).collect()
            };
            let is_ada_fam = ada(parser);
            let reasons = if is_ada_fam {
                (
                    format!(
                        "opt-in: client ceiling of both 12 V input-current hardware thresholds (written together); {ADA_INPUT_CURRENT_TESTED}; stored value, not a hardware-safe current rating"
                    ),
                    "experimental, opt-in: rated 12 V input-current hardware threshold, thresholds 0 and 1 written together; identified by a channel byte-identical to the GB20x 12 V input channel; no Ada GET of these rows; not hardware-tested; stored value, not a hardware-safe current rating".to_string(),
                )
            } else {
                (
                    "experimental, opt-in: client ceiling of both 12 V input-current hardware thresholds (written together); SET and enforcement untested; stored value, not a hardware-safe current rating".to_string(),
                    "experimental, opt-in: rated 12 V input-current hardware threshold (every row on the rail 0xe0 channel written together); identified by its channel rail only; no Ampere reading; not hardware-tested; stored value, not a hardware-safe current rating".to_string(),
                )
            };
            ada_policy_fields(
                image,
                parser,
                table,
                &items,
                ("input_current_max_ma", "input_current_rated_ma"),
                ("12 V input current threshold ceiling", "12 V input current threshold (rated)"),
                AdaPolicyOptions {
                    group: "input-current-12v",
                    evidence: if is_ada_fam {
                        ada_input_evidence()
                    } else {
                        ampere_input_evidence()
                    },
                    reasons,
                    upper_raw: 0x7FFF_FFFF,
                    blocked: None,
                    raised_risk: Some(
                        "a higher limit lets more current through the 16-pin cable and connector than their rating, which is your call",
                    ),
                    extras: vec![("opt_in".to_string(), json!(true))],
                },
            )
        }
        RomBackend::Blackwell(bw) => {
            let item = bw.input_current_policy()?;
            let known = item.association_recognized;
            let raw_bounds = json!({
                "minimum": item.minimum_raw,
                "rated": item.default_raw,
                "maximum": item.maximum_raw,
                "units": item.units,
            });
            if !known {
                let mapped = item.row_type == 11 && REVIEWED_GB20X_IDS.contains(&bw.legacy.device);
                return Ok(vec![field(
                    "input_policy_9_max_raw",
                    "Input-policy row9 maximum (units unknown)",
                    "unknown",
                )
                .current_i64(i64::from(item.maximum_raw))
                .bounds_values(None, None)
                .editable(false)
                .evidence(vec![ocp_evidence()])
                .writable_status("unknown")
                .value_semantics("unknown")
                .extra(
                    "policy_types",
                    json!({
                        "vbios": item.row_type,
                        "rm": mapped.then_some(30),
                        "api": mapped.then_some(25),
                    }),
                )
                .extra("raw_bounds", raw_bounds)
                .reason("row9 is not output OCP; class8 union and units are unknown")
                .build()]);
            }
            let profiles = bw.power_profiles()?;
            let matching = bw.matching_power_profiles()?;
            let top = if !profiles.is_empty() && matching.is_empty() {
                bw.top_power_profile()
            } else {
                None
            };
            if !profiles.is_empty() && matching.is_empty() && top.is_none() {
                return Err(VbiosError::format(
                    "no complete override profile matches the base policy",
                ));
            }
            let levels = sense_level_profiles(parser);
            let level_indices: BTreeSet<usize> = levels.iter().map(|p| p.index).collect();
            let others: Vec<_> = profiles
                .iter()
                .filter(|p| !level_indices.contains(&p.index))
                .cloned()
                .collect();

            let editable = can_edit(image, parser);
            let mut maximum = item.maximum_raw;
            let mut rated = item.default_raw;
            let mut maximum_lower = item.default_raw;
            let mut maximum_upper: u32 = 0x7FFF_FFFF;
            let mut rated_lower = item.minimum_raw;
            let mut rated_upper = maximum;
            let mut extra: Vec<(String, Value)> = Vec::new();
            let mut note = String::new();

            if let Some(ref top_prof) = top {
                maximum = top_prof.values[&(9, PowerProfileField::Maximum)];
                rated = top_prof.values[&(9, PowerProfileField::Default)];
                rated_upper = maximum.min(item.default_raw);
                maximum_upper = item.maximum_raw;
                let mut ml = vec![rated];
                ml.extend(top_profile_bounds(
                    &profiles,
                    top_prof,
                    &[9],
                    PowerProfileField::Maximum,
                ));
                maximum_lower = ml.into_iter().max().unwrap();
                let mut rl = vec![rated_lower];
                rl.extend(top_profile_bounds(&others, top_prof, &[9], PowerProfileField::Default));
                rated_lower = rl.into_iter().max().unwrap();
                extra.push(("bound_profile".to_string(), json!(top_prof.index)));
                extra.push((
                    "base_values".to_string(),
                    json!({
                        "input_current_max_ma": item.maximum_raw,
                        "input_current_rated_ma": item.default_raw,
                    }),
                ));
                let base_str = if item.maximum_raw == item.default_raw {
                    format!("{} mA", item.maximum_raw)
                } else {
                    format!("{}/{} mA (rated/maximum)", item.default_raw, item.maximum_raw)
                };
                note = top_profile_note(top_prof, &base_str);
            }

            let structural: Vec<Value> = if REVIEWED_GB20X_IDS.contains(&bw.legacy.device) {
                Vec::new()
            } else {
                let fmt_suffix = if item.linked_limit_recognized {
                    " and linked row7"
                } else {
                    ""
                };
                let obs_suffix = if item.linked_limit_recognized {
                    "; row 7 equals the reviewed linked-limit shape"
                } else {
                    ""
                };
                vec![extend_json_object(
                    structural_row_evidence(),
                    json!({
                        "format": format!("GB20x row9 type11{fmt_suffix}"),
                        "observation": format!("row 9 equals a GET-reviewed template (non-Max-Q, or Max-Q with monitor 2){obs_suffix}"),
                    }),
                )]
            };

            let mut evidence = structural.clone();
            evidence.push(extend_json_object(
                input_current_evidence(),
                json!({ "immutable_row_sha256": item.immutable_row_sha256 }),
            ));
            evidence.push(extend_json_object(
                third_party_evidence(),
                json!({
                    "observation": "RM PWR_POLICIES INFO entry 9: type 0x1e, channel 9, limitUnit 1 (mA), 1/80000/80000 on a Matrix; STATUS channel 9 read 46008 mA at 555 W board power",
                }),
            ));

            let connector = bw
                .power_channel(usize::from(item.monitor_index))
                .is_ok_and(|ch| ch == CONNECTOR_INPUT_CHANNEL.as_slice());
            let reads = if connector {
                format!(
                    "; on this image the policy reads the auxiliary power connector input (power channel {}, rail 0xda), not the whole 12 V input, so it limits the current through the connector alone, without the slot",
                    item.monitor_index
                )
            } else {
                String::new()
            };

            let collect_offsets = |field_kind: PowerProfileField, base_off: usize| -> Vec<usize> {
                if let Some(ref top_prof) = top {
                    top_profile_offsets(top_prof, &[9], field_kind)
                } else {
                    let mut out = vec![base_off];
                    for p in &matching {
                        for e in &p.entries {
                            if e.policy == 9 && e.field == field_kind {
                                out.push(e.value_offset);
                            }
                        }
                    }
                    out
                }
            };

            let level = if !levels.is_empty() {
                let raw_note = sense_level_note(parser, "both row 9 entries", 9);
                let trimmed = raw_note.strip_suffix("; ").unwrap_or(&raw_note);
                format!("; {trimmed}")
            } else {
                String::new()
            };

            let bound_evidence = if top.is_some() {
                let mut ev = vec![crate::editor::registry::power_current::evidence::top_profile_evidence()];
                ev.extend(evidence);
                ev
            } else {
                evidence
            };

            let max_exp = if top.is_some() {
                Some(true)
            } else {
                experimental_flag(parser, "input_current_max_ma")
            };
            let rated_exp = if top.is_some() {
                Some(true)
            } else {
                experimental_flag(parser, "input_current_rated_ma")
            };
            let tested = format!("; {INPUT_CURRENT_TESTED}");

            let policy_types = json!({
                "vbios": item.row_type,
                "rm": item.rm_policy_type,
                "api": item.api_policy_type,
            });
            let monitor = json!({
                "index": item.monitor_index,
                "class": item.monitor_class,
            });

            let max_reason = if max_exp.is_some() {
                format!(
                    "experimental: {note}client ceiling of the 12 V input-current policy{reads}; SET and enforcement untested; stored value, not a hardware-safe current rating"
                )
            } else {
                format!(
                    "client ceiling of the 12 V input-current policy{reads}{tested}; stored value, not a hardware-safe current rating"
                )
            };
            let rated_reason = if rated_exp.is_some() {
                format!(
                    "experimental: {note}rated limit applied without a client request{reads}{level}; enforcement not hardware-tested; stored value, not a hardware-safe current rating"
                )
            } else {
                format!(
                    "rated limit applied without a client request{reads}{level}{tested}; stored value, not a hardware-safe current rating"
                )
            };

            let mut rated_followers: Vec<usize> = level_entries(&levels, &[9], PowerProfileField::Default)
                .into_iter()
                .map(|e| e.value_offset)
                .collect();
            rated_followers.extend(
                level_entries(&levels, &[9], PowerProfileField::Maximum)
                    .into_iter()
                    .map(|e| e.value_offset),
            );

            let mut rated_builder = field("input_current_rated_ma", "12 V input current limit (rated)", "mA")
                .current_i64(i64::from(rated))
                .bounds_i64(i64::from(rated_lower), i64::from(rated_upper))
                .editable(editable)
                .evidence(bound_evidence.clone())
                .offsets(collect_offsets(PowerProfileField::Default, item.default_offset))
                .encoding(Encoding::U32)
                .scale_i64(1)
                .stored_units("mA")
                .value_semantics("stored-policy-rated-default")
                .followers(rated_followers)
                .reason(rated_reason)
                .experimental_opt(rated_exp)
                .ordering_group("input-current-12v", json_i64(0), json_i64(0x7FFF_FFFF))
                .extra("policy_indices", json!([9]))
                .extra("policy_types", policy_types.clone())
                .extra("monitor", monitor.clone())
                .extra("raw_bounds", raw_bounds.clone())
                .extras(extra.clone());
            if !levels.is_empty() {
                let ids: Vec<usize> = levels.iter().map(|p| p.index).collect();
                rated_builder = rated_builder.extra("sense_level_profiles", json!(ids));
            }

            let mut result = vec![
                field("input_current_max_ma", "12 V input current ceiling", "mA")
                    .current_i64(i64::from(maximum))
                    .bounds_i64(i64::from(maximum_lower), i64::from(maximum_upper))
                    .editable(editable)
                    .evidence(bound_evidence)
                    .offsets(collect_offsets(PowerProfileField::Maximum, item.maximum_offset))
                    .encoding(Encoding::U32)
                    .scale_i64(1)
                    .stored_units("mA")
                    .value_semantics("stored-policy-maximum")
                    .reason(max_reason)
                    .experimental_opt(max_exp)
                    .ordering_group("input-current-12v", json_i64(0), json_i64(0x7FFF_FFFF))
                    .extra("policy_indices", json!([9]))
                    .extra("policy_types", policy_types)
                    .extra("monitor", monitor)
                    .extra("raw_bounds", raw_bounds)
                    .extras(extra)
                    .build(),
                rated_builder.build(),
            ];

            if item.linked_limit_recognized {
                let mut linked_ev = structural;
                linked_ev.push(extend_json_object(
                    input_current_evidence(),
                    json!({
                        "linked_row_sha256": item.linked_limit_row_sha256,
                        "observation": "row7 byte33 = 9; GET INFO7+364 = 9 and CONTROL7+1116 = policy9 current; equal to the row9 limit on all seven reviewed sources",
                    }),
                ));
                linked_ev.push(extend_json_object(
                    third_party_evidence(),
                    json!({
                        "observation": "an XOC image raised this value 80000 -> 160000 while setting row9 to 5001000",
                    }),
                ));
                result.push(
                    field(
                        "input_current_policy7_limit_ma",
                        "Policy 7 limit linked to the 12 V input policy",
                        "mA",
                    )
                    .current_opt_i64(item.linked_limit_raw.map(i64::from))
                    .bounds_i64(1, 0x7FFF_FFFF)
                    .editable(editable)
                    .evidence(linked_ev)
                    .offsets(vec![item.linked_limit_offset])
                    .encoding(Encoding::U32)
                    .scale_i64(1)
                    .stored_units("mA")
                    .experimental(true)
                    .extra("policy_indices", json!([7]))
                    .value_semantics("stored-linked-policy-limit")
                    .extra("references_policy", json!(9))
                    .extra("vbios_policy_index", json!(7))
                    .reason("experimental: policy7 limit linked to the 12 V input policy; it may cap the input current; not hardware-tested; stored value, not a hardware-safe current rating")
                    .build(),
                );
            }
            Ok(result)
        }
    }
}

fn connector_currents(image: &BiosImage, parser: &RomBackend, table: &TableRom) -> VbiosResult<Vec<FieldBinding>> {
    let power = table.ampere_policies("connector_power")?;
    let current = table.ampere_policies("connector_current")?;
    let blob = table.blob();
    let is_tu = turing(parser);
    let mut result = Vec::new();
    for (idx, item) in power.iter().enumerate() {
        let number = idx + 1;
        let ch_index = item.channel_index;
        let rows: Vec<&AmperePolicy> = current.iter().filter(|c| c.channel_index == ch_index).collect();
        let threshold = (rows.len() == 1).then(|| blob[rows[0].offset + 14]);
        let power_count = power.iter().filter(|p| p.channel_index == ch_index).count();
        if !matches!(threshold, Some(1 | 2)) || power_count != 1 {
            continue;
        }
        let threshold = threshold.unwrap();
        let untested = if is_tu {
            TURING_UNTESTED
        } else {
            "no Ampere reading; not hardware-tested"
        };
        let rail = item.channel_rail;
        let max_key = format!("connector_{number}_current_threshold_max_ma");
        let rated_key = format!("connector_{number}_current_threshold_rated_ma");
        let max_label = format!("Connector channel {number} current threshold ceiling");
        let rated_label = format!("Connector channel {number} current threshold (rated)");
        let group = format!("connector-{number}-current");
        let evidence = if is_tu {
            turing_connector_current_evidence()
        } else {
            ampere_connector_current_evidence()
        };
        let policy_rows: Vec<PolicyRow> = rows.into_iter().cloned().map(PolicyRow::from).collect();
        result.extend(ada_policy_fields(
            image,
            parser,
            table,
            &policy_rows,
            (&max_key, &rated_key),
            (&max_label, &rated_label),
            AdaPolicyOptions {
                group: &group,
                evidence,
                reasons: (
                    format!(
                        "experimental, opt-in: ceiling of the current hardware threshold of external 12 V connector channel {number} (rail {rail:#04x}); SET untested; {untested}; stored value, not a hardware-safe connector rating"
                    ),
                    format!(
                        "experimental, opt-in: current hardware threshold (index {threshold}) of external 12 V connector channel {number} (rail {rail:#04x}), identified by its channel and threshold index; raising it removes connector overcurrent protection; {untested}; stored value, not a hardware-safe connector rating"
                    ),
                ),
                upper_raw: 0x7FFF_FFFF,
                blocked: None,
                raised_risk: None,
                extras: vec![
                    ("opt_in".to_string(), json!(true)),
                    ("connector".to_string(), json!(number)),
                    ("channel_rail".to_string(), json!(rail)),
                    ("threshold_index".to_string(), json!(threshold)),
                ],
            },
        )?);
    }
    Ok(result)
}

/// Slot/connector current hardware thresholds and NVVDD power threshold (`*_threshold_*`).
pub fn power_thresholds(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let RomBackend::Table(table) = parser else {
        return Ok(Vec::new());
    };
    if ampere(parser) || turing(parser) {
        let is_tu = turing(parser);
        let slot = ampere_policy(table, "slot_current")?;
        let nvvdd = if ampere(parser) {
            ampere_nvvdd_power_threshold(image, parser, table)?
        } else {
            Vec::new()
        };
        let mut result = Vec::new();
        if let Some(slot_item) = slot {
            let max_tail = if is_tu {
                format!("{TURING_UNTESTED}; ")
            } else {
                String::new()
            };
            let rated_mid = if is_tu {
                format!("; {TURING_UNTESTED}")
            } else {
                ", no Ampere reading; not hardware-tested".to_string()
            };
            result.extend(ada_policy_fields(
                image,
                parser,
                table,
                &[PolicyRow::from(slot_item)],
                ("slot_current_threshold_max_ma", "slot_current_threshold_rated_ma"),
                ("PCIe slot current threshold ceiling", "PCIe slot current threshold (rated)"),
                AdaPolicyOptions {
                    group: "slot-current",
                    evidence: if is_tu {
                        turing_slot_current_evidence()
                    } else {
                        ampere_slot_current_evidence()
                    },
                    reasons: (
                        format!(
                            "experimental, opt-in: ceiling of the slot current hardware threshold; SET untested; {max_tail}stored value, not a hardware-safe slot rating"
                        ),
                        format!(
                            "experimental, opt-in: slot 12 V current hardware threshold; enforced from boot on the RTX 2000 Ada{rated_mid}; raising it exceeds the PCIe CEM slot rating on a slot-powered board"
                        ),
                    ),
                    upper_raw: 0x7FFF_FFFF,
                    blocked: None,
                    raised_risk: None,
                    extras: vec![("opt_in".to_string(), json!(true))],
                },
            )?);
        }
        result.extend(connector_currents(image, parser, table)?);
        result.extend(nvvdd);
        return Ok(result);
    }
    if !ada(parser) {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    if let Some(slot) = table.ada_policy("slot_current")? {
        result.extend(ada_policy_fields(
            image,
            parser,
            table,
            &[PolicyRow::from(slot)],
            ("slot_current_threshold_max_ma", "slot_current_threshold_rated_ma"),
            ("PCIe slot current threshold ceiling", "PCIe slot current threshold (rated)"),
            AdaPolicyOptions {
                group: "slot-current",
                evidence: vec![
                    extend_json_object(
                        ada_runtime_evidence(),
                        json!({
                            "format": "Ada power row class 5 (hardware threshold) mA on channel 4",
                            "observation": "policy 8: API type 4, limit unit 1 (mA), monitor 4 (class 8, rail 255), 1000/8250/8250, CONTROL current 8250",
                        }),
                    ),
                    extend_json_object(
                        ada_structural_evidence(),
                        json!({
                            "format": "Ada power row shape 85465d66 on the slot channel",
                            "observation": "8.25 A (about 99 W at 12 V) on the two images with this row",
                        }),
                    ),
                ],
                reasons: (
                    "experimental, opt-in: ceiling of the slot current hardware threshold; SET untested; stored value, not a hardware-safe slot rating".to_string(),
                    "experimental, opt-in: slot 12 V current hardware threshold enforced from boot on the RTX 2000 Ada (saved GET current = rated); not hardware-tested; raising it exceeds the PCIe CEM slot rating on a slot-powered board".to_string(),
                ),
                upper_raw: 0x7FFF_FFFF,
                blocked: None,
                raised_risk: None,
                extras: vec![("opt_in".to_string(), json!(true))],
            },
        )?);
    }
    if let Some(nvvdd) = table.ada_policy("nvvdd_power")? {
        result.extend(ada_policy_fields(
            image,
            parser,
            table,
            &[PolicyRow::from(nvvdd)],
            ("nvvdd_power_threshold_max_w", "nvvdd_power_threshold_rated_w"),
            ("NVVDD output power threshold ceiling", "NVVDD output power threshold (rated)"),
            AdaPolicyOptions {
                group: "nvvdd-power-threshold",
                evidence: vec![
                    extend_json_object(
                        ada_runtime_evidence(),
                        json!({
                            "format": "Ada power row class 5 (hardware threshold) mW on channel 18",
                            "observation": "policy 16: API type 4, limit unit 0 (mW), monitor 18 (class 6, rail 1), 10000/125983/125983, CONTROL current 125983",
                        }),
                    ),
                    extend_json_object(
                        ada_structural_evidence(),
                        json!({
                            "format": "Ada power row shapes 9d19198c/f9720229 on the NVVDD output power channel 18 (rail 1)",
                            "observation": "rated value above the rated TGP on every Ada image (122-700 W rated, maxima up to 900 W; the RTX 4050 Laptop GPU 122 W row is below its 140 W TGP ceiling); the RTX 4060 has a second class-5 mW row on channel 18 (parameter byte 0 = 4, 100 W) and keeps both values read-only",
                        }),
                    ),
                ],
                reasons: (
                    "experimental, opt-in: ceiling of the NVVDD output power hardware threshold; SET untested; stored value, not a hardware-safe rating".to_string(),
                    "experimental, opt-in: NVVDD output power hardware threshold enforced from boot on the RTX 2000 Ada (saved GET current = rated); not hardware-tested; stored value, not a hardware-safe rating".to_string(),
                ),
                upper_raw: 0x7FFF_FFFF,
                blocked: None,
                raised_risk: None,
                extras: vec![("opt_in".to_string(), json!(true))],
            },
        )?);
    }
    Ok(result)
}
