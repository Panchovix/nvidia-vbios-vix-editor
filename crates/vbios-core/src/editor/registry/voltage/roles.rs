//! `voltage`, `equation_roles`, `rel_floor`, and `rel_clamps` resolvers.

use crate::editor::registry::common::{
    ada, ampere, can_edit, experimental_flag, family_name, field, is_blackwell, json_f64, json_i64, rail_identity,
    selector_evidence, single_rail, turing, REL_FLOOR_SEMANTICS,
};
use crate::editor::registry::voltage::constants::{
    ada_equation_reason, ada_rel_floor_evidence, ada_voltage_evidence, ampere_voltage_evidence, attach_hook_selector,
    collect_role_records, follow_ov_reason, follow_ov_roles, py_min_int_f64, rel_floor_evidence, rel_floor_hardware,
    rel_floor_mv, single_rail_evidence, stock_vmin, turing_voltage_evidence, vmin_slot_reason, ADA_REL_FLOOR_REASON,
    ADA_REL_TESTED, MAX_UV_MV, REL_FLOOR_REASON,
};
use crate::editor::types::{Encoding, FieldBinding};
use crate::errors::VbiosResult;
use crate::rom::image::{BiosImage, RomBackend};
use crate::rom::tables::SOURCE;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Rail REL ceiling aliases (`nvvdd_rel_max_mv`, `msvdd_rel_max_mv`).
pub(super) fn voltage(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let follow = collect_role_records(parser)
        .and_then(|records| follow_ov_roles(parser, &records))
        .unwrap_or_default();

    let mut result = Vec::new();
    match parser {
        RomBackend::Blackwell(bw) => {
            for rail in bw.rail_limits()? {
                let label = &rail.rail_name_inferred;
                let key = format!("{}_rel_max_mv", label.to_ascii_lowercase());
                let offsets = vec![rail.maximum_offset];
                let known_kind = matches!(rail.equation_type, 1 | 7);
                let in_follow = follow.contains(&(label.clone(), "REL".to_string()));
                let reason = if in_follow {
                    follow_ov_reason(&follow).to_string()
                } else {
                    "float32 exact encoding required; runtime voltage may follow unchanged temperature curve"
                        .to_string()
                };
                let mut evidence = vec![json!({
                    "kind": "reviewed-voltage-output-equation",
                    "source": SOURCE,
                    "format": "GB20x rail v30/object 14",
                })];
                if single_rail(parser) {
                    evidence.push(single_rail_evidence());
                }
                let editable = can_edit(image, parser) && known_kind && !in_follow;
                result.push(
                    field(&key, format!("{label} REL equation ceiling"), "mV")
                        .current_f64(rail.output_maximum_uv / 1000.0)
                        .bounds_f64(rail.output_minimum_uv / 1000.0, MAX_UV_MV)
                        .editable(editable)
                        .evidence(evidence)
                        .offsets(offsets)
                        .encoding(Encoding::F32)
                        .scale_i64(1000)
                        .stored_units("uV")
                        .writable_status_opt(if known_kind { None } else { Some("unknown") })
                        .extra("equation_coefficients", Value::Null)
                        .extra("thermal_derating_preserved", json!(true))
                        .value_semantics("stored-equation-output-ceiling")
                        .alias_of(format!("{}_rel_equation_max_mv", label.to_ascii_lowercase()))
                        .extra("ui_visible", json!(false))
                        .extra(
                            "runtime_offset",
                            json!({
                                "units": "uV",
                                "type": "int32",
                                "signed": true,
                                "current": Value::Null,
                                "writable": "unknown",
                            }),
                        )
                        .reason(reason)
                        .build(),
                );
            }
        }
        RomBackend::Table(table) => {
            for rail in table.rail_limits()? {
                let label = &rail.rail_name_inferred;
                let key = format!("{}_rel_max_mv", label.to_ascii_lowercase());
                let offsets = table.copy_offsets(rail.maximum_offset, 4)?;
                let known_kind = rail.editable_ceiling;
                let in_follow = follow.contains(&(label.clone(), "REL".to_string()));
                let flags = if known_kind {
                    experimental_flag(parser, &key)
                } else {
                    None
                };
                let reason = if in_follow {
                    follow_ov_reason(&follow).to_string()
                } else if !known_kind {
                    format!("read-only: {}", ada_equation_reason(Some(rail.equation_kind.as_str())))
                } else if flags.is_some() {
                    "experimental: float32 exact encoding required; not hardware-tested on this board; runtime voltage may follow unchanged temperature curve".to_string()
                } else {
                    format!(
                        "float32 exact encoding required; {ADA_REL_TESTED}; runtime voltage may follow unchanged temperature curve"
                    )
                };
                let fmt = if ada(parser) {
                    "Ada single logic rail v20, VFE quadratic temperature equation"
                } else if turing(parser) {
                    "Turing rail 1x (one 14-byte row), VFE quadratic voltage equation"
                } else {
                    "Ampere rails v20 (17-byte rows), VFE quadratic voltage equation"
                };
                let mut evidence = vec![json!({
                    "kind": "reviewed-voltage-output-equation",
                    "source": SOURCE,
                    "format": fmt,
                })];
                if ada(parser) {
                    evidence.push(ada_voltage_evidence());
                }
                if ampere(parser) {
                    evidence.push(ampere_voltage_evidence());
                }
                if turing(parser) {
                    evidence.push(turing_voltage_evidence());
                }
                let editable = can_edit(image, parser) && known_kind && !in_follow;
                result.push(
                    field(&key, format!("{label} REL equation ceiling"), "mV")
                        .current_f64(rail.output_maximum_uv / 1000.0)
                        .bounds_f64(rail.output_minimum_uv / 1000.0, MAX_UV_MV)
                        .editable(editable)
                        .evidence(evidence)
                        .offsets(offsets)
                        .encoding(Encoding::F32)
                        .scale_i64(1000)
                        .stored_units("uV")
                        .writable_status_opt(if known_kind { None } else { Some("unsupported") })
                        .extra("equation_coefficients", json!(rail.equation_coefficients))
                        .extra("thermal_derating_preserved", json!(rail.thermal_derating_preserved))
                        .value_semantics("stored-equation-output-ceiling")
                        .alias_of(format!("{}_rel_equation_max_mv", label.to_ascii_lowercase()))
                        .extra("ui_visible", json!(false))
                        .extra(
                            "runtime_offset",
                            json!({
                                "units": "uV",
                                "type": "int32",
                                "signed": true,
                                "current": Value::Null,
                                "writable": "unknown",
                            }),
                        )
                        .reason(reason)
                        .experimental_opt(flags)
                        .build(),
                );
            }
        }
    }
    Ok(result)
}

