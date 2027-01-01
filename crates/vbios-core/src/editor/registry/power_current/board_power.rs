//! Checksum layout diagnostic, board power (TGP), notebook base TGP, runtime power limit unlock,
//! and Turing notebook battery/D-notifier resolvers.

use crate::editor::registry::common::{
    ada, ampere, can_edit, default_limit_evidence, experimental_flag, extend_json_object, family_name, field, format_g,
    is_experimental, json_f64, json_i64, turing, BATTERY_LIMIT_SEMANTICS, DNOTIFIER_SEMANTICS, RUNTIME_LIMIT_SEMANTICS,
    SENSE_TOP_LEVEL_W, TURING_NOTE,
};
use crate::editor::registry::power_current::evidence::{
    ada_base_tgp_evidence, ada_notebook_evidence, ada_power_evidence, ada_profile_evidence, ampere_power_evidence,
    default_tested, fixed_rated_evidence, notebook_base_tgp_evidence, notebook_power_evidence, notebook_power_hardware,
    notebook_smi_evidence, power_min_tested, power_tested, runtime_limit_evidence, runtime_limit_layout_evidence,
    runtime_limit_reason, runtime_limit_turing_hardware, sense_level_evidence, top_profile_evidence,
    turing_battery_evidence, turing_hash_evidence, turing_notebook_default_reason, turing_notebook_reason,
    turing_power_evidence, ADA_BASE_TGP_REASON, ADA_NOTEBOOK_DEFAULT_REASON, ADA_NOTEBOOK_REASON,
    AMPERE_NOTEBOOK_DEFAULT_REASON, AMPERE_NOTEBOOK_REASON, DNOTIFIER_LEVELS, FIXED_RATED_NOTE,
    NOTEBOOK_BASE_TGP_REASON, NOTEBOOK_DEFAULT_REASON, NOTEBOOK_POWER_REASON, TURING_BATTERY_RISK,
};
use crate::editor::registry::power_current::profiles::{
    ada_profile_note, direct_profile_note, level_entries, sense_level_note, sense_level_profiles, top_profile_bounds,
    top_profile_note, top_profile_offsets,
};
use crate::editor::types::{Encoding, FieldBinding};
use crate::errors::{VbiosError, VbiosResult};
use crate::rom::blackwell::{PowerProfileField, SelectedTopProfile};
use crate::rom::image::{BiosImage, RomBackend};
use crate::rom::tables::{SOURCE, TOP_SENSE_CODE};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Diagnostic-only resolver flagging legacy images whose checksum padding is not reviewed.
pub fn checksum_layout(_image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if let RomBackend::Table(table) = parser {
        if table.integrity_report().valid && !table.checksum_padding_reviewed() {
            return Err(VbiosError::format(
                "a data image holding edited tables lacks the reviewed checksum padding; fields are read-only",
            ));
        }
    }
    Ok(Vec::new())
}

struct NotebookBaseCandidate {
    offset: usize,
    value_raw: u32,
}

