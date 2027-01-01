//! Advanced section resolvers: PERF_CF utilization controllers (`perf_cf_controllers`)
//! and LPWR idle power-gating features (`lpwr_features`).

use crate::editor::registry::common::{
    can_edit, copy_offsets_for, field, fxp_percent, is_blackwell, pack_u32, pack_u8, percent_fxp, LPWR_ENABLED_ENTRIES,
    LPWR_SWITCH_SEMANTICS, LPWR_TIME_SEMANTICS, PERF_CF_CONTROLLERS, PERF_CF_FXP_ONE, PERF_CF_HYSTERESIS_SEMANTICS,
    PERF_CF_JUMP_SEMANTICS, PERF_CF_SWITCH_KEY, PERF_CF_SWITCH_SEMANTICS, PERF_CF_TARGET_SEMANTICS,
};
use crate::editor::types::{Encoding, FieldBinding, LayoutEntry};
use crate::errors::{FormatResult, VbiosResult};
use crate::families::Family;
use crate::rom::image::{BiosImage, RomBackend};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const ADVANCED_SECTION: &str = "advanced";

const PERF_CF_TARGET_FLOOR_PCT: u32 = 10;
const PERF_CF_HYSTERESIS_UP: (u32, u32) = (1, 4);

const LEGACY_PERF_CF_STOCK_FRACTIONS: [(u32, u32); 5] =
    [(52, 0x0851), (55, 0x08CC), (58, 0x0947), (60, 0x0999), (80, 0x0CCC)];

fn perf_cf_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), PERF_CF controller and policy parsers, load validator and control handler",
        "observation": "each 57-byte controller entry is unpacked as 3b5d1b2d1b4d1b1d; for the utilization controllers (type 1 and its subclass type 5) bytes 3..6 become the target and 7..10 the jump threshold (FXP20.12, 0x1000 = 100 %) and bytes 20 and 21 the increase and decrease hysteresis counts; the validator run at load requires a target of 1..0x1000, a jump threshold of at most 0x1000 and nonzero hysteresis counts, and the runtime control handler sets exactly these fields, the two gains and one flag bit; each 10-byte policy entry is unpacked as 2b2d, its low nibble must be 1 and bit 7 is read as the policy's active flag; a per-chip flag can make GSP-RM skip the VBIOS controllers and what sets it on GB20x was not traced, so that these tables take effect on GB20x is not proven",
        "set_tested": false,
    })
}

fn perf_cf_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "observation": "every image stores 20 controller and 9 policy entries; policy 0 is active (0x81) and names controllers 0, 1, 2 and 13; controllers 0, 1 and 2 are the GPC, DRAM and video utilization controllers (clock domain bytes 0, 2 and 4) with targets of 40, 52 and 65 %, jump thresholds of 75, 64 and 85 %, increase hysteresis 1 and decrease hysteresis 9, 4 and 9 on every image; the notebook stores controller 0 as type 5; the controller header is 14 bytes on the RTX PRO 4000 SFF (6 elsewhere), where object 0x60 also covers the policy table header",
    })
}

fn legacy_perf_cf_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_tu10x.bin for Turing, gsp_ga10x.bin for Ampere and Ada), PERF_CF controller and policy parsers",
        "observation": "the controller parser of both firmware images reads the 6-byte header as 4b1w and each entry by its size: 23 bytes as 3b5d, 24..27 as 3b5d1b, 28..31 as 3b5d1b1d, 32..40 as 3b5d1b2d, 41..53 as 3b5d1b2d1b2d and longer ones as on GB20x; the 3b5d part (type nibble, target and jump threshold at bytes 3 and 7, gains, clock domain at byte 19 and the increase and decrease hysteresis counts at bytes 20 and 21) is the same in every size, and the type 1 (utilization) decoder that unpacks it is the GB20x one in both images (the type 5 subclass was traced in gsp_ga10x.bin only, so Turing accepts type 1 alone); policy entries are read as on GB20x; whether a per-chip flag makes GSP-RM skip the VBIOS controllers on these chips was not traced, so that these tables take effect is not proven",
        "set_tested": false,
    })
}

fn legacy_perf_cf_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Turing, Ampere and Ada VBIOS corpus",
        "observation": "every image stores 8 or 12 controllers (entries of 24 or 28 bytes on Turing, 24, 32 or 49 on Ampere, 49 on Ada) and 8 or 9 policies; policy 0 is active (0x81) and names controllers 0, 1 and 2, utilization controllers (type 1) whose byte 19 is 0, 2 and 5, the GPC, DRAM and VID rows of the clocks table, with increase hysteresis 1 and decrease hysteresis 9, 4 and 9 on every image; targets and jump thresholds vary per product: GPC 40 % with 55 to 75 %, DRAM 40 to 65 % with 55 to 80 %, VID 60 to 75 % with 80 to 90 % (40/75, 65/80 and 65/85 % on every Ada image)",
    })
}

const PERF_CF_POLICY_UNRECOGNIZED_REASON: &str = "read-only: policy entry 0 of the PERF_CF policy table is not the reviewed utilization policy (type nibble 1, naming controllers 0, 1 and 2)";
const PERF_CF_CONTROLLER_UNRECOGNIZED_REASON: &str = "read-only: this PERF_CF controller is not the reviewed utilization controller (type 1, or its subclass type 5 except on Turing, its clock domain, a target below its jump threshold and nonzero hysteresis counts)";
const PERF_CF_GATE: &str = "editable only while the utilization policy is on (stored or in the same edit)";
const PERF_CF_UNPROVEN: &str = "that the driver uses these tables on GB20x is not proven; not hardware-tested";
const LEGACY_PERF_CF_UNPROVEN: &str =
    "that the driver uses these tables on Turing, Ampere and Ada is not proven; not hardware-tested";

