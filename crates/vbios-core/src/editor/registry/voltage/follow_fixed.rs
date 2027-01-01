//! `rail_follow_ov`, `follow_ov_voltage`, `runtime_voltage_offsets`, and `fixed_voltage` resolvers.

use crate::editor::registry::common::{
    ada, can_edit, experimental_flag, extend_json_object, family_name, field, format_g, json_f64, json_i64, pack_u16,
    rail_identity, selector_evidence, turing, FIXED_SEMANTICS, FOLLOW_OV_SEMANTICS, FOLLOW_OV_VOLTAGE_SEMANTICS,
    RUNTIME_OFFSETS_SEMANTICS, TURING_UNTESTED,
};
use crate::editor::registry::voltage::constants::{
    ada_fixed_evidence, ada_follow_ov_voltage_evidence, ada_voltage_evidence, ampere_fixed_evidence,
    ampere_voltage_evidence, capitalize_family, collect_role_records, follow_ov_evidence, follow_ov_hardware,
    follow_ov_reason, follow_ov_roles, follow_ov_table_evidence, follow_ov_voltage_evidence, follow_ov_voltage_mv,
    legacy_directory_evidence, py_float_str, py_max_int_f64, py_min_int_f64, runtime_offsets_corpus_evidence,
    runtime_offsets_evidence, stock_vmin, turing_fixed_evidence, turing_floor, turing_voltage_evidence,
    vfe_voltage_range_mv, FIXED_GROUP, FOLLOW_OV_HOOKS_REASON, FOLLOW_OV_SWITCH_OFF_REASON, RUNTIME_OFFSETS_TESTED,
};
use crate::editor::types::{CompanionEntry, CompanionWrite, Encoding, FieldBinding};
use crate::errors::VbiosResult;
use crate::rom::blackwell::{RuntimeHooksReport, RuntimeHooksState};
use crate::rom::image::{BiosImage, RomBackend};
use crate::rom::structure::VFE_HOOK_LIMIT_UV;
use crate::rom::tables::{FollowOvResult, TableRom};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

struct FollowTarget {
    index: usize,
    offset: usize,
    dedicated: bool,
    slot: Option<usize>,
    slot_offset: Option<usize>,
}