/// Board power (TGP) ceiling/default/minimum, notebook base TGP, and runtime power limit unlock.
pub fn power(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let mut top: Option<SelectedTopProfile> = None;
    let mut maximum_upper: u64 = 0x7FFF_FFFF;
    let mut default_lower: Option<u64> = None;
    let mut default_upper: Option<u64> = None;
    let mut minimum_evidence: Option<Vec<Value>> = None;
    let mut has_binding = false;
    let mut profile_extra: Vec<(String, Value)> = Vec::new();
    let mut maximum_note = String::new();
    let mut default_note = String::new();
    let mut minimum_note = String::new();
    let mut followers: Vec<usize> = Vec::new();
    let mut capped: Vec<usize> = Vec::new();
    let mut base: Option<NotebookBaseCandidate> = None;
    let mut maximum_extra: Vec<(String, Value)> = Vec::new();
    let mut maximum_evidence: Vec<Value> = Vec::new();

    let tgp_minimum_raw: u32;
    let tgp_default_raw: u32;
    let tgp_maximum_raw: u32;
    let base_row8_max_raw: u32;
    let base_row8_default_raw: u32;
    let notebook: bool;
    let policy_indices: Vec<usize>;
    let mut minimum: u64;
    let mut minimum_upper: u64;
    let minimum_offsets: Vec<usize>;
    let minimum_scope: String;
    let mut offsets: Vec<usize>;
    let default_offsets: Vec<usize>;
    let default_scope: String;
    let evidence: Vec<Value>;
    let mut default_evidence: Vec<Value>;

    match parser {
        RomBackend::Blackwell(bw) => {
            let rows = bw.power_rows()?;
            let profiles = bw.power_profiles()?;
            let matching = bw.matching_power_profiles()?;
            notebook = bw.notebook_power_layout()?;
            base_row8_max_raw = rows[8].maximum_raw;
            base_row8_default_raw = rows[8].default_raw;

            if notebook {
                let tgp = rows[2];
                if !(tgp.minimum_raw <= tgp.default_raw && tgp.default_raw <= tgp.maximum_raw) {
                    return Err(VbiosError::format("unvalidated notebook TGP policy bounds"));
                }
                if !profiles.is_empty() {
                    return Err(VbiosError::format(
                        "override profiles of the notebook layout are unreviewed",
                    ));
                }
                tgp_minimum_raw = tgp.minimum_raw;
                tgp_default_raw = tgp.default_raw;
                tgp_maximum_raw = tgp.maximum_raw;
                policy_indices = vec![2];
                minimum = u64::from(tgp.default_raw);
                minimum_upper = u64::from(tgp.default_raw);
                base = bw.notebook_base_tgp()?.map(|b| NotebookBaseCandidate {
                    offset: b.offset,
                    value_raw: b.value_raw,
                });
                offsets = vec![tgp.offset + 21];
                default_offsets = vec![tgp.offset + 17];
                minimum_offsets = vec![tgp.offset + 13];
                minimum_scope = "notebook TGP policy row 2; no override profiles".to_string();
                default_scope = minimum_scope.clone();
                let mut ev = vec![notebook_power_evidence()];
                if bw.legacy.device == 0x2C59 {
                    ev.push(notebook_smi_evidence());
                }
                minimum_evidence = Some(ev.clone());
                ev.push(notebook_power_hardware());
                evidence = ev.clone();
                default_evidence = ev;
            } else {
                for (i, kind) in [(2usize, 1u8), (7, 13), (8, 12), (9, 11)] {
                    let r = rows[i];
                    if r.row_type != kind || !(r.minimum_raw <= r.default_raw && r.default_raw <= r.maximum_raw) {
                        return Err(VbiosError::format(
                            "unvalidated Blackwell board/current power policy identity or bounds",
                        ));
                    }
                }
                if !profiles.is_empty() && matching.is_empty() {
                    top = bw.top_power_profile();
                    if top.is_none() {
                        return Err(VbiosError::format(
                            "no complete override profile matches the base policy",
                        ));
                    }
                }
                if rows[2].maximum_raw != rows[7].maximum_raw || rows[7].maximum_raw != rows[8].maximum_raw {
                    return Err(VbiosError::format("board policy maximum values disagree"));
                }
                policy_indices = vec![8];
                let levels = sense_level_profiles(parser);
                let level_indices: BTreeSet<usize> = levels.iter().map(|p| p.index).collect();
                let others: Vec<_> = profiles
                    .iter()
                    .filter(|p| !level_indices.contains(&p.index))
                    .cloned()
                    .collect();

                let mut coupled = rows[2].default_raw == rows[7].default_raw;
                let mut rated = rows[2].default_raw;
                let tgp_base = rows[8];
                tgp_minimum_raw = tgp_base.minimum_raw;

                minimum_offsets = vec![tgp_base.offset + 13];
                minimum_scope =
                    "base TGP policy8 only; rows2/7 minima preserved; profiles override maximum/default only"
                        .to_string();

                let base_ev = vec![json!({
                    "kind": "reviewed-layout",
                    "format": "GB20x power v40 rows 2/7/8 and complete matching profiles",
                    "source": "reviewed table layout",
                    "runtime_active_profile": "unknown",
                })];

                let rated_offsets: Vec<usize>;
                if let Some(ref top_prof) = top {
                    let values = &top_prof.values;
                    let top_def = values[&(8, PowerProfileField::Default)];
                    let top_max = values[&(8, PowerProfileField::Maximum)];
                    tgp_default_raw = top_def;
                    tgp_maximum_raw = top_max;
                    let r2_def = values[&(2, PowerProfileField::Default)];
                    let r7_def = values[&(7, PowerProfileField::Default)];
                    coupled = coupled && r2_def == r7_def;
                    rated = r2_def;

                    let mut min_candidates = vec![top_def];
                    min_candidates.extend(top_profile_bounds(
                        &others,
                        top_prof,
                        &[2, 7, 8],
                        PowerProfileField::Maximum,
                    ));
                    if coupled {
                        min_candidates.push(rows[2].minimum_raw);
                        min_candidates.push(rows[7].minimum_raw);
                        min_candidates.extend(top_profile_bounds(
                            &others,
                            top_prof,
                            &[2, 7],
                            PowerProfileField::Default,
                        ));
                    } else {
                        min_candidates.push(r2_def);
                        min_candidates.push(r7_def);
                    }
                    minimum = u64::from(min_candidates.into_iter().max().unwrap());
                    minimum_upper = u64::from(tgp_default_raw);
                    maximum_upper = u64::from(if coupled {
                        rows[8].maximum_raw.min(rows[2].default_raw)
                    } else {
                        rows[8].maximum_raw
                    });

                    let mut def_lo_candidates = vec![tgp_minimum_raw];
                    def_lo_candidates.extend(top_profile_bounds(
                        &profiles,
                        top_prof,
                        &[8],
                        PowerProfileField::Default,
                    ));
                    default_lower = Some(u64::from(def_lo_candidates.into_iter().max().unwrap()));
                    default_upper = Some(u64::from(tgp_maximum_raw.min(rows[8].default_raw)));

                    offsets = top_profile_offsets(top_prof, &[2, 7, 8], PowerProfileField::Maximum);
                    rated_offsets = top_profile_offsets(top_prof, &[2, 7], PowerProfileField::Default);
                    default_offsets = top_profile_offsets(top_prof, &[8], PowerProfileField::Default);
                    default_scope = format!(
                        "override profile {} policy8 rated value only; base row 8 rated value preserved",
                        top_prof.index
                    );

                    minimum_evidence = Some(base_ev.clone());
                    let mut ev_top = vec![top_profile_evidence()];
                    ev_top.extend(base_ev);
                    evidence = ev_top.clone();
                    default_evidence = ev_top;
                } else {
                    tgp_default_raw = tgp_base.default_raw;
                    tgp_maximum_raw = tgp_base.maximum_raw;
                    minimum = u64::from(if coupled {
                        rows[8].default_raw.max(rows[2].minimum_raw).max(rows[7].minimum_raw)
                    } else {
                        rows[2].default_raw.max(rows[7].default_raw).max(rows[8].default_raw)
                    });
                    minimum_upper = u64::from(tgp_default_raw);

                    let mut offs = vec![rows[2].offset + 21, rows[7].offset + 21, rows[8].offset + 21];
                    for p in &matching {
                        for e in &p.entries {
                            if [2, 7, 8].contains(&e.policy) && e.field == PowerProfileField::Maximum {
                                offs.push(e.value_offset);
                            }
                        }
                    }
                    offsets = offs;

                    let mut r_offs = vec![rows[2].offset + 17, rows[7].offset + 17];
                    for p in &matching {
                        for e in &p.entries {
                            if [2, 7].contains(&e.policy) && e.field == PowerProfileField::Default {
                                r_offs.push(e.value_offset);
                            }
                        }
                    }
                    rated_offsets = r_offs;

                    let mut d_offs = vec![tgp_base.offset + 17];
                    for p in &matching {
                        for e in &p.entries {
                            if e.policy == 8 && e.field == PowerProfileField::Default {
                                d_offs.push(e.value_offset);
                            }
                        }
                    }
                    default_offsets = d_offs;
                    default_scope =
                        "base TGP policy8 rated value and complete matching profiles; rows2/7 rated values preserved"
                            .to_string();

                    evidence = base_ev.clone();
                    let mut def_ev = base_ev;
                    def_ev.push(extend_json_object(
                        crate::editor::registry::common::third_party_evidence(),
                        json!({
                            "observation": "RM PWR_POLICIES INFO entry 8 limitMin/limitRated/limitMax equal row8 on a Matrix boot; limitRated is the limit run without a client cap",
                        }),
                    ));
                    default_evidence = def_ev;
                }

                if !levels.is_empty() {
                    let mut fol: Vec<usize> = level_entries(&levels, &[2, 7, 8], PowerProfileField::Maximum)
                        .into_iter()
                        .map(|e| e.value_offset)
                        .collect();
                    if coupled {
                        fol.extend(
                            level_entries(&levels, &[2, 7], PowerProfileField::Default)
                                .into_iter()
                                .map(|e| e.value_offset),
                        );
                    }
                    followers = fol;
                    let cap_policies: &[usize] = if coupled { &[8] } else { &[2, 7, 8] };
                    capped = level_entries(&levels, cap_policies, PowerProfileField::Default)
                        .into_iter()
                        .map(|e| e.value_offset)
                        .collect();
                }

                if coupled {
                    offsets.extend(rated_offsets);
                    maximum_extra.push(("rated_policy_indices".to_string(), json!([2, 7])));
                    maximum_note.push_str(FIXED_RATED_NOTE);
                    if rated != tgp_maximum_raw {
                        maximum_extra.push(("fixed_policy_rated_w".to_string(), json_f64(f64::from(rated) / 1000.0)));
                        maximum_note.push_str(&format!(
                            "the fixed board policies 2/7 still hold {} W and take the ceiling when it is set; ",
                            format_g(f64::from(rated) / 1000.0)
                        ));
                    }
                    maximum_evidence = fixed_rated_evidence();
                }

                if !levels.is_empty() {
                    let what = if coupled {
                        "the rows 2/7/8 maxima and rows 2/7 rated values"
                    } else {
                        "the rows 2/7/8 maxima"
                    };
                    maximum_note.push_str(&sense_level_note(parser, what, 8));
                    let level_ids: Vec<usize> = levels.iter().map(|p| p.index).collect();
                    maximum_extra.push(("sense_level_profiles".to_string(), json!(level_ids)));
                    maximum_evidence.push(sense_level_evidence());
                }
            }
        }
        RomBackend::Table(table) => {
            let ptable = table.power_table()?;
            let profiles = table.power_profiles()?;
            let _matching = table.matching_power_profiles()?;
            let tgp_index = ptable.tgp_index;
            let tgp = &ptable.rows[tgp_index];
            notebook = ptable.notebook_power;
            tgp_minimum_raw = tgp.minimum_raw;
            tgp_default_raw = tgp.default_raw;
            tgp_maximum_raw = tgp.maximum_raw;
            base_row8_max_raw = 0;
            base_row8_default_raw = 0;

            if notebook && ada(parser) && profiles.is_empty() {
                base = table.notebook_base_tgp()?.map(|b| NotebookBaseCandidate {
                    offset: b.offset,
                    value_raw: b.value_raw,
                });
            }
            policy_indices = vec![tgp_index];
            minimum = u64::from(tgp.default_raw);
            minimum_upper = u64::from(tgp.default_raw);
            minimum_offsets = table.copy_offsets(tgp.maximum_offset - 8, 4)?;
            let mut min_scope =
                "header-indexed TGP policy in every validated duplicate chain; no nonempty profiles".to_string();
            offsets = table.copy_offsets(tgp.maximum_offset, 4)?;
            let mut def_offsets = table.copy_offsets(tgp.maximum_offset - 4, 4)?;
            let mut def_scope =
                "header-indexed TGP rated value in every validated duplicate chain; no nonempty profiles".to_string();

            let recognized_variants: Vec<&str> = if ada(parser) {
                vec!["Ada 30/32/53", "Ada 30/34/5b", "Ada 30/2c/4b"]
            } else if turing(parser) {
                vec!["Turing 30/2c/42", "Turing 30/27/42"]
            } else {
                vec!["Ampere 30/2c/47", "Ampere 30/2c/43", "Ampere 30/32/47"]
            };
            let mut ev = vec![json!({
                "kind": "nvidia-struct-prefix-and-reviewed-variant",
                "source": SOURCE,
                "format": "3x power policy; TGP index from header; limit_unit flag mW",
                "recognized_variants": recognized_variants,
            })];

            let binding = if ada(parser) {
                table.profile_binding(&[tgp_index])?
            } else {
                None
            };
            if let Some(ref b) = binding {
                if notebook {
                    return Err(VbiosError::format(
                        "override profiles of the notebook layout are unreviewed",
                    ));
                }
                if !b.differs["maximum"].is_empty() || !b.differs["default"].is_empty() {
                    let first_idx = b.differs["maximum"]
                        .iter()
                        .chain(b.differs["default"].iter())
                        .next()
                        .unwrap()
                        .0;
                    return Err(VbiosError::format(format!(
                        "override profile {first_idx} of the top sense level holds a TGP value other than the base table"
                    )));
                }
                if !b.outside.is_empty() {
                    let outside_str = b.outside.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
                    return Err(VbiosError::format(format!(
                        "override profile {outside_str} of a lower cable sense level holds a TGP value outside the stored TGP range, which then could not be requested again"
                    )));
                }

                has_binding = true;
                offsets.extend_from_slice(&b.tied["maximum"]);
                def_offsets.extend_from_slice(&b.tied["default"]);
                for &v in &b.values {
                    minimum = minimum.max(v);
                }
                let mut dl = u64::from(tgp.minimum_raw);
                for &v in &b.defaults {
                    dl = dl.max(v);
                }
                default_lower = Some(dl);
                for &v in &b.ceilings {
                    minimum_upper = minimum_upper.min(v);
                }
                min_scope = "header-indexed TGP policy in every validated duplicate chain; at or below every override profile value of the TGP row (twice the value of a profile no cable sense level selects)".to_string();
                def_scope = if !b.tied["default"].is_empty() {
                    format!(
                        "header-indexed TGP rated value in every validated duplicate chain and the TGP rated entry of override profile {} (top sense level)",
                        b.top
                    )
                } else {
                    format!(
                        "header-indexed TGP rated value in every validated duplicate chain; override profile {} (top sense level) holds no TGP rated entry",
                        b.top
                    )
                };
                let first = match b.top_direct {
                    None => String::new(),
                    Some(direct_idx) => direct_profile_note(image, parser, table, direct_idx)?,
                };
                maximum_note = ada_profile_note(table, b, &first, true)?;
                default_note = ada_profile_note(table, b, &first, false)?;
                if let Some((cap_idx, cap_val)) = b.rated_ceilings.iter().copied().min_by_key(|c| c.1) {
                    default_note.push_str(&format!(
                        "override profile {} sets the TGP maximum to {} W at its sense level and leaves the rated value to the base, so a rated value above that runs under that maximum there; how the firmware treats that is not known (not analysed) and the editor leaves it to you; ",
                        cap_idx,
                        format_g(f64::from(cap_val) / 1000.0)
                    ));
                }
                let unreached_suffix = if b.unreached.is_empty() {
                    String::new()
                } else {
                    let s = b
                        .unreached
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(" (profiles {s})")
                };
                minimum_note = format!(
                    "kept at or below every override profile value of the TGP row, or twice the value of a profile no cable sense level selects{unreached_suffix}; "
                );

                let other_profiles: Vec<usize> = profiles
                    .iter()
                    .map(|p| p.index)
                    .filter(|&idx| idx != b.top && b.top_direct != Some(idx))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let mut op = json!({
                    "top_profile": b.top,
                    "top_sense_code": TOP_SENSE_CODE,
                    "top_sense_level_w": SENSE_TOP_LEVEL_W,
                    "top_sense_level_basis": "inferred",
                    "other_profiles": other_profiles,
                });
                if let Some(direct_idx) = b.top_direct {
                    op.as_object_mut()
                        .unwrap()
                        .insert("top_direct_profile".to_string(), json!(direct_idx));
                }
                profile_extra.push(("override_profiles".to_string(), op));
            }

            if ada(parser) {
                ev.push(ada_power_evidence());
                if notebook {
                    ev.push(ada_notebook_evidence());
                }
                if has_binding {
                    ev.push(ada_profile_evidence());
                }
            } else if turing(parser) {
                ev.push(turing_power_evidence());
                ev.push(turing_hash_evidence());
            } else {
                ev.push(ampere_power_evidence());
            }
            minimum_scope = min_scope;
            default_offsets = def_offsets;
            default_scope = def_scope;
            evidence = ev.clone();
            default_evidence = ev;
        }
    }

    if top.is_none() {
        let mut def_ev = default_limit_evidence();
        if notebook && ada(parser) {
            def_ev = extend_json_object(
                def_ev,
                json!({
                    "use": "one RTX 4090 Laptop GPU reported the stored default of 80 W with both the 125 and 175 W ceilings",
                }),
            );
        } else if ampere(parser) {
            def_ev = extend_json_object(
                def_ev,
                json!({
                    "use": "one Ampere reading: on an RTX 3050 6GB Laptop GPU (Windows loader) the driver reported the edited limit (70 W ceiling, 55 W default)",
                }),
            );
        } else if turing(parser) {
            def_ev = extend_json_object(
                def_ev,
                json!({
                    "use": "one Turing reading: on an RTX 2080 Ti (Windows loader) nvidia-smi reported an edited TGP, 500 W default and maximum",
                }),
            );
        }
        default_evidence.push(def_ev);
    }

    let untested_path = (notebook && (ada(parser) || turing(parser))) || has_binding;
    let flags_exp = if untested_path {
        Some(true)
    } else {
        experimental_flag(parser, "power_max_w")
    };
    let default_flags_exp = if untested_path || top.is_some() {
        Some(true)
    } else {
        experimental_flag(parser, "power_default_w")
    };
    let untested = if flags_exp.is_some() {
        if turing(parser) {
            format!("{TURING_NOTE}; ")
        } else {
            "not hardware-tested on this board; ".to_string()
        }
    } else {
        String::new()
    };
    let tested = match parser {
        RomBackend::Table(table) if flags_exp.is_none() => format!("{}; ", power_tested(table.family())),
        _ => String::new(),
    };
    let tested_min = match parser {
        RomBackend::Table(table) if !tested.is_empty() => format!("{}; ", power_min_tested(table.family())),
        _ => String::new(),
    };

    let mut top_extra: Vec<(String, Value)> = Vec::new();
    if let Some(ref top_prof) = top {
        top_extra.push(("bound_profile".to_string(), json!(top_prof.index)));
        top_extra.push((
            "base_values".to_string(),
            json!({
                "power_max_w": f64::from(base_row8_max_raw) / 1000.0,
                "power_default_w": f64::from(base_row8_default_raw) / 1000.0,
            }),
        ));
    }

    let mut layout_extra: Vec<(String, Value)> = Vec::new();
    if notebook {
        layout_extra.push(("notebook_tgp".to_string(), json!(true)));
    }

    let editable = can_edit(image, parser);
    let enc_max = json_f64(f64::from(0x7FFF_FFFF_u32) / 1000.0);

    let max_reason = if notebook {
        if ada(parser) {
            ADA_NOTEBOOK_REASON.to_string()
        } else if ampere(parser) {
            AMPERE_NOTEBOOK_REASON.to_string()
        } else if turing(parser) {
            turing_notebook_reason()
        } else {
            NOTEBOOK_POWER_REASON.to_string()
        }
    } else if !untested.is_empty() {
        format!(
            "experimental: encoding ceiling only; {maximum_note}{untested}firmware/current/hardware restrictions remain"
        )
    } else if let Some(ref top_prof) = top {
        format!(
            "experimental: {}{}firmware/current/hardware restrictions remain",
            top_profile_note(
                top_prof,
                &format!("{} W", format_g(f64::from(base_row8_max_raw) / 1000.0))
            ),
            maximum_note
        )
    } else {
        format!("encoding ceiling only; {maximum_note}{tested}firmware/current/hardware restrictions remain")
    };

    let def_reason = if notebook && ada(parser) {
        ADA_NOTEBOOK_DEFAULT_REASON.to_string()
    } else if notebook && ampere(parser) {
        AMPERE_NOTEBOOK_DEFAULT_REASON.to_string()
    } else if notebook && turing(parser) {
        turing_notebook_default_reason()
    } else if notebook {
        NOTEBOOK_DEFAULT_REASON.to_string()
    } else if let Some(ref top_prof) = top {
        format!(
            "experimental: {}rated TGP limit used at boot without a client cap",
            top_profile_note(
                top_prof,
                &format!("{} W", format_g(f64::from(base_row8_default_raw) / 1000.0))
            )
        )
    } else if default_flags_exp.is_some() {
        format!("experimental: rated TGP limit used at boot without a client cap; {default_note}not hardware-tested")
    } else {
        let fam = family_name(parser).unwrap_or("");
        format!(
            "rated TGP limit used at boot without a client cap; {}",
            default_tested(fam)
        )
    };

    let min_reason = if !untested.is_empty() {
        format!(
            "experimental: encoded floor only; {minimum_note}{untested}firmware acceptance and runtime minimum remain unknown"
        )
    } else {
        let article = if !tested.is_empty() { "the " } else { "" };
        format!("encoded floor only; {tested_min}firmware acceptance and {article}runtime minimum remain unknown")
    };

    let mut max_ev = evidence.clone();
    max_ev.extend(maximum_evidence);
    let max_field = field("power_max_w", "Board power ceiling", "W")
        .current_f64(f64::from(tgp_maximum_raw) / 1000.0)
        .bounds_f64((minimum as f64) / 1000.0, (maximum_upper as f64) / 1000.0)
        .editable(editable)
        .evidence(max_ev)
        .offsets(offsets)
        .encoding(Encoding::U32)
        .scale_i64(1000)
        .stored_units("mW")
        .followers(followers)
        .capped(capped)
        .extra("factory_default", json_f64(f64::from(tgp_default_raw) / 1000.0))
        .ordering_group("board-power", json_i64(0), enc_max.clone())
        .reason(max_reason)
        .extras(layout_extra.clone())
        .extras(profile_extra.clone())
        .extras(maximum_extra)
        .experimental_opt(if top.is_some() { Some(true) } else { flags_exp })
        .extras(top_extra.clone())
        .build();

    let def_lo = default_lower.unwrap_or(u64::from(tgp_minimum_raw));
    let def_hi = default_upper.unwrap_or(u64::from(tgp_maximum_raw));
    let def_field = field("power_default_w", "Boot default board power", "W")
        .current_f64(f64::from(tgp_default_raw) / 1000.0)
        .bounds_f64((def_lo as f64) / 1000.0, (def_hi as f64) / 1000.0)
        .editable(editable)
        .evidence(default_evidence)
        .offsets(default_offsets)
        .encoding(Encoding::U32)
        .scale_i64(1000)
        .stored_units("mW")
        .extra("policy_indices", json!(policy_indices))
        .value_semantics("stored-board-power-rated-default")
        .extra("format_scope", json!(default_scope))
        .ordering_group("board-power", json_i64(0), enc_max.clone())
        .reason(def_reason)
        .extras(layout_extra.clone())
        .extras(profile_extra.clone())
        .extras(top_extra)
        .experimental_opt(default_flags_exp)
        .build();

    let min_field = field("power_min_w", "Board power floor", "W")
        .current_f64(f64::from(tgp_minimum_raw) / 1000.0)
        .bounds_values(Some(json_i64(1)), Some(json_f64((minimum_upper as f64) / 1000.0)))
        .editable(editable)
        .evidence(minimum_evidence.unwrap_or(evidence))
        .offsets(minimum_offsets)
        .encoding(Encoding::U32)
        .scale_i64(1000)
        .stored_units("mW")
        .extra("factory_default", json_f64(f64::from(tgp_default_raw) / 1000.0))
        .extra("policy_indices", json!(policy_indices))
        .value_semantics("stored-board-power-minimum")
        .extra("format_scope", json!(minimum_scope))
        .ordering_group("board-power", json_i64(1), enc_max)
        .reason(min_reason)
        .extras(layout_extra)
        .extras(profile_extra)
        .experimental_opt(flags_exp)
        .build();

    let mut result = vec![max_field, def_field, min_field];
    if let Some(base_cand) = base {
        result.push(notebook_base_tgp(
            image,
            parser,
            tgp_default_raw,
            tgp_maximum_raw,
            &base_cand,
        )?);
    }
    result.extend(runtime_power_limit(image, parser)?);
    Ok(result)
}