fn percent_layout(raw: u32, low: u32, high: u32, copies: usize, fractions: &[(u32, u32)]) -> Vec<LayoutEntry> {
    let mut exact: BTreeMap<u32, u32> = fractions.iter().copied().collect();
    exact.insert(fxp_percent(raw), raw);
    (low..=high)
        .map(|p| {
            let frac = exact.get(&p).copied().unwrap_or_else(|| percent_fxp(p));
            (i64::from(p), vec![pack_u32(frac); copies])
        })
        .collect()
}

fn stock_multiple(stock: u32, current: u32) -> (u32, u32) {
    (stock.div_ceil(2).min(current), (4 * stock).max(current))
}

struct PerfCfControllerView {
    controller_type: u8,
    target_raw: u32,
    jump_raw: u32,
    domain: u8,
    hysteresis_up: u8,
    hysteresis_down: u8,
    target_offset: usize,
    jump_offset: usize,
    hysteresis_up_offset: usize,
    hysteresis_down_offset: usize,
}

struct PerfCfPolicy0View {
    offset: usize,
    flags: u8,
    kind: u8,
    active: bool,
    controllers: u32,
}

/// Advanced PERF_CF utilization policy switch and controller thresholds (`perf_cf_*`).
pub fn perf_cf_controllers(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let (policy, controllers) = match parser {
        RomBackend::Blackwell(bw) => {
            let Some(tables) = bw.perf_cf()? else {
                return Ok(Vec::new());
            };
            let p0 = tables.policies.entries[0];
            let p = PerfCfPolicy0View {
                offset: p0.offset,
                flags: p0.flags,
                kind: p0.kind,
                active: p0.active,
                controllers: p0.controllers,
            };
            let c: Vec<PerfCfControllerView> = tables
                .controllers
                .entries
                .into_iter()
                .map(|e| PerfCfControllerView {
                    controller_type: e.controller_type,
                    target_raw: e.target_raw,
                    jump_raw: e.jump_raw,
                    domain: e.domain,
                    hysteresis_up: e.hysteresis_up,
                    hysteresis_down: e.hysteresis_down,
                    target_offset: e.target_offset,
                    jump_offset: e.jump_offset,
                    hysteresis_up_offset: e.hysteresis_up_offset,
                    hysteresis_down_offset: e.hysteresis_down_offset,
                })
                .collect();
            (p, c)
        }
        RomBackend::Table(tbl) => {
            let Some(tables) = tbl.perf_cf()? else {
                return Ok(Vec::new());
            };
            let p0 = &tables.policies.entries[0];
            let p = PerfCfPolicy0View {
                offset: p0.offset,
                flags: p0.flags,
                kind: p0.kind,
                active: p0.active,
                controllers: p0.controllers,
            };
            let c: Vec<PerfCfControllerView> = tables
                .controllers
                .entries
                .into_iter()
                .map(|e| PerfCfControllerView {
                    controller_type: e.controller_type,
                    target_raw: e.target_raw,
                    jump_raw: e.jump_raw,
                    domain: e.domain,
                    hysteresis_up: e.hysteresis_up,
                    hysteresis_down: e.hysteresis_down,
                    target_offset: e.target_offset,
                    jump_offset: e.jump_offset,
                    hysteresis_up_offset: e.hysteresis_up_offset,
                    hysteresis_down_offset: e.hysteresis_down_offset,
                })
                .collect();
            (p, c)
        }
    };

    let blackwell = is_blackwell(parser);
    let (evidence, unproven, names): (Vec<Value>, &str, BTreeMap<u8, String>) = if blackwell {
        let mut map = BTreeMap::new();
        for &(_, _, name, domain, _, _, _) in PERF_CF_CONTROLLERS {
            map.insert(domain, name.to_string());
        }
        (
            vec![perf_cf_firmware_evidence(), perf_cf_corpus_evidence()],
            PERF_CF_UNPROVEN,
            map,
        )
    } else {
        let map = match parser {
            RomBackend::Table(tbl) => tbl
                .clock_ranges()
                .map(|rows| rows.into_iter().map(|r| (r.row as u8, r.domain)).collect())
                .unwrap_or_default(),
            RomBackend::Blackwell(_) => unreachable!(),
        };
        (
            vec![legacy_perf_cf_firmware_evidence(), legacy_perf_cf_corpus_evidence()],
            LEGACY_PERF_CF_UNPROVEN,
            map,
        )
    };

    let turing_only = matches!(parser, RomBackend::Table(t) if t.family() == Family::Turing);
    let writable = can_edit(image, parser);
    let policy_ok = policy.kind == 1 && (policy.controllers & 0b111) == 0b111;
    let switch_editable = policy_ok && writable;
    let flags = policy.flags;
    let switch_offsets = copy_offsets_for(parser, policy.offset, 1)?;
    let switch_layout = vec![
        (0i64, vec![pack_u8(flags & 0x7F); switch_offsets.len()]),
        (1i64, vec![pack_u8(flags | 0x80); switch_offsets.len()]),
    ];
    let switch_reason = if policy_ok {
        format!(
            "experimental: bit 7 (active) of PERF_CF policy entry 0, the utilization policy that raises and lowers the GPC, DRAM and video clocks with load through controllers 0..2; off is expected to stop that scaling (inferred); the other bits stay as stored, and the targets, jump thresholds and hysteresis counts of controllers 0..2 are editable only while it is on; {unproven}"
        )
    } else {
        PERF_CF_POLICY_UNRECOGNIZED_REASON.to_string()
    };

    let mut result = vec![field(PERF_CF_SWITCH_KEY, "Utilization clock policy", "flag")
        .current_i64(if policy.active { 1 } else { 0 })
        .bounds_opt_i64(switch_editable.then_some(0), switch_editable.then_some(1))
        .editable(switch_editable)
        .evidence(evidence.clone())
        .offsets(if switch_editable { switch_offsets } else { Vec::new() })
        .encoding(if switch_editable { Encoding::U8 } else { Encoding::None })
        .scale_i64(1)
        .layout(if switch_editable { switch_layout } else { Vec::new() })
        .writable_status_opt(if switch_editable { None } else { Some("unsupported") })
        .experimental(true)
        .section(ADVANCED_SECTION)
        .value_semantics(PERF_CF_SWITCH_SEMANTICS)
        .extra("perf_cf_policy", json!(0))
        .extra("perf_cf_controllers", json!([0, 1, 2]))
        .reason(switch_reason)
        .build()];

    for &(index, part, name, _, stock_down, stock_target, stock_jump) in PERF_CF_CONTROLLERS {
        let entry = &controllers[index];
        let target = fxp_percent(entry.target_raw);
        let jump = fxp_percent(entry.jump_raw);
        let kind_ok = if turing_only {
            entry.controller_type == 1
        } else {
            entry.controller_type == 1 || entry.controller_type == 5
        };
        let recognized = kind_ok
            && names.get(&entry.domain).map(String::as_str) == Some(name)
            && entry.target_raw > 0
            && entry.jump_raw <= PERF_CF_FXP_ONE
            && target < jump
            && entry.hysteresis_up != 0
            && entry.hysteresis_down != 0;
        let reason: Option<&str> = if recognized && policy_ok {
            None
        } else if policy_ok {
            Some(PERF_CF_CONTROLLER_UNRECOGNIZED_REASON)
        } else {
            Some(PERF_CF_POLICY_UNRECOGNIZED_REASON)
        };
        let editable = reason.is_none() && writable;
        let group = format!("perf-cf-{part}");
        let floor = PERF_CF_TARGET_FLOOR_PCT.min(target);
        let target_offsets = copy_offsets_for(parser, entry.target_offset, 4)?;
        let jump_offsets = copy_offsets_for(parser, entry.jump_offset, 4)?;
        let bw_target_frac = [(fxp_percent(stock_target), stock_target)];
        let bw_jump_frac = [(fxp_percent(stock_jump), stock_jump)];
        let target_fractions: &[(u32, u32)] = if blackwell {
            &bw_target_frac
        } else {
            &LEGACY_PERF_CF_STOCK_FRACTIONS
        };
        let jump_fractions: &[(u32, u32)] = if blackwell {
            &bw_jump_frac
        } else {
            &LEGACY_PERF_CF_STOCK_FRACTIONS
        };
        let target_layout = percent_layout(
            entry.target_raw,
            floor,
            99.max(target),
            target_offsets.len(),
            target_fractions,
        );
        let jump_layout = percent_layout(
            entry.jump_raw,
            (floor + 1).min(jump),
            100.max(jump),
            jump_offsets.len(),
            jump_fractions,
        );

        let mut target_builder = field(
            format!("perf_cf_{part}_target_pct"),
            format!("{name} utilization target"),
            "%",
        )
        .current_i64(i64::from(target))
        .bounds_opt_i64(
            editable.then_some(i64::from(floor)),
            editable.then_some(i64::from(jump) - 1),
        )
        .editable(editable)
        .evidence(evidence.clone())
        .offsets(if editable { target_offsets } else { Vec::new() })
        .encoding(if editable { Encoding::U32 } else { Encoding::None })
        .scale_i64(1)
        .layout(if editable { target_layout } else { Vec::new() })
        .stored_units("FXP20.12 fraction")
        .value_semantics(PERF_CF_TARGET_SEMANTICS)
        .writable_status_opt(if editable { None } else { Some("unsupported") })
        .extra("stored_raw", json!(entry.target_raw));
        if blackwell {
            target_builder = target_builder.extra("stock", json!(fxp_percent(stock_target)));
        }
        target_builder = target_builder
            .experimental(true)
            .section(ADVANCED_SECTION)
            .depends_on(PERF_CF_SWITCH_KEY, json!(1))
            .extra("perf_cf_controller", json!(index))
            .extra("clock_domain", json!(name))
            .reason(match reason {
                Some(r) => r.to_string(),
                None => format!(
                    "experimental: the {name} utilization target of PERF_CF controller {index} (FXP20.12 at entry byte 3, shown in whole percent; the stored fraction is kept while the percent is unchanged): the load the driver keeps the {name} clock near; lower raises the clock sooner at partial load (more power and heat), higher keeps it lower (inferred); {PERF_CF_TARGET_FLOOR_PCT} % up to 1 % below the jump threshold; {PERF_CF_GATE}; {unproven}"
                ),
            });
        if editable {
            target_builder = target_builder.ordering_group(&group, json!(floor), json!(99.max(target)));
        }
        result.push(target_builder.build());

        let mut jump_builder = field(
            format!("perf_cf_{part}_jump_pct"),
            format!("{name} jump threshold"),
            "%",
        )
        .current_i64(i64::from(jump))
        .bounds_opt_i64(
            editable.then_some(i64::from(target) + 1),
            editable.then_some(i64::from(100.max(jump))),
        )
        .editable(editable)
        .evidence(evidence.clone())
        .offsets(if editable { jump_offsets } else { Vec::new() })
        .encoding(if editable { Encoding::U32 } else { Encoding::None })
        .scale_i64(1)
        .layout(if editable { jump_layout } else { Vec::new() })
        .stored_units("FXP20.12 fraction")
        .value_semantics(PERF_CF_JUMP_SEMANTICS)
        .writable_status_opt(if editable { None } else { Some("unsupported") })
        .extra("stored_raw", json!(entry.jump_raw));
        if blackwell {
            jump_builder = jump_builder.extra("stock", json!(fxp_percent(stock_jump)));
        }
        jump_builder = jump_builder
            .experimental(true)
            .section(ADVANCED_SECTION)
            .depends_on(PERF_CF_SWITCH_KEY, json!(1))
            .extra("perf_cf_controller", json!(index))
            .extra("clock_domain", json!(name))
            .reason(match reason {
                Some(r) => r.to_string(),
                None => format!(
                    "experimental: the {name} jump threshold of PERF_CF controller {index} (FXP20.12 at entry byte 7, whole percent): above this load the driver is expected to raise the clock at once instead of in steps (inferred); 1 % above the target up to 100 %, the most the driver accepts; {PERF_CF_GATE}; {unproven}"
                ),
            });
        if editable {
            jump_builder = jump_builder.ordering_group(&group, json!((floor + 1).min(jump)), json!(100.max(jump)));
        }
        result.push(jump_builder.build());

        let (low_down, high_down) = stock_multiple(u32::from(stock_down), u32::from(entry.hysteresis_down));
        let hyst_down_offsets = if editable {
            copy_offsets_for(parser, entry.hysteresis_down_offset, 1)?
        } else {
            Vec::new()
        };
        result.push(
            field(
                format!("perf_cf_{part}_hysteresis_down"),
                format!("{name} clock-down hysteresis"),
                "samples",
            )
            .current_i64(i64::from(entry.hysteresis_down))
            .bounds_opt_i64(editable.then_some(i64::from(low_down)), editable.then_some(i64::from(high_down)))
            .editable(editable)
            .evidence(evidence.clone())
            .offsets(hyst_down_offsets)
            .encoding(if editable { Encoding::U8 } else { Encoding::None })
            .scale_i64(1)
            .stored_units("samples")
            .value_semantics(PERF_CF_HYSTERESIS_SEMANTICS)
            .writable_status_opt(if editable { None } else { Some("unsupported") })
            .extra("stock", json!(stock_down))
            .experimental(true)
            .section(ADVANCED_SECTION)
            .depends_on(PERF_CF_SWITCH_KEY, json!(1))
            .extra("perf_cf_controller", json!(index))
            .extra("clock_domain", json!(name))
            .reason(match reason {
                Some(r) => r.to_string(),
                None => format!(
                    "experimental: the decrease hysteresis count of the {name} PERF_CF controller {index} (entry byte 21, samples, inferred): how long the load stays below the target before the clock steps down; higher keeps clocks up longer, lower drops them sooner and may stutter; {low_down}..{high_down} (0.5x to 4x the stock {stock_down}); {PERF_CF_GATE}; {unproven}"
                ),
            })
            .build(),
        );

        let low_up = PERF_CF_HYSTERESIS_UP.0.min(u32::from(entry.hysteresis_up));
        let high_up = PERF_CF_HYSTERESIS_UP.1.max(u32::from(entry.hysteresis_up));
        let hyst_up_offsets = if editable {
            copy_offsets_for(parser, entry.hysteresis_up_offset, 1)?
        } else {
            Vec::new()
        };
        result.push(
            field(
                format!("perf_cf_{part}_hysteresis_up"),
                format!("{name} clock-up hysteresis"),
                "samples",
            )
            .current_i64(i64::from(entry.hysteresis_up))
            .bounds_opt_i64(editable.then_some(i64::from(low_up)), editable.then_some(i64::from(high_up)))
            .editable(editable)
            .evidence(evidence.clone())
            .offsets(hyst_up_offsets)
            .encoding(if editable { Encoding::U8 } else { Encoding::None })
            .scale_i64(1)
            .stored_units("samples")
            .value_semantics(PERF_CF_HYSTERESIS_SEMANTICS)
            .writable_status_opt(if editable { None } else { Some("unsupported") })
            .extra("stock", json!(1))
            .experimental(true)
            .section(ADVANCED_SECTION)
            .depends_on(PERF_CF_SWITCH_KEY, json!(1))
            .extra("perf_cf_controller", json!(index))
            .extra("clock_domain", json!(name))
            .reason(match reason {
                Some(r) => r.to_string(),
                None => format!(
                    "experimental: the increase hysteresis count of the {name} PERF_CF controller {index} (entry byte 20, samples, inferred): how long the load stays above the target before the clock steps up; 1..4 (stock 1); {PERF_CF_GATE}; {unproven}"
                ),
            })
            .build(),
        );
    }

    Ok(result)
}