#[allow(clippy::too_many_arguments)]
fn follow_ov_voltage(
    image: &BiosImage,
    parser: &RomBackend,
    moved_len: usize,
    bw_moved_offsets: Option<&[usize]>,
    bw_ov_selector_offset: Option<usize>,
    state: Option<i64>,
    value: Option<f64>,
    blocked: Option<&str>,
    owned: bool,
    floor: Option<f64>,
) -> VbiosResult<FieldBinding> {
    let is_table = matches!(parser, RomBackend::Table(_));
    let family = family_name(parser).unwrap_or("gb20x");
    let current = value.map(|v| v / 1000.0);
    let (lo_base, hi_base) = follow_ov_voltage_mv(family);
    let (mut lowest_val, highest_val, mut lowest_f64) = match current {
        Some(cur) => (
            py_min_int_f64(lo_base, cur),
            py_max_int_f64(hi_base, cur),
            (lo_base as f64).min(cur),
        ),
        None => (json_i64(lo_base), json_i64(hi_base), lo_base as f64),
    };
    let encoding_bounds = (lowest_val.clone(), highest_val.clone());

    let mut target: Option<FollowTarget> = None;
    let mut reason: Option<String> = if state == Some(1) && value.is_some() && owned {
        match parser {
            RomBackend::Blackwell(bw) => match bw.follow_ov_equation() {
                Ok(Ok(eq)) => {
                    target = Some(FollowTarget {
                        index: eq.index,
                        offset: eq.offset,
                        dedicated: eq.dedicated,
                        slot: eq.slot,
                        slot_offset: eq.slot_offset,
                    });
                    None
                }
                Ok(Err(msg)) => Some(format!("read-only: {msg}")),
                Err(exc) => Some(format!("read-only: {}", exc.message)),
            },
            RomBackend::Table(table) => match table.follow_ov_equation() {
                Ok(FollowOvResult::Equation(eq)) => {
                    target = Some(FollowTarget {
                        index: eq.index,
                        offset: eq.offset,
                        dedicated: eq.dedicated,
                        slot: None,
                        slot_offset: None,
                    });
                    None
                }
                Ok(FollowOvResult::Diagnostic(msg)) => Some(format!("read-only: {msg}")),
                Err(exc) => Some(format!("read-only: {}", exc.message)),
            },
        }
    } else if state == Some(1) {
        Some(
            if value.is_none() {
                "read-only: the OV equation is not a constant voltage equation"
            } else {
                "read-only: the rail table is not the exact legacy-image object 0x21 of a valid legacy directory, so its hashes cannot be repaired"
            }
            .to_string(),
        )
    } else if state == Some(0) && blocked.is_none() {
        Some(FOLLOW_OV_SWITCH_OFF_REASON.to_string())
    } else {
        blocked.map(ToString::to_string)
    };

    if reason.is_none() && turing(parser) {
        match floor {
            None => {
                reason = Some(
                    "read-only: the VMIN equation or its chained equations have no bounded value, so the value cannot be kept above VMIN"
                        .to_string(),
                );
            }
            Some(fl) if current.unwrap() < fl / 1000.0 => {
                reason = Some(format!(
                    "read-only: the stored value is below {} mV, the stored boot voltage or the highest VMIN (VMIN plus what its chained equations add)",
                    format_g(fl / 1000.0)
                ));
            }
            Some(fl) => {
                let fl_mv = fl / 1000.0;
                if fl_mv > lowest_f64 {
                    lowest_f64 = fl_mv;
                    lowest_val = json_f64(fl_mv);
                }
            }
        }
    }

    let (stock, note) = if reason.is_none() {
        stock_vmin(parser, "NVVDD", "value")
    } else {
        (None, None)
    };
    let raised = stock.is_some_and(|s| s / 1000.0 > lowest_f64);
    if raised {
        let v = (stock.unwrap() / 1000.0).min(current.unwrap());
        lowest_val = json_f64(v);
    }

    let editable = reason.is_none() && can_edit(image, parser);
    let slot = if reason.is_some() {
        None
    } else {
        target.as_ref().and_then(|t| (!t.dedicated).then_some(t.slot).flatten())
    };
    let has_alt = moved_len == 2;

    let (offsets, companion): (Vec<usize>, Vec<CompanionEntry>) = if editable {
        let t = target.as_ref().unwrap();
        let at = if slot.is_none() {
            t.offset
        } else {
            t.slot_offset.unwrap()
        };
        let raw_offsets = [at + 3, at + 7, at + 11];
        let offs = match parser {
            RomBackend::Blackwell(_) => raw_offsets.to_vec(),
            RomBackend::Table(table) => {
                let mut out = Vec::new();
                for start in raw_offsets {
                    out.extend(table.copy_offsets(start, 4)?);
                }
                out
            }
        };
        let comp = if let Some(slot_idx) = slot {
            let RomBackend::Blackwell(bw) = parser else {
                unreachable!("only GB20x uses a follow-OV VFE copy slot");
            };
            let e = &bw.blob()[t.offset..t.offset + 25];
            let word = pack_u16(slot_idx as u16);
            let mut writes: Vec<CompanionWrite> = Vec::new();
            writes.push((at, vec![1, e[1], 0xFF]));
            writes.push((at + 15, vec![0, 0, 0, 0, 0, 0, 0, 0, e[23], 0xFF]));
            for &sel_off in bw_moved_offsets.unwrap_or(&[]) {
                writes.push((sel_off, word.clone()));
            }
            if let Some(ov_off) = bw_ov_selector_offset {
                writes.push((ov_off, word));
            }
            vec![(None, writes)]
        } else {
            Vec::new()
        };
        (offs, comp)
    } else {
        (Vec::new(), Vec::new())
    };

    if reason.is_none() {
        let t = target.as_ref().unwrap();
        let where_text = match slot {
            None => format!(
                "the edit writes the minimum, maximum and value of the constant OV equation (equation {}){}",
                t.index,
                if is_table { " in every chain" } else { "" }
            ),
            Some(slot_idx) => format!(
                "the OV equation (equation {}) is shared with other tables or the other rail on this board, so the first edit writes a dedicated constant equation with the value into the first unused VFE slot ({slot_idx}) and points the NVVDD {} and OV selectors at it, and the shared equation stays at {} mV; the GPC curve offset takes the first unused slot too, so change it in a separate edit",
                t.index,
                if has_alt { "REL, ALT" } else { "REL" },
                format_g(value.unwrap() / 1000.0),
            ),
        };
        let (vfe_low, vfe_high) = vfe_voltage_range_mv(family);
        let family_label = if is_table { capitalize_family(family) } else { "GB20x" };
        let turing_clause = if turing(parser) {
            "it stays at or above the stored boot voltage and the highest VMIN (VMIN plus what its chained equations add); "
        } else {
            ""
        };
        let raised_clause = if raised {
            format!("{}; ", note.unwrap())
        } else {
            String::new()
        };
        let untested_clause = if turing(parser) {
            TURING_UNTESTED.to_string()
        } else if is_table {
            format!("not hardware-tested on {family_label}")
        } else {
            "not hardware-tested (the follow-OV switch itself loaded fine on an RTX 5090)".to_string()
        };
        reason = Some(format!(
            "experimental, opt-in: one value for {} while the NVVDD {} OV; {where_text}; above {} mV is beyond the {family_label} VFE voltage variable range ({}-{} mV), so the VF curve might not use it; {turing_clause}{raised_clause}board power and current limits still apply; more voltage means more heat, power and wear; {untested_clause}; removing the override brings the card back",
            if has_alt { "REL = ALT = OV" } else { "REL = OV" },
            if has_alt {
                "REL and ALT selectors follow"
            } else {
                "REL selector follows"
            },
            format_g(vfe_high),
            format_g(vfe_low),
            format_g(vfe_high),
        ));
    }

    let evidence = match parser {
        RomBackend::Table(table) => {
            let (own, rail_ev) = follow_ov_table_evidence(table.family());
            let mut ev = Vec::new();
            if ada(parser) {
                ev.push(ada_follow_ov_voltage_evidence());
            }
            ev.push(own);
            ev.push(extend_json_object(
                follow_ov_evidence(),
                json!({ "use": "GB20x analogy" }),
            ));
            ev.push(rail_ev);
            ev
        }
        RomBackend::Blackwell(_) => vec![
            follow_ov_voltage_evidence(),
            follow_ov_evidence(),
            legacy_directory_evidence(),
            selector_evidence(),
        ],
    };

    let group = if turing(parser) && editable {
        Some((FIXED_GROUP.to_string(), encoding_bounds.0, encoding_bounds.1))
    } else {
        None
    };

    Ok(field(
        "nvvdd_rel_alt_follow_ov_mv",
        "NVVDD flat voltage (REL = ALT = OV)",
        "mV",
    )
    .current_opt_f64(current)
    .bounds_values(editable.then_some(lowest_val), editable.then_some(highest_val))
    .editable(editable)
    .evidence(evidence)
    .offsets(offsets)
    .encoding(if editable { Encoding::F32 } else { Encoding::None })
    .scale_i64(1000)
    .stored_units("uV")
    .companion(companion)
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .experimental(true)
    .opt_in(true)
    .value_semantics(FOLLOW_OV_VOLTAGE_SEMANTICS)
    .ordering_group_opt(group)
    .reason_opt(reason)
    .extra("rail_identity", rail_identity(parser, "NVVDD", Some(0), None, false))
    .extra("vfe_copy_slot", json!(slot))
    .build())
}