fn notebook_base_tgp(
    image: &BiosImage,
    parser: &RomBackend,
    tgp_default_raw: u32,
    tgp_maximum_raw: u32,
    base: &NotebookBaseCandidate,
) -> VbiosResult<FieldBinding> {
    let (offsets, evidence, scope, reason) = match parser {
        RomBackend::Table(table) if ada(parser) => (
            table.copy_offsets(base.offset, 4)?,
            ada_base_tgp_evidence(),
            "Ada notebook TGP policy row 2 +87 in every chain; no override profiles",
            ADA_BASE_TGP_REASON,
        ),
        _ => (
            vec![base.offset],
            vec![notebook_base_tgp_evidence(), notebook_power_hardware()],
            "notebook TGP policy row 2 +73; no override profiles",
            NOTEBOOK_BASE_TGP_REASON,
        ),
    };
    Ok(field("notebook_base_tgp_w", "Notebook base TGP", "W")
        .current_f64(f64::from(base.value_raw) / 1000.0)
        .bounds_f64(f64::from(tgp_default_raw) / 1000.0, f64::from(tgp_maximum_raw) / 1000.0)
        .editable(can_edit(image, parser))
        .evidence(evidence)
        .offsets(offsets)
        .encoding(Encoding::U32)
        .scale_i64(1000)
        .stored_units("mW")
        .extra("policy_indices", json!([2]))
        .value_semantics("stored-notebook-base-tgp")
        .extra("format_scope", json!(scope))
        .opt_in(true)
        .ordering_group(
            "board-power",
            json_i64(0),
            json_f64(f64::from(0x7FFF_FFFF_u32) / 1000.0),
        )
        .reason(reason)
        .extra("notebook_tgp", json!(true))
        .experimental_opt(experimental_flag(parser, "notebook_base_tgp_w"))
        .build())
}