// ---------------------------------------------------------------------------
// LPWR idle power-gating features (`lpwr_features`)
// ---------------------------------------------------------------------------

struct LpwrSwitchSpec {
    key: &'static str,
    name: &'static str,
    label: &'static str,
    effect: &'static str,
}

const LPWR_SWITCHES: [LpwrSwitchSpec; 8] = [
    LpwrSwitchSpec {
        key: "lpwr_gr_power_gating",
        name: "gr_pg",
        label: "GR power gating",
        effect: "Off keeps the graphics engine powered at idle",
    },
    LpwrSwitchSpec {
        key: "lpwr_mscg",
        name: "ms",
        label: "Memory system clock gating (MSCG)",
        effect: "Off keeps the memory system clocks running at idle",
    },
    LpwrSwitchSpec {
        key: "lpwr_nvdec_gating",
        name: "nvdec",
        label: "NVDEC power gating",
        effect: "Off keeps the video decoder powered while idle",
    },
    LpwrSwitchSpec {
        key: "lpwr_nvenc_gating",
        name: "nvenc",
        label: "NVENC power gating",
        effect: "Off keeps the video encoder powered while idle",
    },
    LpwrSwitchSpec {
        key: "lpwr_ofa_gating",
        name: "ofa",
        label: "OFA power gating",
        effect: "Off keeps the optical flow engine powered while idle",
    },
    LpwrSwitchSpec {
        key: "lpwr_nvjpg_gating",
        name: "nvjpg",
        label: "NVJPG power gating",
        effect: "Off keeps the JPEG engine powered while idle",
    },
    LpwrSwitchSpec {
        key: "lpwr_difr",
        name: "difr",
        label: "DIFR",
        effect: "Off may help with flicker or idle oddities on a static desktop (inferred)",
    },
    LpwrSwitchSpec {
        key: "lpwr_gr_rail_gating",
        name: "gr_rg",
        label: "GR rail gating",
        effect: "Off keeps the GR rail powered at idle",
    },
];