fn ada_follow_ov(image: &BiosImage, parser: &RomBackend, table: &TableRom) -> VbiosResult<Vec<FieldBinding>> {
    let Some(info) = table.rail_fixed(0)? else {
        return Ok(Vec::new());
    };
    let selectors = &info.selectors;
    let ov = selectors["OV"];
    let moved: Vec<&str> = if selectors["ALT"] == 0xFF {
        vec!["REL"]
    } else {
        vec!["REL", "ALT"]
    };
    let own_vals: Vec<u8> = moved.iter().map(|&role| selectors[role]).collect();
    let distinct: BTreeSet<u8> = own_vals.iter().copied().chain(std::iter::once(ov)).collect();
    let state: Option<i64> = if own_vals.iter().all(|&v| v == ov) {
        Some(1)
    } else if distinct.len() == moved.len() + 1 {
        Some(0)
    } else {
        None
    };

    let (names, flat) = if moved.len() == 2 {
        ("REL and ALT selectors", "REL = ALT = OV")
    } else {
        ("REL selector (this image has no ALT selector)", "REL = OV")
    };

    let reason: Option<String> = if state == Some(1) {
        Some(format!(
            "read-only: the OV equation is already selected by the NVVDD {names}; the image keeps no record of the original selectors, so the editor cannot restore them (edit the original image instead)"
        ))
    } else if state.is_none() || info.ov_uv.is_none() {
        Some("read-only: the NVVDD REL, ALT and OV selectors or the OV equation hold another shape".to_string())
    } else if !ada(parser) && !table.padded(info.rail_entry)? {
        Some(
            "read-only: the legacy image holding the rail table lacks the reviewed checksum padding, so its checksum is not repaired; the other fields stay editable"
                .to_string(),
        )
    } else {
        None
    };

    let rel = info.roles["REL"].as_ref().unwrap();
    let stored = if state == Some(0) {
        if let Some(lo_uv) = rel.lowest_uv {
            let lo = lo_uv / 1000.0;
            let hi = rel.highest_uv.unwrap() / 1000.0;
            let compare = if rel.equation_kind == "compare" {
                " (a compare on fused speedo inputs)"
            } else {
                ""
            };
            let span = if lo == hi {
                format!("REL is {} mV", format_g(lo))
            } else {
                format!("REL spans {} to {} mV", format_g(lo), format_g(hi))
            };
            format!("{span}{compare} in this image; ")
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let editable = reason.is_none() && can_edit(image, parser);
    let (offsets, layout) = if editable {
        let mut offs = Vec::new();
        for &role in &moved {
            let sel_off = info.roles[role].as_ref().unwrap().selector_offset;
            offs.extend(table.copy_offsets(sel_off, 1)?);
        }
        let copies = offs.len() / moved.len();
        let own_chunks: Vec<Vec<u8>> = moved
            .iter()
            .flat_map(|&role| std::iter::repeat_n(vec![selectors[role]], copies))
            .collect();
        let ov_chunks = vec![vec![ov]; offs.len()];
        (offs, vec![(0, own_chunks), (1, ov_chunks)])
    } else {
        (Vec::new(), Vec::new())
    };

    let (own_ev, rail_ev) = follow_ov_table_evidence(table.family());
    let vendor = if turing(parser) {
        "the Galax HOF XOC RTX 2080 Ti image and "
    } else {
        ""
    };
    let floor = if turing(parser) {
        turing_floor(table, info.boot_uv)?
    } else {
        None
    };

    let switch_reason = reason.clone().unwrap_or_else(|| {
        let tail = if turing(parser) {
            TURING_UNTESTED.to_string()
        } else {
            format!("not hardware-tested on {}", capitalize_family(table.family().as_str()))
        };
        format!(
            "experimental, opt-in: 1 points the NVVDD {names} at the OV equation ({} mV) in every chain: {flat}, a flat voltage limit, as {vendor}the ASUS XOC and MSI Lightning RTX 5090 images do (confirmed on one RTX 5090); {stored}raising REL lets the GPU request a higher voltage on its VF curve, and the board power and thermal limits still apply; the value 1 cannot be undone in the copy; {tail}",
            format_g(info.ov_uv.unwrap() / 1000.0)
        )
    });

    let switch_field = field(
        "nvvdd_rel_alt_follow_ov",
        "REL and ALT follow OV (XOC-style flat voltage limit)",
        "flag",
    )
    .current_opt_i64(state)
    .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
    .editable(editable)
    .evidence(vec![
        own_ev,
        extend_json_object(follow_ov_evidence(), json!({ "use": "GB20x analogy" })),
        rail_ev,
    ])
    .offsets(offsets)
    .encoding(if editable { Encoding::U8 } else { Encoding::None })
    .scale_i64(1)
    .layout(layout)
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .experimental(true)
    .opt_in(true)
    .value_semantics(FOLLOW_OV_SEMANTICS)
    .reason(switch_reason)
    .extra("rail_identity", rail_identity(parser, "NVVDD", Some(0), None, false))
    .build();

    let blocked = if state == Some(1) { None } else { reason.as_deref() };
    let voltage_field = follow_ov_voltage(
        image,
        parser,
        moved.len(),
        None,
        None,
        state,
        info.ov_uv,
        blocked,
        true,
        floor,
    )?;
    Ok(vec![switch_field, voltage_field])
}

/// XOC-style NVVDD REL/ALT follow-OV switch (`nvvdd_rel_alt_follow_ov`) and flat voltage (`nvvdd_rel_alt_follow_ov_mv`).
pub(super) fn rail_follow_ov(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    match parser {
        RomBackend::Table(table) => ada_follow_ov(image, parser, table),
        RomBackend::Blackwell(bw) => {
            let records = bw.rail_equations()?;
            let roles: BTreeMap<&str, &crate::rom::blackwell::RailEquation> = records
                .iter()
                .filter(|r| r.logical_rail_id == "NVVDD")
                .map(|r| (r.role.as_str(), r))
                .collect();
            let rel = roles["REL"];
            let alt = roles["ALT"];
            let ov = roles["OV"];
            let moved: Vec<&crate::rom::blackwell::RailEquation> = if alt.absent { vec![rel] } else { vec![rel, alt] };
            let selectors: Vec<usize> = moved.iter().map(|r| r.selector_raw).collect();
            let distinct: BTreeSet<usize> = selectors
                .iter()
                .copied()
                .chain(std::iter::once(ov.selector_raw))
                .collect();
            let state: Option<i64> = if selectors.iter().all(|&s| s == ov.selector_raw) {
                Some(1)
            } else if distinct.len() == moved.len() + 1 {
                Some(0)
            } else {
                None
            };

            let owned = bw
                .rail_table()
                .and_then(|(rail, length)| {
                    let owner = bw.legacy_owner(rail, length)?;
                    Ok((owner.id, owner.data, owner.size) == (0x21, rail, length))
                })
                .unwrap_or(false);
            let ov_value = ov.equation_offset.and_then(|at| bw.constant_equation(at));
            let (names, flat) = if moved.len() == 2 {
                ("REL and ALT selectors", "REL = ALT = OV")
            } else {
                ("REL selector (this image has no ALT selector)", "REL = OV")
            };
            let hooked = bw
                .runtime_hooks()
                .map(|h| h.state != RuntimeHooksState::Off)
                .unwrap_or(false);

            let reason: Option<String> = if state == Some(1) {
                Some(format!(
                    "read-only: the OV equation is already selected by the NVVDD {names}; the image keeps no record of the original selectors, so the editor cannot restore them (edit the original image instead)"
                ))
            } else if hooked {
                Some(FOLLOW_OV_HOOKS_REASON.to_string())
            } else if state.is_none() || rel.absent || ov_value.is_none() || !moved.iter().all(|r| r.layout_recognized)
            {
                Some("read-only: the NVVDD REL, ALT and OV selectors or the OV equation hold another shape".to_string())
            } else if !owned {
                Some(
                    "read-only: the rail table is not the exact legacy-image object 0x21 of a valid legacy directory, so its hashes cannot be repaired"
                        .to_string(),
                )
            } else {
                None
            };

            let editable = reason.is_none() && can_edit(image, parser);
            let moved_offsets: Vec<usize> = moved.iter().map(|r| r.selector_offset).collect();
            let layout = if editable {
                let own_chunks: Vec<Vec<u8>> = moved.iter().map(|r| pack_u16(r.selector_raw as u16)).collect();
                let ov_chunks = vec![pack_u16(ov.selector_raw as u16); moved.len()];
                vec![(0, own_chunks), (1, ov_chunks)]
            } else {
                Vec::new()
            };

            let switch_reason = reason.clone().unwrap_or_else(|| {
                format!(
                    "experimental, opt-in: 1 points the NVVDD {names} at the OV equation ({} mV), as the ASUS XOC and MSI Lightning images do: {flat}, a flat voltage limit; the rail table is in the legacy image, whose object hashes, directory digest and checksum the edit repairs; the value 1 cannot be undone in the copy; confirmed on one RTX 5090 (the edited copy loaded as an override without problems)",
                    format_g(ov_value.unwrap() / 1000.0)
                )
            });

            let switch_field = field(
                "nvvdd_rel_alt_follow_ov",
                "REL and ALT follow OV (XOC-style flat voltage limit)",
                "flag",
            )
            .current_opt_i64(state)
            .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
            .editable(editable)
            .evidence(vec![
                follow_ov_hardware(),
                follow_ov_evidence(),
                legacy_directory_evidence(),
                selector_evidence(),
            ])
            .offsets(if editable { moved_offsets.clone() } else { Vec::new() })
            .encoding(if editable { Encoding::U16 } else { Encoding::None })
            .scale_i64(1)
            .layout(layout)
            .writable_status_opt(if editable { None } else { Some("unsupported") })
            .experimental(true)
            .opt_in(true)
            .value_semantics(FOLLOW_OV_SEMANTICS)
            .reason(switch_reason)
            .extra(
                "rail_identity",
                rail_identity(parser, &rel.logical_rail_id, Some(rel.rail_index), None, false),
            )
            .build();

            let blocked = if state == Some(1) { None } else { reason.as_deref() };
            let voltage_field = follow_ov_voltage(
                image,
                parser,
                moved.len(),
                Some(&moved_offsets),
                Some(ov.selector_offset),
                state,
                ov_value,
                blocked,
                owned,
                None,
            )?;
            Ok(vec![switch_field, voltage_field])
        }
    }
}

fn runtime_hooks_descriptor(hooks: &RuntimeHooksReport) -> Value {
    let slots: Vec<Value> = hooks
        .slots
        .iter()
        .map(|slot| {
            json!({
                "rail": slot.rail,
                "role": slot.role,
                "word": slot.word,
                "hook": slot.hook,
                "variable": slot.variable,
                "target": slot.target,
            })
        })
        .collect();
    json!({
        "state": hooks.state.as_str(),
        "reference_variable": hooks.reference,
        "limit_uv": VFE_HOOK_LIMIT_UV,
        "slots": slots,
        "dirty": hooks.dirty,
    })
}

/// GB20x runtime voltage-offset hooks (`runtime_voltage_offsets`, mVolt+-compatible).
pub(super) fn runtime_voltage_offsets(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let RomBackend::Blackwell(bw) = parser else {
        return Ok(Vec::new());
    };
    let (Ok(hooks), Ok((rail, length))) = (bw.runtime_hooks(), bw.rail_table()) else {
        return Ok(Vec::new());
    };
    if hooks.state == RuntimeHooksState::Off && !hooks.layout {
        return Ok(Vec::new());
    }
    let owned = bw
        .legacy_owner(rail, length)
        .map(|owner| (owner.id, owner.data, owner.size) == (0x21, rail, length))
        .unwrap_or(false);
    let state: Option<i64> = match hooks.state {
        RuntimeHooksState::Off => Some(0),
        RuntimeHooksState::On => Some(1),
        RuntimeHooksState::Partial => None,
    };
    let mut reason: Option<String> = if let Some(blocked) = &hooks.blocked {
        Some(format!("read-only: {blocked}"))
    } else if !owned {
        Some(
            "read-only: the rail table is not the exact legacy-image object 0x21 of a valid legacy directory, so its hashes cannot be repaired"
                .to_string(),
        )
    } else {
        None
    };

    let editable = reason.is_none() && can_edit(image, parser);
    let (offsets, layout, companion) = if editable {
        let offs: Vec<usize> = hooks.slots.iter().map(|slot| slot.selector_offset).collect();
        let lay = [0u8, 1u8]
            .into_iter()
            .map(|value| {
                let chunks = hooks.words[&value].iter().map(|&w| pack_u16(w as u16)).collect();
                (i64::from(value), chunks)
            })
            .collect();
        let comp = [0u8, 1u8]
            .into_iter()
            .map(|value| (Some(i64::from(value)), hooks.writes[&value].clone()))
            .collect();
        (offs, lay, comp)
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };

    if reason.is_none() {
        let slots = hooks.slots.len();
        let dirty_note = if hooks.dirty.is_empty() {
            String::new()
        } else {
            format!(
                " ({} held leftover unused bytes, which removal replaces with the clean ones)",
                hooks.dirty.join(" and ")
            )
        };
        reason = Some(format!(
            "opt-in: 1 adds runtime voltage-offset hooks (mVolt+-compatible) to the REL, ALT, OV and VMIN limits ({slots} here): tools that write the VFE variable at runtime add a value in uV, clamped to +-1.25 V, to each limit; with no such tool the value stays 0 and nothing changes, and the voltages set in the other fields still apply; 0 removes the hooks{dirty_note}; {RUNTIME_OFFSETS_TESTED}"
        ));
    }

    Ok(vec![field(
        "runtime_voltage_offsets",
        "Runtime voltage offsets (mVolt+-compatible hooks)",
        "flag",
    )
    .current_opt_i64(state)
    .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
    .editable(editable)
    .evidence(vec![
        runtime_offsets_evidence(),
        runtime_offsets_corpus_evidence(),
        legacy_directory_evidence(),
        selector_evidence(),
    ])
    .offsets(offsets)
    .encoding(if editable { Encoding::U16 } else { Encoding::None })
    .scale_i64(1)
    .layout(layout)
    .companion(companion)
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .opt_in(true)
    .experimental_opt(experimental_flag(parser, "runtime_voltage_offsets"))
    .value_semantics(RUNTIME_OFFSETS_SEMANTICS)
    .reason_opt(reason)
    .extra("runtime_hooks", runtime_hooks_descriptor(&hooks))
    .build()])
}

/// Fixed REL/ALT constant voltages (`*_rel_fixed_mv`, `*_alt_fixed_mv`) across Ada, Ampere, and Turing.
pub(super) fn fixed_voltage(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let RomBackend::Table(table) = parser else {
        return Ok(Vec::new());
    };
    let tu = turing(parser);
    let opt_in = !ada(parser);
    let records = collect_role_records(parser)?;
    let follow = follow_ov_roles(parser, &records)?;

    let rails: BTreeSet<(usize, String)> = records
        .iter()
        .map(|r| (r.rail_index, r.logical_rail_id.clone()))
        .collect();

    let mut result = Vec::new();
    for (index, rail) in rails {
        let Some(info) = table.rail_fixed(index)? else {
            continue;
        };
        let ov = info.ov_uv;
        let floor = if tu { turing_floor(table, info.boot_uv)? } else { None };

        for (role, other) in [("REL", "ALT"), ("ALT", "REL")] {
            let Some(item) = info.roles.get(role).and_then(|v| v.as_ref()) else {
                continue;
            };
            if item.equation_kind != "constant" && !tu {
                continue;
            }
            let partner = info.roles.get(other).and_then(|v| v.as_ref());

            let mut lower: Option<f64> = Some(item.minimum_uv);
            let mut upper: Option<f64> = ov;
            if role == "REL" {
                if let Some(p) = partner {
                    upper = match (p.lowest_uv, ov) {
                        (Some(pl), Some(o)) => Some(o.min(pl)),
                        _ => None,
                    };
                }
            } else if role == "ALT" {
                lower = partner.and_then(|p| p.highest_uv).map(|ph| lower.unwrap().max(ph));
            }
            if tu {
                lower = match (lower, floor) {
                    (Some(l), Some(f)) => Some(l.max(f)),
                    _ => None,
                };
            }

            let current = (item.equation_kind == "constant").then_some(item.value_uv);
            let bounded = current.is_some() && ov.is_some() && lower.is_some() && upper.is_some();

            let mut span = String::new();
            let mut reason: Option<String> = if follow.contains(&(rail.clone(), role.to_string())) {
                Some(follow_ov_reason(&follow).to_string())
            } else if !item.fixed {
                Some(format!(
                    "read-only: the {rail} {role} equation {}",
                    item.diagnostic.as_deref().unwrap_or("")
                ))
            } else if tu && role == "ALT" && partner.is_none_or(|p| p.equation_kind != "constant") {
                Some("read-only: the REL equation is not a constant, so ALT cannot be kept at or above it".to_string())
            } else if ov.is_none() {
                Some("read-only: the OV equation is not a constant voltage, so it gives no upper bound".to_string())
            } else if tu && floor.is_none() {
                Some(
                    "read-only: the VMIN equation or its chained equations have no bounded value, so the value cannot be kept above VMIN"
                        .to_string(),
                )
            } else if !bounded {
                Some(format!(
                    "read-only: the {other} equation list has no bounded value, so REL <= ALT cannot be kept"
                ))
            } else if current.unwrap() != current.unwrap().trunc() || item.minimum_uv != item.minimum_uv.trunc() {
                Some(format!(
                    "read-only: the stored value ({} uV) is not a whole uV, so it could not be restored",
                    py_float_str(current.unwrap())
                ))
            } else if !(lower.unwrap() <= current.unwrap() && current.unwrap() <= upper.unwrap()) {
                Some(format!(
                    "read-only: the stored value is outside {} mV up to {} mV",
                    format_g(lower.unwrap() / 1000.0),
                    format_g(upper.unwrap() / 1000.0)
                ))
            } else {
                let mut floors: Vec<&str> = Vec::new();
                if role == "ALT" {
                    floors.push("the highest REL value");
                }
                if tu {
                    floors.push("the stored boot voltage");
                    floors.push("the highest VMIN (VMIN plus what its chained equations add)");
                }
                span = format!(
                    "from its clamp minimum up to the OV value ({} mV){}",
                    format_g(ov.unwrap() / 1000.0),
                    if role == "REL" && partner.is_some() {
                        " and at most the lowest ALT value"
                    } else {
                        ""
                    }
                );
                if !floors.is_empty() {
                    span.push_str(", and at least ");
                    if floors.len() > 1 {
                        span.push_str(&floors[..floors.len() - 1].join(", "));
                        span.push_str(" and ");
                    }
                    span.push_str(floors[floors.len() - 1]);
                }
                None
            };

            let editable = reason.is_none() && can_edit(image, parser);
            let offsets = if editable {
                let mut offs = table.copy_offsets(item.maximum_offset, 4)?;
                offs.extend(table.copy_offsets(item.value_offset, 4)?);
                offs
            } else {
                Vec::new()
            };

            if reason.is_none() {
                let suffix = if tu {
                    format!("more voltage means more heat, power and wear; {TURING_UNTESTED}")
                } else if opt_in {
                    "more voltage means more heat, power and wear; not hardware-tested on Ampere".to_string()
                } else {
                    "not hardware-tested on Ada".to_string()
                };
                reason = Some(format!(
                    "experimental{}: the {rail} {role} equation is a constant; the edit writes its constant and clamp maximum in every chain and keeps its clamp minimum, the lowest value offered; {span}; raising {role} lets the GPU request a higher voltage on its VF curve, and the board power and thermal limits still apply; {suffix}",
                    if opt_in { ", opt-in" } else { "" },
                ));
            }

            let evidence = if tu {
                vec![turing_fixed_evidence(), turing_voltage_evidence()]
            } else if opt_in {
                vec![ampere_fixed_evidence(), ampere_voltage_evidence()]
            } else {
                vec![ada_fixed_evidence(), ada_voltage_evidence()]
            };

            let group = if editable {
                Some((
                    format!("{}-rel-alt", rail.to_ascii_lowercase()),
                    json_f64(item.minimum_uv / 1000.0),
                    json_f64(ov.unwrap() / 1000.0),
                ))
            } else {
                None
            };

            result.push(
                field(
                    format!("{}_{}_fixed_mv", rail.to_ascii_lowercase(), role.to_ascii_lowercase()),
                    format!("{rail} {role} fixed voltage"),
                    "mV",
                )
                .current_opt_f64(current.map(|v| v / 1000.0))
                .bounds_opt_f64(
                    bounded.then(|| lower.unwrap() / 1000.0),
                    bounded.then(|| upper.unwrap() / 1000.0),
                )
                .editable(editable)
                .evidence(evidence)
                .offsets(offsets)
                .encoding(if editable { Encoding::F32 } else { Encoding::None })
                .scale_i64(1000)
                .stored_units("uV")
                .writable_status_opt(if editable { None } else { Some("unsupported") })
                .experimental(true)
                .value_semantics(FIXED_SEMANTICS)
                .ordering_group_opt(group)
                .reason_opt(reason)
                .extra("equation_offset", json!(item.equation_offset))
                .extra("rail_identity", rail_identity(parser, &rail, Some(index), None, false))
                .extra(
                    "runtime_role_candidate",
                    json!(if role == "ALT" { "VOP" } else { role }),
                )
                .opt_in(opt_in)
                .build(),
            );
        }
    }

    Ok(result)
}