fn runtime_power_limit(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let slot: Option<(usize, usize, u8)> = match parser {
        RomBackend::Blackwell(bw) => bw
            .runtime_limit_slot()?
            .map(|s| (s.offset, usize::from(s.row), s.state)),
        RomBackend::Table(table) => table.runtime_limit_slot()?.map(|s| (s.offset, s.row, s.state)),
    };
    let Some((slot_offset, slot_row, slot_state)) = slot else {
        return Ok(Vec::new());
    };
    let editable = can_edit(image, parser);
    let mut offsets = Vec::new();
    let mut layout = Vec::new();
    if editable {
        offsets = match parser {
            RomBackend::Table(table) => table.copy_offsets(slot_offset, 1)?,
            RomBackend::Blackwell(_) => vec![slot_offset],
        };
        let n = offsets.len();
        layout.push((0, vec![vec![0xFF]; n]));
        layout.push((1, vec![vec![slot_row as u8]; n]));
    }
    let is_gb20x = matches!(parser, RomBackend::Blackwell(_));
    let mut evidence = vec![runtime_limit_evidence(), runtime_limit_layout_evidence(is_gb20x)];
    if turing(parser) {
        evidence.push(runtime_limit_turing_hardware());
    }
    let exp = is_experimental(parser, "runtime_power_limit_unlock");
    Ok(vec![field(
        "runtime_power_limit_unlock",
        "Expose runtime power limit (nvidia-smi -pl, Afterburner)",
        "flag",
    )
    .current_i64(i64::from(slot_state))
    .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
    .editable(editable)
    .evidence(evidence)
    .offsets(offsets)
    .encoding(if editable { Encoding::U8 } else { Encoding::None })
    .scale_i64(1)
    .layout(layout)
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .opt_in(true)
    .value_semantics(RUNTIME_LIMIT_SEMANTICS)
    .extra("policy_indices", json!([slot_row]))
    .extra("notebook_tgp", json!(true))
    .reason(runtime_limit_reason(parser, slot_row))
    .experimental(exp)
    .build()])
}