fn lpwr_disabled_values(family: &str, name: &str) -> Option<&'static [u32]> {
    match (family, name) {
        ("gb20x", "gr_pg") => Some(&[0xFFFF_FE00]),
        ("gb20x", "ms") => Some(&[0xFFFF_F000]),
        ("gb20x", "difr") => Some(&[0xFFFF_F800]),
        ("gb20x", "nvdec" | "nvenc" | "ofa" | "nvjpg") => Some(&[]),
        ("ampere" | "ada", "gr_pg") => Some(&[0xFFFF_FF80, 0xFFFF_FFC0]),
        ("ampere" | "ada", "ms") => Some(&[0xFFFF_FC00]),
        _ => None,
    }
}

fn lpwr_stock_indices(name: &str, device: u16) -> Option<&'static [usize]> {
    match name {
        "gr_rg" => match device {
            0x2C33 | 0x2C31 | 0x2235 => Some(&[0]),
            0x2C59 | 0x2C18 => Some(&[0, 1, 2]),
            0x2204 | 0x2206 | 0x2208 | 0x220A | 0x2230..=0x2233 => Some(&[0, 1]),
            _ => None,
        },
        "difr" => match device {
            0x26B1 | 0x26B2 | 0x2730 | 0x27B1 | 0x27B2 | 0x28B0 | 0x2705 | 0x2803 | 0x2805 | 0x2882 | 0x27E0
            | 0x2860 | 0x28A0 | 0x28E1 => Some(&[0]),
            _ => None,
        },
        "gr_pg" => match device {
            0x1E02 | 0x1E07 | 0x1E30 | 0x1E81 | 0x1E84 | 0x1E87 | 0x1F06 | 0x1F07 | 0x1F08 => Some(&[0, 1, 4]),
            0x1E90 | 0x1E91 | 0x1E93 | 0x1F10 | 0x1F11 | 0x1F82 | 0x1F83 | 0x2182 | 0x2184 | 0x2187 | 0x2191
            | 0x21C4 => Some(&[0, 1, 3, 4]),
            _ => None,
        },
        "ms" => match device {
            0x1E02 | 0x1E07 | 0x1E30 | 0x1E81 | 0x1E84 | 0x1E87 | 0x1F06 | 0x1F07 | 0x1F08 | 0x1E90 | 0x1E91
            | 0x1E93 | 0x1F10 | 0x1F11 | 0x1F82 | 0x1F83 | 0x2182 | 0x2184 | 0x2187 | 0x2191 | 0x21C4 => Some(&[0, 1]),
            _ => None,
        },
        _ => None,
    }
}