fn rel_clamp_group(
    parser: &RomBackend,
    rail_id: &str,
    output_minimum_uv: f64,
    top: Value,
    lowest: Option<Value>,
) -> (String, Value, Value) {
    let family = family_name(parser).unwrap_or("gb20x");
    let lo = lowest.unwrap_or_else(|| py_min_int_f64(rel_floor_mv(family), output_minimum_uv / 1000.0));
    (format!("{}-rel-clamp", rail_id.to_ascii_lowercase()), lo, top)
}

#[allow(clippy::too_many_arguments)]
fn rel_floor(
    parser: &RomBackend,
    item: &super::constants::RoleRecord,
    records: &[super::constants::RoleRecord],
    ceiling: bool,
    follow: &BTreeSet<(String, String)>,
    base_evidence: &[Value],
) -> VbiosResult<FieldBinding> {
    let rail = &item.logical_rail_id;
    let is_table = matches!(parser, RomBackend::Table(_));
    let ov = records
        .iter()
        .find(|r| r.logical_rail_id == *rail && r.role == "OV")
        .expect("NVVDD/MSVDD rail always defines an OV role");
    let known = item.output_minimum_uv.is_some() && item.output_unit_code == Some(2);
    let current = if known {
        item.output_minimum_uv.map(|v| v / 1000.0)
    } else {
        None
    };

    let mut reason: Option<String> = if item.absent || !item.layout_recognized {
        let detail = if item.absent {
            "selector denotes absence"
        } else if is_table {
            ada_equation_reason(item.equation_kind.as_deref())
        } else {
            item.diagnostic.as_deref().unwrap_or("unrecognized REL equation")
        };
        Some(format!("read-only: {detail}"))
    } else if item.selector_raw == ov.selector_raw {
        if follow.contains(&(rail.clone(), "REL".to_string())) {
            Some(follow_ov_reason(follow).to_string())
        } else {
            Some("read-only: REL selects the OV equation of this rail".to_string())
        }
    } else if is_table && !item.editable_ceiling.unwrap_or(false) {
        if item.equation_kind.as_deref() == Some("constant") {
            Some("read-only: the REL equation is a constant: set its value with nvvdd_rel_fixed_mv".to_string())
        } else {
            Some(format!(
                "read-only: {}",
                ada_equation_reason(item.equation_kind.as_deref())
            ))
        }
    } else if !ov.layout_recognized {
        Some(
            "read-only: the OV equation is absent or not a recognized voltage equation, so it gives no upper bound"
                .to_string(),
        )
    } else {
        None
    };

    let editable = ceiling && reason.is_none();
    let top = if editable {
        Some((ov.output_minimum_uv.unwrap() / 1000.0).max(current.unwrap()))
    } else {
        None
    };

    let family = family_name(parser).unwrap_or("gb20x");
    let offered = rel_floor_mv(family);
    let (stock, note) = if editable {
        stock_vmin(parser, rail, "floor")
    } else {
        (None, None)
    };
    let raised = stock.is_some_and(|s| s / 1000.0 > offered as f64);
    let lowest_val: Option<Value> = if editable {
        if raised {
            Some(json_f64((stock.unwrap() / 1000.0).min(current.unwrap())))
        } else {
            Some(py_min_int_f64(offered, current.unwrap()))
        }
    } else {
        None
    };
    let upper_val: Option<Value> = if editable {
        Some(json_f64((item.output_maximum_uv.unwrap() / 1000.0).min(top.unwrap())))
    } else {
        None
    };

    let offsets = if editable {
        let at = item.equation_offset.unwrap() + 3;
        match parser {
            RomBackend::Blackwell(_) => vec![at],
            RomBackend::Table(table) => table.copy_offsets(at, 4)?,
        }
    } else {
        Vec::new()
    };

    if reason.is_none() {
        reason = Some(if is_table {
            if raised {
                format!("{ADA_REL_FLOOR_REASON}; {}", note.unwrap())
            } else {
                ADA_REL_FLOOR_REASON.to_string()
            }
        } else {
            REL_FLOOR_REASON.to_string()
        });
    }

    let mut evidence: Vec<Value> = base_evidence.to_vec();
    if is_table {
        evidence.push(ada_rel_floor_evidence());
    } else {
        evidence.push(rel_floor_evidence());
        evidence.push(rel_floor_hardware());
    }

    let mut selector = json!({
        "raw": item.selector_raw,
        "width_bits": item.selector_width_bits,
        "offset": item.selector_offset,
        "absent": item.absent,
    });
    attach_hook_selector(&mut selector, item.runtime_hook);

    let key = format!("{}_rel_equation_min_mv", rail.to_ascii_lowercase());
    let group = if editable {
        Some(rel_clamp_group(
            parser,
            rail,
            item.output_minimum_uv.unwrap(),
            json_f64(top.unwrap()),
            lowest_val.clone(),
        ))
    } else {
        None
    };

    Ok(field(&key, format!("{rail} REL equation output floor"), "mV")
        .current_opt_f64(current)
        .bounds_values(lowest_val, upper_val)
        .editable(editable)
        .evidence(evidence)
        .offsets(offsets)
        .encoding(if editable { Encoding::F32 } else { Encoding::None })
        .scale_i64(1000)
        .stored_units_opt(known.then(|| "uV".to_string()))
        .writable_status_opt(if editable { None } else { Some("unsupported") })
        .experimental_opt(experimental_flag(parser, &key))
        .value_semantics(REL_FLOOR_SEMANTICS)
        .ordering_group_opt(group)
        .reason_opt(reason)
        .extra(
            "rail_identity",
            rail_identity(parser, rail, Some(item.rail_index), None, false),
        )
        .extra("selector", selector)
        .extra("equation_offset", json!(item.equation_offset))
        .extra("equation_type", json!(item.equation_type))
        .extra("runtime_role_candidate", json!("REL"))
        .build())
}