/// Turing notebook battery power limit and D-notifier levels (D2..D5).
pub fn turing_battery_limits(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let RomBackend::Table(table) = parser else {
        return Ok(Vec::new());
    };
    if !turing(parser) {
        return Ok(Vec::new());
    }
    let Ok(ptable) = table.power_table() else {
        return Ok(Vec::new());
    };
    if !ptable.notebook_power {
        return Ok(Vec::new());
    }
    let tgp = &ptable.rows[ptable.tgp_index];
    let floor = tgp.minimum_raw.max(1000);
    let ceiling = tgp.maximum_raw;
    let header = table.pointer('P', 0x2C)?;
    let blob = table.blob();
    let battery_at = tgp.offset + 30;
    let battery = u32::from_le_bytes([
        blob[battery_at],
        blob[battery_at + 1],
        blob[battery_at + 2],
        blob[battery_at + 3],
    ]);
    let mut levels = [0u32; 4];
    for (i, slot) in levels.iter_mut().enumerate() {
        let at = header + 14 + 4 * i;
        *slot = u32::from_le_bytes([blob[at], blob[at + 1], blob[at + 2], blob[at + 3]]);
    }
    let writable = can_edit(image, parser);
    let evidence = turing_battery_evidence();
    let mut result = Vec::new();

    if battery != 0 {
        let editable = writable && floor <= ceiling;
        let offsets = if editable {
            table.copy_offsets(battery_at, 4)?
        } else {
            Vec::new()
        };
        result.push(
            field("power_battery_w", "Battery power limit", "W")
                .current_f64(f64::from(battery) / 1000.0)
                .bounds_f64(f64::from(floor) / 1000.0, f64::from(ceiling) / 1000.0)
                .editable(editable)
                .evidence(evidence.clone())
                .offsets(offsets)
                .encoding(if editable { Encoding::U32 } else { Encoding::None })
                .scale_i64(1000)
                .stored_units("mW")
                .experimental(true)
                .opt_in(true)
                .value_semantics(BATTERY_LIMIT_SEMANTICS)
                .extra("policy_indices", json!([ptable.tgp_index]))
                .writable_status_opt(if editable { None } else { Some("unsupported") })
                .reason(format!(
                    "experimental, opt-in: the TGP row's own limit (row bytes 30..33), which the driver requests only on battery; the running limit is the lowest request on the row, so the D-notifier levels and the platform can still hold it lower; kept between power_min_w (at least 1 W) and power_max_w, above which it has no effect; {TURING_BATTERY_RISK}"
                ))
                .build(),
        );
    }

    if levels.iter().all(|&v| v != 0) {
        let falling = levels.windows(2).all(|w| w[0] >= w[1]);
        for (i, &level) in DNOTIFIER_LEVELS.iter().enumerate() {
            let upper = if i == 0 { ceiling } else { levels[i - 1] };
            let lower = if i == 3 { floor } else { levels[i + 1] };
            let editable = writable && lower <= upper && falling;
            let offsets = if editable {
                table.copy_offsets(header + 14 + 4 * i, 4)?
            } else {
                Vec::new()
            };
            let ordering = editable.then(|| {
                (
                    "notebook-dnotifier".to_string(),
                    json_f64(f64::from(floor) / 1000.0),
                    json_f64(f64::from(ceiling) / 1000.0),
                )
            });
            let reason = if editable {
                format!(
                    "experimental, opt-in: the power limit of D-notifier level D{} (power header bytes {}..{}), which applies while the laptop's platform sets that level (on battery, or to protect the battery or the cooling); the levels stay falling from D2 to D5, between power_min_w (at least 1 W) and power_max_w; raising them removes part of the protection the platform asks for; {}",
                    level,
                    14 + 4 * i,
                    17 + 4 * i,
                    TURING_BATTERY_RISK
                )
            } else {
                "read-only: the stored D-notifier levels do not fall from D2 to D5".to_string()
            };
            result.push(
                field(
                    format!("power_dnotifier_d{level}_w"),
                    format!("D-notifier D{level} power limit"),
                    "W",
                )
                .current_f64(f64::from(levels[i]) / 1000.0)
                .bounds_f64(f64::from(lower) / 1000.0, f64::from(upper) / 1000.0)
                .editable(editable)
                .evidence(evidence.clone())
                .offsets(offsets)
                .encoding(if editable { Encoding::U32 } else { Encoding::None })
                .scale_i64(1000)
                .stored_units("mW")
                .experimental(true)
                .opt_in(true)
                .ordering_group_opt(ordering)
                .value_semantics(DNOTIFIER_SEMANTICS)
                .extra("dnotifier_level", json!(level))
                .writable_status_opt(if editable { None } else { Some("unsupported") })
                .reason(reason)
                .build(),
            );
        }
    }

    Ok(result)
}