fn lpwr_stock_forms(name: &str) -> &'static [u32] {
    match name {
        "gr_rg" => &[0xFE],
        "difr" => &[0xFFFF_FFFE, 0xFFFF_FFEE],
        "gr_pg" => &[0xFFFF_FFEE, 0xFFFF_FFE6, 0xFFFF_FFE4],
        "ms" => &[0xFFFF_FFFC, 0xFFFF_FFEC],
        _ => &[],
    }
}

fn lpwr_enabled_entry_table(family: &str, name: &str) -> bool {
    match family {
        "gb20x" | "ampere" => name == "gr_rg",
        "ada" => matches!(name, "gr_rg" | "difr"),
        "turing" => matches!(name, "gr_pg" | "ms"),
        _ => false,
    }
}

struct LpwrTimeSpec {
    key: &'static str,
    table: &'static str,
    header_offset: usize,
    switch: &'static str,
    units: &'static str,
    multiplier: u32,
    stocks: &'static [(&'static str, u32)],
    label: &'static str,
}

const LPWR_TIMES: [LpwrTimeSpec; 4] = [
    LpwrTimeSpec {
        key: "lpwr_difr_dfpr_idle_ms",
        table: "difr",
        header_offset: 5,
        switch: "lpwr_difr",
        units: "ms",
        multiplier: 1,
        stocks: &[("gb20x", 1000), ("ada", 1000)],
        label: "DIFR DFPR idle time",
    },
    LpwrTimeSpec {
        key: "lpwr_difr_sw_asr_idle_us",
        table: "difr",
        header_offset: 7,
        switch: "lpwr_difr",
        units: "us",
        multiplier: 1,
        stocks: &[("gb20x", 15), ("ada", 15)],
        label: "DIFR SW-ASR idle time",
    },
    LpwrTimeSpec {
        key: "lpwr_difr_cg_idle_us",
        table: "difr",
        header_offset: 9,
        switch: "lpwr_difr",
        units: "us",
        multiplier: 1,
        stocks: &[("gb20x", 15), ("ada", 15)],
        label: "DIFR clock gating idle time",
    },
    LpwrTimeSpec {
        key: "lpwr_gr_rail_gating_idle_us",
        table: "gr_rg",
        header_offset: 5,
        switch: "lpwr_gr_rail_gating",
        units: "us",
        multiplier: 10,
        stocks: &[("gb20x", 50), ("ampere", 500), ("ada", 500)],
        label: "GR rail gating idle time",
    },
];