/// Rail VFE role equations (`*_rel_equation_{max,min}_mv`, `*_alt_equation_max_mv`, `*_ov_equation_max_mv`,
/// `*_vmin_equation_max_mv`, selector indices, and boot voltages).
pub(super) fn equation_roles(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let records = collect_role_records(parser)?;
    let follow = follow_ov_roles(parser, &records)?;
    let is_table = matches!(parser, RomBackend::Table(_));
    let family = family_name(parser).unwrap_or("gb20x");

    let mut result = Vec::new();
    for item in &records {
        let prefix = item.logical_rail_id.to_ascii_lowercase();
        let role_lower = item.role.to_ascii_lowercase();
        let key = format!("{prefix}_{role_lower}_equation_max_mv");
        let identities = rail_identity(parser, &item.logical_rail_id, Some(item.rail_index), None, false);
        let known = item.layout_recognized;
        let mut editable = known && item.editable_ceiling.unwrap_or(false) && can_edit(image, parser);

        let mut evidence = if is_blackwell(parser) {
            vec![selector_evidence()]
        } else if ada(parser) {
            vec![
                json!({
                    "kind": "nvidia-common-prefix-and-reviewed-ada-rel",
                    "source": SOURCE,
                    "format": "Ada rail20/05/1f/01 VFE30/0b/19/32/19",
                }),
                ada_voltage_evidence(),
            ]
        } else if turing(parser) {
            vec![turing_voltage_evidence()]
        } else {
            vec![ampere_voltage_evidence()]
        };
        if single_rail(parser) {
            evidence.push(single_rail_evidence());
        }

        let mut reason = if item.absent {
            "selector denotes absence".to_string()
        } else {
            item.diagnostic.clone().unwrap_or_else(|| {
                "equation clamp only; evaluated voltage and runtime offset remain unknown".to_string()
            })
        };
        let mut flags: Option<bool> = None;
        let mut label = format!("{} {} equation output ceiling", item.logical_rail_id, item.role);
        let role_key = (item.logical_rail_id.clone(), item.role.clone());

        if item.role == "VMIN" {
            label = format!(
                "{} rail INFO VMIN-slot equation ceiling (not the evaluated VMIN)",
                item.logical_rail_id
            );
            editable = false;
            if !item.absent {
                reason = format!("read-only: {}", vmin_slot_reason(family));
            }
        } else if is_table && !item.absent {
            if follow.contains(&role_key) {
                reason = follow_ov_reason(&follow).to_string();
            } else if !item.editable_ceiling.unwrap_or(false) {
                reason = format!("read-only: {}", ada_equation_reason(item.equation_kind.as_deref()));
            } else if editable {
                flags = experimental_flag(parser, &key);
                if flags.is_some() {
                    reason = "experimental: equation clamp only; not hardware-tested on this board; evaluated voltage and runtime offset remain unknown".to_string();
                } else if item.diagnostic.is_none() {
                    reason = format!(
                        "equation clamp only; {ADA_REL_TESTED}; the evaluated voltage of other boards and the runtime offset remain unknown"
                    );
                }
            }
        } else if follow.contains(&role_key) && editable {
            editable = false;
            reason = follow_ov_reason(&follow).to_string();
        }

        let shared: Vec<Value> = records
            .iter()
            .filter(|other| item.equation_offset.is_some() && other.equation_offset == item.equation_offset)
            .map(|other| {
                json!({
                    "logical_rail_id": other.logical_rail_id,
                    "role": other.role,
                    "selector_index": other.selector_raw,
                })
            })
            .collect();

        let status = if editable {
            "verified"
        } else if item.absent || known {
            "unsupported"
        } else {
            "unknown"
        };

        let value_known = item.output_minimum_uv.is_some() && item.output_unit_code == Some(2);
        let current = if value_known {
            item.output_maximum_uv.map(|v| v / 1000.0)
        } else {
            None
        };
        let offsets = if editable {
            match parser {
                RomBackend::Blackwell(_) => vec![item.maximum_offset.unwrap()],
                RomBackend::Table(table) => table.copy_offsets(item.maximum_offset.unwrap(), 4)?,
            }
        } else {
            Vec::new()
        };

        let mut selector = json!({
            "raw": item.selector_raw,
            "width_bits": item.selector_width_bits,
            "offset": item.selector_offset,
            "absent": item.absent,
        });
        attach_hook_selector(&mut selector, item.runtime_hook);

        let clamp = (is_blackwell(parser) || ada(parser)) && item.role == "REL";
        let runtime_role_candidate = match item.role.as_str() {
            "ALT" => "VOP",
            "VMIN" => "VMIN (rail INFO slot)",
            other => other,
        };
        let group = if clamp && editable {
            Some(rel_clamp_group(
                parser,
                &item.logical_rail_id,
                item.output_minimum_uv.unwrap(),
                json_f64(MAX_UV_MV),
                None,
            ))
        } else {
            None
        };

        let mut builder = field(&key, label, "mV")
            .current_opt_f64(current)
            .bounds_opt_f64(
                if value_known {
                    item.output_minimum_uv.map(|v| v / 1000.0)
                } else {
                    None
                },
                known.then_some(MAX_UV_MV),
            )
            .editable(editable)
            .evidence(evidence.clone())
            .offsets(offsets)
            .encoding(if known { Encoding::F32 } else { Encoding::None })
            .scale_i64(1000)
            .stored_units_opt(value_known.then(|| "uV".to_string()))
            .writable_status(status)
            .value_semantics("stored-equation-output-ceiling")
            .ordering_group_opt(group)
            .reason(reason)
            .extra("rail_identity", identities.clone())
            .extra("selector", selector.clone())
            .extra("shared_references", Value::Array(shared))
            .extra("equation_offset", json!(item.equation_offset))
            .extra("equation_type", json!(item.equation_type))
            .extra("output_flags", json!(item.output_flags))
            .extra(
                "unchanged_output_minimum_uv",
                if value_known {
                    item.output_minimum_uv.map(json_f64).unwrap_or(Value::Null)
                } else {
                    Value::Null
                },
            )
            .extra("runtime_role_candidate", json!(runtime_role_candidate))
            .extra(
                "runtime_offset",
                json!({
                    "units": "uV",
                    "type": "int32",
                    "signed": true,
                    "current": Value::Null,
                    "writable": "unknown",
                }),
            )
            .experimental_opt(flags);
        if let Some(kind) = &item.equation_kind {
            builder = builder.extra("equation_kind", json!(kind));
        }
        result.push(builder.build());

        if clamp {
            result.push(rel_floor(parser, item, &records, editable, &follow, &evidence)?);
        }

        let sel_encoding = match item.selector_width_bits {
            16 => Encoding::U16,
            8 => Encoding::U8,
            _ => Encoding::None,
        };
        result.push(
            field(
                format!("{prefix}_{role_lower}_selector_index"),
                format!("{} {} selector", item.logical_rail_id, item.role),
                "index",
            )
            .current_value(Some(json_i64(item.selector_raw as i64)))
            .editable(false)
            .evidence(evidence)
            .writable_status("unsupported")
            .encoding(sel_encoding)
            .value_semantics("selector-index")
            .reason("selectors are inspected without edits or runtime evaluation")
            .extra("rail_identity", identities)
            .extra("selector", selector)
            .build(),
        );
    }

    let indices: BTreeSet<usize> = records.iter().map(|r| r.rail_index).collect();
    for index in indices {
        let item = records.iter().find(|r| r.rail_index == index).unwrap();
        let boot_evidence = if is_blackwell(parser) {
            vec![selector_evidence()]
        } else {
            vec![json!({
                "kind": "nvidia-common-prefix",
                "source": SOURCE,
            })]
        };
        result.push(
            field(
                format!("{}_boot_voltage_uv", item.logical_rail_id.to_ascii_lowercase()),
                format!("{} stored boot voltage", item.logical_rail_id),
                "uV",
            )
            .current_i64(i64::from(item.boot_voltage_uv))
            .editable(false)
            .evidence(boot_evidence)
            .writable_status("unsupported")
            .stored_units("uV")
            .encoding(Encoding::U32)
            .value_semantics("stored-boot-voltage")
            .reason("boot/factory values are preserved")
            .extra(
                "rail_identity",
                rail_identity(parser, &item.logical_rail_id, Some(item.rail_index), None, false),
            )
            .build(),
        );
    }

    Ok(result)
}

/// Unregistered reviewed subset of [`equation_roles`] returning GB20x/Ada REL clamp pairs with ordering groups.
pub(super) fn rel_clamps(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if !(is_blackwell(parser) || ada(parser)) {
        return Ok(Vec::new());
    }
    const KEYS: [&str; 4] = [
        "nvvdd_rel_equation_max_mv",
        "nvvdd_rel_equation_min_mv",
        "msvdd_rel_equation_max_mv",
        "msvdd_rel_equation_min_mv",
    ];
    Ok(equation_roles(image, parser)?
        .into_iter()
        .filter(|b| {
            KEYS.contains(&b.descriptor.key.as_str())
                && b.descriptor.ordering_group.as_deref().is_some_and(|g| !g.is_empty())
        })
        .collect())
}