fn lpwr_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), LPWR VBIOS initialization and table parsers",
        "observation": "the LPWR initialization checks each table version (0x10) and parses every entry; an entry whose enable bit (bit 0) is clear is skipped, for GR power gating, MSCG, GR rail gating, DIFR and NVDEC/NVENC/OFA/NVJPG power gating; the DIFR header words at +5 (DFPR, times 1000), +7 (SW-ASR) and +9 (clock gating) and the GR rail gating word at +5 (times 10) are copied without conditions into the idle thresholds of their controllers, which become counter cycles as frequency x time / 1e6, so their unit is most likely microseconds (inferred)",
        "set_tested": false,
    })
}

fn lpwr_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "observation": "each table has the same version, header and entry sizes and five entries on every image; GR power gating is enabled on entries 0 and 1 (also 2 on the RTX 5080, RTX 5070 Ti, RTX PRO 4000 SFF and the RTX 5050, 5080 and 5090 Laptop GPUs), MSCG on entries 0..2 (0..1 on the RTX PRO 6000 Workstation, RTX 5070 and RTX 5060 Ti), NVDEC/NVENC/OFA/NVJPG on every entry and DIFR on entry 0; disabled GR, MSCG and DIFR entries store 0xfffffe00, 0xfffff000 and 0xfffff800; GR rail gating is enabled only on the RTX PRO 4000 SFF (entry 0) and the RTX 5080 and 5090 Laptop GPUs (entries 0..2; every LPWR table of these two laptops is byte-identical); disabled GR rail gating entries store 0xfc (0x0c on entries 0..1 of the RTX 5050 Laptop GPU), or 0xfe (an enabled entry switched off) on entry 0 of the RTX 5090 and entries 0..1 of the RTX 5080 and 5070 Ti; the DIFR words store 1000, 15 and 15 and the GR rail gating word 50 on every image",
    })
}

fn legacy_lpwr_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_tu10x.bin for Turing, gsp_ga10x.bin for Ampere and Ada), LPWR VBIOS initialization and table parsers",
        "observation": "the GB20x LPWR initialization: each table must have version 0x10 and at most 5 entries, and an entry whose enable bit (bit 0 of its first word) is clear is skipped; GR power gating entries are read as 1d1b (5 bytes, as on GB20x), MSCG entries of 15 bytes as 1d2w1b3w (16 bytes: 1d2w1b3w1b), a 9-byte GR rail gating header as 5b2w (12 bytes: 5b2w3b), whose word at +5 goes times 10 into the GR rail gating idle threshold in both sizes, and DIFR entries of 17 bytes as 1d1b6w (18 bytes: 1d1b6w1b) after the GB20x header (words at +5 times 1000, +7 and +9); the gsp_tu10x.bin parsers of GR power gating and MSCG read the same formats and the same enable bit",
        "set_tested": false,
    })
}

fn legacy_lpwr_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Turing, Ampere and Ada VBIOS corpus",
        "observation": "GR power gating (10-byte header, five 5-byte entries) and MSCG (7-byte header, five 15-byte entries) on every image, GR rail gating (9-byte header, five 1-byte entries) on every Ampere and Ada image, DIFR (11-byte header, five 17-byte entries) on every Ada image; GR power gating is enabled on entries 0, 1 and 4 (also 3 on the laptop chips, TU116 and TU117) on Turing, on 0 and 1 (also 3 on most images) on Ampere and on 0..2 on Ada (two RTX 4090 images: 0, 1 and 3, entry 2 stored like an enabled entry switched off); MSCG on entries 0 and 1 (entry 0 alone on one Ampere image); GR rail gating on entries 0 and 1 of the GA102 RTX 3080/3090 and RTX A4500..A6000 images and entry 0 of an A40 image, on no Ada image; DIFR entry 0 on 14 of the 25 Ada images; disabled Ampere and Ada GR power gating entries store 0xffffff80 or 0xffffffc0 and MSCG entries 0xfffffc00, while disabled Turing GR power gating and MSCG entries, GR rail gating entries (0xfe) and Ada DIFR entries (0xfffffffe, 0xffffffee) store what an enabled entry stores with bit 0 cleared; the DIFR words store 1000, 15 and 15 and the GR rail gating word 500 on every image",
    })
}

const LPWR_MIXED_REASON: &str =
    "read-only: the entries this switch covers are neither all enabled nor all disabled on this image";
const LPWR_GR_RG_UNRECOGNIZED_REASON: &str = "read-only: a GR rail gating entry this product enables in stock does not store the reviewed value (0xff, or 0xfe when switched off)";
const LPWR_STOCK_UNRECOGNIZED_REASON: &str =
    "read-only: an entry of this feature that this product enables in stock does not store a reviewed value";
const LPWR_GR_RG_ENABLED_UNRECOGNIZED_REASON: &str =
    "read-only: a GR rail gating entry this image enables does not store the reviewed value (0xff)";
const LPWR_ENABLED_UNRECOGNIZED_REASON: &str =
    "read-only: an entry of this feature that this image enables does not store a reviewed value";
const LPWR_TABLE_UNREVIEWED_REASON: &str =
    "read-only: this feature is enabled on this image, but no reviewed image of this GPU family has this table";
const LPWR_TIME_SWITCH_REASON: &str = "read-only: the switch this idle time belongs to is read-only on this image";
const LPWR_UNTESTED: &str = "acts only at idle or light load (inferred); low idle times save more power but can cause stutter or, rarely, a black screen at idle; not hardware-tested";

#[derive(Clone, Copy)]
struct LpwrEntryView {
    index: usize,
    offset: usize,
    value: u32,
}

struct LpwrTableView {
    offset: usize,
    format: String,
    entries: Vec<LpwrEntryView>,
}

fn load_lpwr_table(parser: &RomBackend, name: &str) -> FormatResult<Option<LpwrTableView>> {
    match parser {
        RomBackend::Blackwell(bw) => Ok(bw.lpwr_table(name)?.map(|t| LpwrTableView {
            offset: t.offset,
            format: t.format,
            entries: t
                .entries
                .into_iter()
                .map(|e| LpwrEntryView {
                    index: e.index,
                    offset: e.offset,
                    value: e.value,
                })
                .collect(),
        })),
        RomBackend::Table(tbl) => Ok(tbl.lpwr_table(name)?.map(|t| LpwrTableView {
            offset: t.offset,
            format: t.format,
            entries: t
                .entries
                .into_iter()
                .map(|e| LpwrEntryView {
                    index: e.index,
                    offset: e.offset,
                    value: e.value,
                })
                .collect(),
        })),
    }
}

fn lpwr_covered(
    device: u16,
    family: &str,
    name: &str,
    table: &LpwrTableView,
) -> (Vec<LpwrEntryView>, Option<&'static str>, bool) {
    let entries = &table.entries;
    if let Some(disabled) = lpwr_disabled_values(family, name) {
        let slice = if name == "difr" {
            &entries[..1.min(entries.len())]
        } else {
            entries
        };
        let covered = slice
            .iter()
            .copied()
            .filter(|e| !disabled.contains(&(e.value & !1)))
            .collect();
        return (covered, None, false);
    }
    let gr_rg = name == "gr_rg";
    let forms = lpwr_stock_forms(name);
    if let Some(stock) = lpwr_stock_indices(name, device) {
        let covered: Vec<LpwrEntryView> = stock.iter().filter_map(|&i| entries.get(i).copied()).collect();
        if covered.len() != stock.len() || covered.iter().any(|e| !forms.contains(&(e.value & !1))) {
            let reason = if gr_rg {
                LPWR_GR_RG_UNRECOGNIZED_REASON
            } else {
                LPWR_STOCK_UNRECOGNIZED_REASON
            };
            return (covered, Some(reason), false);
        }
        return (covered, None, false);
    }
    let covered: Vec<LpwrEntryView> = entries.iter().copied().filter(|e| (e.value & 1) != 0).collect();
    if !covered.is_empty() && !lpwr_enabled_entry_table(family, name) {
        return (covered, Some(LPWR_TABLE_UNREVIEWED_REASON), true);
    }
    if covered.iter().any(|e| !forms.contains(&(e.value & !1))) {
        let reason = if gr_rg {
            LPWR_GR_RG_ENABLED_UNRECOGNIZED_REASON
        } else {
            LPWR_ENABLED_UNRECOGNIZED_REASON
        };
        return (covered, Some(reason), true);
    }
    (covered, None, true)
}

fn pack_lpwr(encoding: Encoding, value: u32) -> Vec<u8> {
    match encoding {
        Encoding::U8 => pack_u8(value as u8),
        Encoding::U32 => pack_u32(value),
        Encoding::U16 => (value as u16).to_le_bytes().to_vec(),
        _ => unreachable!("LPWR table formats are <B, <H, or <I"),
    }
}

/// Advanced LPWR power-gating switches and idle timers (`lpwr_*`).
pub fn lpwr_features(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let (blackwell, family, device) = match parser {
        RomBackend::Blackwell(bw) => (true, "gb20x", bw.legacy.device),
        RomBackend::Table(tbl) => (false, tbl.family().as_str(), tbl.legacy().device),
    };
    let evidence = if blackwell {
        vec![lpwr_firmware_evidence(), lpwr_corpus_evidence()]
    } else {
        vec![legacy_lpwr_firmware_evidence(), legacy_lpwr_corpus_evidence()]
    };
    let writable = can_edit(image, parser);

    let mut result = Vec::new();
    let mut switches: BTreeMap<&'static str, bool> = BTreeMap::new();
    let mut tables: BTreeMap<&'static str, LpwrTableView> = BTreeMap::new();

    for spec in &LPWR_SWITCHES {
        let Some(table) = load_lpwr_table(parser, spec.name)? else {
            continue;
        };
        let (covered, covered_reason, structural) = lpwr_covered(device, family, spec.name, &table);
        if covered.is_empty() {
            continue;
        }
        let bits: BTreeSet<u32> = covered.iter().map(|e| e.value & 1).collect();
        let state = if bits.len() == 1 && bits.contains(&1) {
            Some(1i64)
        } else if bits.len() == 1 && bits.contains(&0) {
            Some(0i64)
        } else {
            None
        };
        let reason = covered_reason.or(if state.is_none() { Some(LPWR_MIXED_REASON) } else { None });
        let editable = reason.is_none() && writable;
        switches.insert(spec.key, editable);

        let encoding = Encoding::parse(&table.format).expect("valid LPWR table encoding");
        let width = encoding.byte_size();
        let mut groups = Vec::with_capacity(covered.len());
        for e in &covered {
            groups.push(copy_offsets_for(parser, e.offset, width)?);
        }
        let mut off_chunks = Vec::new();
        let mut on_chunks = Vec::new();
        for (e, g) in covered.iter().zip(groups.iter()) {
            let off_bytes = pack_lpwr(encoding, e.value & !1);
            let on_bytes = pack_lpwr(encoding, e.value | 1);
            for _ in g {
                off_chunks.push(off_bytes.clone());
                on_chunks.push(on_bytes.clone());
            }
        }
        let offsets: Vec<usize> = groups.into_iter().flatten().collect();
        let layout = vec![(0i64, off_chunks), (1i64, on_chunks)];
        let indices = covered
            .iter()
            .map(|e| e.index.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let coverage = if structural {
            format!(
                "experimental: bit 0 (enable) of the {} entries this image enables (entries {indices} of its LPWR table; this product is not among the reviewed ones, and here an entry shipped disabled stores what an enabled entry stores switched off, so the switch covers the entries enabled in this image); 0 (Off) clears it, so the driver skips them, and 1 (Stock) keeps it set; every other bit and entry stays as stored; a copy saved with Off enables none of them and no longer shows this switch, so keep the original ROM to go back; ",
                spec.label
            )
        } else {
            format!(
                "experimental: bit 0 (enable) of the {} entries this image enables in stock (entries {indices} of its LPWR table); 0 (Off) clears it, so the driver skips them, and 1 (Stock) sets it again; every other bit and entry stays as stored; ",
                spec.label
            )
        };
        let final_reason = match reason {
            Some(r) => r.to_string(),
            None => format!(
                "{coverage}{}, at a little more idle power; {LPWR_UNTESTED}",
                spec.effect
            ),
        };
        let entry_indices: Vec<usize> = covered.iter().map(|e| e.index).collect();
        let mut builder = field(spec.key, spec.label, "flag")
            .current_opt_i64(state)
            .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
            .editable(editable)
            .evidence(evidence.clone())
            .offsets(if editable { offsets } else { Vec::new() })
            .encoding(if editable { encoding } else { Encoding::None })
            .scale_i64(1)
            .layout(if editable { layout } else { Vec::new() })
            .writable_status_opt(if editable { None } else { Some("unsupported") })
            .experimental(true)
            .section(ADVANCED_SECTION)
            .extra("switch", json!("stock-off"))
            .value_semantics(LPWR_SWITCH_SEMANTICS)
            .extra("lpwr_table", json!(spec.name))
            .extra("lpwr_entries", json!(entry_indices))
            .reason(final_reason);
        if structural {
            builder = builder.extra("lpwr_coverage", json!(LPWR_ENABLED_ENTRIES));
        }
        result.push(builder.build());
        tables.insert(spec.name, table);
    }

    let b = parser.blob();
    for spec in &LPWR_TIMES {
        let Some(&editable) = switches.get(spec.switch) else {
            continue;
        };
        let Some(&(_, stock)) = spec.stocks.iter().find(|&&(f, _)| f == family) else {
            continue;
        };
        let table = &tables[spec.table];
        let offset = table.offset + spec.header_offset;
        let stored = u32::from(u16::from_le_bytes([b[offset], b[offset + 1]]));
        let (low, high) = stock_multiple(stock, stored);
        let mult = spec.multiplier;
        let stored_units = if mult == 1 {
            spec.units.to_string()
        } else {
            format!("{mult} {}", spec.units)
        };
        let factor = if spec.units == "ms" { 1000 } else { mult };
        let driver = if factor != 1 {
            format!("the driver multiplies it by {factor} into")
        } else {
            "the driver copies it into".to_string()
        };
        let reason = if editable || !writable {
            format!(
                "experimental: the {} (LPWR table header word +{}, stored in {stored_units}: {driver} an idle threshold most likely in microseconds, inferred): how long the feature waits at idle before it engages; {}..{} {} (0.5x to 4x the stock {}); editable only while its switch is Stock (stored or in the same edit); {LPWR_UNTESTED}",
                spec.label,
                spec.header_offset,
                low * mult,
                high * mult,
                spec.units,
                stock * mult
            )
        } else {
            LPWR_TIME_SWITCH_REASON.to_string()
        };
        let offsets = if editable {
            copy_offsets_for(parser, offset, 2)?
        } else {
            Vec::new()
        };
        let scale = if mult == 1 {
            Decimal::ONE
        } else {
            Decimal::ONE / Decimal::from(mult)
        };
        result.push(
            field(spec.key, spec.label, spec.units)
                .current_i64(i64::from(stored * mult))
                .bounds_opt_i64(
                    editable.then_some(i64::from(low * mult)),
                    editable.then_some(i64::from(high * mult)),
                )
                .editable(editable)
                .evidence(evidence.clone())
                .offsets(offsets)
                .encoding(if editable { Encoding::U16 } else { Encoding::None })
                .scale(scale)
                .stored_units(stored_units)
                .writable_status_opt(if editable { None } else { Some("unsupported") })
                .experimental(true)
                .section(ADVANCED_SECTION)
                .depends_on(spec.switch, json!(1))
                .value_semantics(LPWR_TIME_SEMANTICS)
                .extra("lpwr_table", json!(spec.table))
                .extra("stock", json!(stock * mult))
                .reason(reason)
                .build(),
        );
    }

    Ok(result)
}
