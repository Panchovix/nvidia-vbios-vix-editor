//! `evaluated_vmin`, Ada VMIN clone companion, and `vmin_fixed` tree-switch resolvers.

use crate::editor::registry::common::{
    can_edit, exact_f64_to_i64, experimental_flag, family_name, field, format_g, json_f64, json_i64, rail_identity,
    TURING_UNTESTED, VMIN_FIXED_SEMANTICS, VMIN_SEMANTICS,
};
use crate::editor::registry::voltage::constants::{
    ada_vmin_clone_evidence, ada_vmin_evidence, ampere_voltage_evidence, attach_hook_selector, capitalize_family,
    gb20x_vmin_evidence, gb20x_vmin_tree_evidence, py_float_str, table_vmin_tree_evidence, turing_vmin_evidence,
    turing_voltage_evidence, vmin_floor_mv, vmin_shapes, vmin_tested, FIXED_GROUP, MAX_UV_MV, VMIN_TREE_FLOOR_MV,
};
use crate::editor::types::{CompanionEntry, CompanionWrite, Encoding, FieldBinding};
use crate::errors::{FormatResult, VbiosResult};
use crate::rom::blackwell::InstalledHook;
use crate::rom::image::{BiosImage, RomBackend};
use crate::rom::structure::vfe_free_slot;
use crate::rom::tables::{TableRom, VminClone};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
struct NormalizedVminTree {
    state: String,
    kind: String,
    pinned_uv: Option<f64>,
    nodes: usize,
    stock_clamp: [u8; 8],
}

#[derive(Debug, Clone)]
struct NormalizedVmin {
    logical_rail_id: String,
    rail_index: usize,
    selector_offset: usize,
    selector_raw: usize,
    equation_offset: Option<usize>,
    equation_type: Option<u8>,
    value_uv: Option<f64>,
    pinned: bool,
    rel_lowest_uv: Option<f64>,
    added_uv: Option<(f64, f64)>,
    runtime_hook: Option<InstalledHook>,
    minimum_offset: Option<usize>,
    maximum_offset: Option<usize>,
    value_offset: Option<usize>,
    tree: Option<NormalizedVminTree>,
    clone: Option<VminClone>,
    diagnostic: Option<String>,
}

fn collect_vmin_items(parser: &RomBackend) -> FormatResult<Vec<NormalizedVmin>> {
    match parser {
        RomBackend::Blackwell(bw) => Ok(bw
            .rail_vmin()?
            .into_iter()
            .map(|v| NormalizedVmin {
                logical_rail_id: v.logical_rail_id,
                rail_index: v.rail_index,
                selector_offset: v.selector_offset,
                selector_raw: v.selector_raw,
                equation_offset: v.equation_offset,
                equation_type: v.equation_type,
                value_uv: v.value_uv,
                pinned: v.pinned,
                rel_lowest_uv: v.rel_lowest_uv,
                added_uv: Some(v.added_uv),
                runtime_hook: v.runtime_hook,
                minimum_offset: v.minimum_offset,
                maximum_offset: v.maximum_offset,
                value_offset: v.value_offset,
                tree: v.tree.map(|t| NormalizedVminTree {
                    state: t.state.as_str().to_string(),
                    kind: t.kind.as_str().to_string(),
                    pinned_uv: t.pinned_uv,
                    nodes: t.nodes,
                    stock_clamp: t.stock_clamp,
                }),
                clone: None,
                diagnostic: v.diagnostic,
            })
            .collect()),
        RomBackend::Table(table) => Ok(table
            .rail_vmin()?
            .into_iter()
            .map(|v| NormalizedVmin {
                logical_rail_id: v.logical_rail_id,
                rail_index: v.rail_index,
                selector_offset: v.selector_offset,
                selector_raw: usize::from(v.selector_raw),
                equation_offset: v.equation_offset,
                equation_type: v.equation_type,
                value_uv: v.value_uv,
                pinned: v.pinned,
                rel_lowest_uv: v.rel_lowest_uv,
                added_uv: v.added_uv,
                runtime_hook: None,
                minimum_offset: v.minimum_offset,
                maximum_offset: v.maximum_offset,
                value_offset: None,
                tree: v.tree.map(|t| NormalizedVminTree {
                    state: t.state,
                    kind: t.kind,
                    pinned_uv: t.pinned_uv,
                    nodes: t.nodes,
                    stock_clamp: t.stock_clamp,
                }),
                clone: v.clone,
                diagnostic: v.diagnostic,
            })
            .collect()),
    }
}

fn vmin_clone_companion(
    table: &TableRom,
    item: &NormalizedVmin,
    clone: &VminClone,
) -> FormatResult<Vec<CompanionEntry>> {
    let selector = item.selector_raw;
    let slots = table.copy_offsets(clone.slot_offset, 25)?;
    let lows = table.copy_offsets(clone.referrer_offset + 2, 1)?;
    let highs = table.copy_offsets(clone.referrer_offset + 24, 1)?;

    let build_writes = |body: &[u8], target: usize| -> Vec<CompanionWrite> {
        let mut out = Vec::with_capacity(slots.len() * 3);
        for ((&at, &low), &high) in slots.iter().zip(lows.iter()).zip(highs.iter()) {
            out.push((at, body.to_vec()));
            out.push((low, vec![(target & 0xFF) as u8]));
            out.push((high, vec![(target >> 8) as u8]));
        }
        out
    };

    let copy: CompanionEntry = (None, build_writes(&clone.clone, clone.slot));
    if clone.state == "decoupled" && item.value_uv == Some(clone.stock_uv) {
        return Ok(vec![copy]);
    }
    let stock_key = exact_f64_to_i64(clone.stock_uv).expect("validated stock VMIN must be a whole uV");
    Ok(vec![
        (Some(stock_key), build_writes(&vfe_free_slot(25), selector)),
        copy,
    ])
}

fn vmin_clone_reason(chained: &str, clone: &VminClone) -> String {
    let constant = clone.constant_uv / 1000.0;
    let stock = clone.stock_uv / 1000.0;
    let min_mem = clone.memory_mhz.iter().copied().min().unwrap_or(0);
    format!(
        "experimental: clamp of the equation selected at rail row byte 7, which pins the evaluated VMIN; the edit writes the clamp minimum and maximum; {chained}; on this ROM a {} mV constant also links that equation and most likely sets the memory clock voltage floor from {min_mem} MHz up, so while the value differs from the stock {} mV a copy of the stock equation in VFE slot {} takes the constant's link, and {} mV restores the stock bytes; the memory clock voltage floor keeps its stock value (stock VMIN + {} mV + chain), so a lower VMIN shows only while the memory runs at its lowest clock ({} MHz, single-monitor idle), and a higher one shows at every memory clock only above {} mV (up to that, also only at that lowest clock; inferred from the tables, not measured); no Ada card has run a VFE equation the editor adds, so the override might not load or the driver might fail to start, and removing the override brings the card back; the GPC curve offset uses the same unused slot, so change it in a separate edit; on an RTX 2000 Ada the driver reported the VMIN value plus 90 mV (hardware test), and the offset may differ per board",
        format_g(constant),
        format_g(stock),
        clone.slot,
        format_g(stock),
        format_g(constant),
        clone.idle_memory_mhz,
        format_g(stock + constant),
    )
}

fn unpack_stock_clamp(bytes: &[u8; 8]) -> (f64, f64) {
    let lo = f64::from(f32::from_le_bytes(bytes[0..4].try_into().unwrap()));
    let hi = f64::from(f32::from_le_bytes(bytes[4..8].try_into().unwrap()));
    (lo, hi)
}

fn vmin_tree_descriptor(item: &NormalizedVmin, tree: &NormalizedVminTree) -> Value {
    let (lo, hi) = unpack_stock_clamp(&tree.stock_clamp);
    let unclamped = !(lo.abs() < 1e30 && hi.abs() < 1e30);
    let stock_clamp_mv = if unclamped {
        Value::Null
    } else {
        json!([lo / 1000.0, hi / 1000.0])
    };
    json!({
        "state": tree.state,
        "kind": tree.kind,
        "root": item.selector_raw,
        "equations": tree.nodes,
        "stock_clamp_mv": stock_clamp_mv,
    })
}

fn vmin_tree_reason(family: &str, item: &NormalizedVmin, tree: &NormalizedVminTree, floor: i64, top: f64) -> String {
    let key = format!("{}_vmin_fixed", item.logical_rail_id.to_ascii_lowercase());
    let kind = if tree.kind == "min-max" {
        "min/max"
    } else {
        tree.kind.as_str()
    };

    let (shape, fix, limit, known, untested) = if tree.kind == "per-chip" {
        let (lo_uv, hi_uv) = unpack_stock_clamp(&tree.stock_clamp);
        let lo = lo_uv / 1000.0;
        let hi = hi_uv / 1000.0;
        let added = item.added_uv.unwrap();
        let chained = if tree.nodes == 2 {
            "equation".to_string()
        } else {
            format!("{} equations", tree.nodes - 1)
        };
        let suffix_s = if tree.nodes == 2 { "s" } else { "" };
        let shape = format!(
            "the equation selected at rail row byte 7, the evaluated VMIN, is a quadratic on a fused input whose stock clamp is its own range over that input ({} to {} mV), so each chip has its own base value, which the ROM does not store; the {chained} chained after it add{suffix_s} {} to {} mV (per chip and temperature)",
            format_g(lo),
            format_g(hi),
            format_g(added.0 / 1000.0),
            format_g(added.1 / 1000.0),
        );
        let fix = "a value pins that clamp (minimum = maximum = the value) in every chain, so the base value no longer follows the chip, and the chained equations still add their terms".to_string();
        let limit = format!(
            "{floor} mV up to the lowest REL value less {} mV ({} mV)",
            format_g(added.1 / 1000.0),
            format_g(top),
        );
        let known = "on an RTX 2000 Ada, whose equation has this shape with a single fused value, the driver reported the clamp value plus 90 mV (hardware test)".to_string();
        let untested = "not hardware-tested on this board".to_string();
        (shape, fix, limit, known, untested)
    } else {
        let where_text = if family == "gb20x" {
            "rail row +0x13"
        } else {
            "rail row byte 7"
        };
        let mut shape = format!(
            "the equation selected at {where_text}, the evaluated VMIN, is a {kind} tree of {} equations over fused values and the GPU temperature, so each chip has its own stock VMIN, which the ROM does not store",
            tree.nodes,
        );
        if family == "gb20x" {
            shape.push_str(
                " (the driver reported 640 to 690 mV NVVDD and 640 to 715 mV MSVDD on three RTX PRO 6000 Max-Q, 630/655 mV on an RTX PRO 4000 SFF and 880 mV MSVDD on an RTX 5090; on the Max-Q the tree gives about 35 to 50 mV less NVVDD and 53 to 69 mV less MSVDD above 60 C than below)",
            );
        }
        let chain_suffix = if family == "gb20x" { "" } else { " in every chain" };
        let fix = format!(
            "a value pins the output clamp of the tree root (minimum = maximum = the value){chain_suffix}, so VMIN no longer follows the chip or its temperature"
        );
        let limit = format!("{floor} mV up to the lowest REL value ({} mV)", format_g(top));
        let (known, untested) = if family == "gb20x" {
            (
                "the driver rounds VMIN up to a 5 mV step".to_string(),
                "not hardware-tested: GSP-RM passes the clamp of a min/max root to the evaluator like that of any other equation, but no board has run a fixed tree root, so the driver might keep the stock VMIN".to_string(),
            )
        } else {
            (
                "GB20x drivers round VMIN up to a 5 mV step".to_string(),
                format!(
                    "not hardware-tested on {}: GSP-RM passes the clamp of a compare root to the evaluator like that of a quadratic, and on an RTX 2000 Ada a fixed clamp on the quadratic VMIN equation moved the driver VMIN, but no board has run a fixed tree root, so the driver might keep the stock VMIN",
                    capitalize_family(family)
                ),
            )
        };
        (shape, fix, limit, known, untested)
    };

    let state = if tree.state == "stock" {
        format!("stock: {shape}")
    } else {
        format!(
            "the clamp is fixed at {} mV and {key} 0 restores the stock bytes; {shape}",
            format_g(tree.pinned_uv.unwrap() / 1000.0)
        )
    };
    format!(
        "experimental: {state}; {fix}; {limit}; {known}; a value below the stock VMIN of the chip can make idle and light-load states unstable, and a higher one raises the idle voltage and power; {untested}; removing the override brings the card back"
    )
}

fn vmin_fixed(
    image: &BiosImage,
    parser: &RomBackend,
    item: &NormalizedVmin,
    tree: &NormalizedVminTree,
    family: &str,
) -> VbiosResult<FieldBinding> {
    let name = &item.logical_rail_id;
    let key = format!("{}_vmin_fixed", name.to_ascii_lowercase());
    let fixed = tree.state == "pinned";
    let editable = fixed && can_edit(image, parser);
    let stock = &tree.stock_clamp;
    let at = item.minimum_offset.unwrap();

    let (offsets, layout) = if editable {
        let blob = match parser {
            RomBackend::Blackwell(bw) => bw.blob(),
            RomBackend::Table(table) => table.blob(),
        };
        let now = &blob[at..at + 8];
        let offs = match parser {
            RomBackend::Blackwell(_) => vec![at, at + 4],
            RomBackend::Table(table) => {
                let mut v = table.copy_offsets(at, 4)?;
                v.extend(table.copy_offsets(at + 4, 4)?);
                v
            }
        };
        let copies = offs.len() / 2;
        let mut stock_chunks = Vec::with_capacity(offs.len());
        stock_chunks.extend(std::iter::repeat_n(stock[0..4].to_vec(), copies));
        stock_chunks.extend(std::iter::repeat_n(stock[4..8].to_vec(), copies));
        let mut now_chunks = Vec::with_capacity(offs.len());
        now_chunks.extend(std::iter::repeat_n(now[0..4].to_vec(), copies));
        now_chunks.extend(std::iter::repeat_n(now[4..8].to_vec(), copies));
        (offs, vec![(0, stock_chunks), (1, now_chunks)])
    } else {
        (Vec::new(), Vec::new())
    };

    let descriptor = vmin_tree_descriptor(item, tree);
    let stock_text = match descriptor.get("stock_clamp_mv").and_then(Value::as_array) {
        None => "the unclamped root".to_string(),
        Some(arr) => format!(
            "its own range, {} to {} mV",
            format_g(arr[0].as_f64().unwrap()),
            format_g(arr[1].as_f64().unwrap())
        ),
    };
    let reason = if fixed {
        format!(
            "experimental: 1 while {}_vmin_mv fixes VMIN through this clamp; 0 writes back the stock clamp ({stock_text}) in every chain, so VMIN follows the chip again, byte for byte as stock",
            name.to_ascii_lowercase()
        )
    } else {
        format!(
            "read-only at 0: the stock VMIN of each chip; a value in {}_vmin_mv fixes it",
            name.to_ascii_lowercase()
        )
    };
    let evidence = if family == "gb20x" {
        vec![gb20x_vmin_tree_evidence()]
    } else {
        vec![table_vmin_tree_evidence()]
    };

    Ok(field(
        &key,
        format!("{name} fixed VMIN (clamp of the VMIN tree root or per-chip equation)"),
        "flag",
    )
    .current_i64(i64::from(fixed))
    .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
    .editable(editable)
    .evidence(evidence)
    .offsets(offsets)
    .encoding(if editable { Encoding::U32 } else { Encoding::None })
    .scale_i64(1)
    .layout(layout)
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .experimental(true)
    .value_semantics(VMIN_FIXED_SEMANTICS)
    .reason(reason)
    .extra(
        "rail_identity",
        rail_identity(parser, name, Some(item.rail_index), None, false),
    )
    .extra("equation_type", json!(item.equation_type))
    .extra("vmin_tree", descriptor)
    .build())
}

/// Evaluated VMIN voltage and VMIN tree fixed-clamp switch (`*_vmin_mv`, `*_vmin_fixed`).
pub(super) fn evaluated_vmin(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let family = family_name(parser).unwrap_or("gb20x");
    let items = collect_vmin_items(parser)?;
    let mut result = Vec::new();

    for item in &items {
        let name = &item.logical_rail_id;
        let tree = item.tree.as_ref();
        let clone = item.clone.as_ref();
        let floor = if tree.is_some() {
            VMIN_TREE_FLOOR_MV
        } else {
            vmin_floor_mv(family)
        };
        let top = match (item.added_uv, item.rel_lowest_uv) {
            (Some((_, add_hi)), Some(rel_lo)) => Some((rel_lo - add_hi) / 1000.0),
            _ => None,
        };
        let current = if item.pinned {
            item.value_uv.map(|v| v / 1000.0)
        } else {
            None
        };

        let mut reason: Option<String> = if !item.pinned && tree.is_none() {
            Some(format!(
                "read-only: the evaluated VMIN equation {}; only {}",
                item.diagnostic.as_deref().unwrap_or(""),
                vmin_shapes(family)
            ))
        } else if top.is_none() {
            Some(
                "read-only: the REL equation list or the equations chained to VMIN have no bounded value, so VMIN cannot be kept below REL"
                    .to_string(),
            )
        } else if tree.is_some() && top.unwrap() < floor as f64 {
            Some(format!(
                "read-only: the lowest REL value less what the chained equations can add ({} mV) is below the {floor} mV floor",
                format_g(top.unwrap())
            ))
        } else if tree.is_some() && !item.pinned {
            None
        } else if item.value_uv.unwrap() != item.value_uv.unwrap().trunc() {
            Some(format!(
                "read-only: the stored VMIN ({} uV) is not a whole uV, so it could not be restored",
                py_float_str(item.value_uv.unwrap())
            ))
        } else if !(floor as f64 <= current.unwrap() && current.unwrap() <= top.unwrap()) {
            Some(format!(
                "read-only: the stored VMIN is outside {floor} mV up to {} mV, the lowest REL value less what the chained equations can add",
                format_g(top.unwrap())
            ))
        } else if let Some(c) = clone {
            let stock_mv = c.stock_uv / 1000.0;
            if !(floor as f64 <= stock_mv && stock_mv <= top.unwrap()) {
                Some(format!(
                    "read-only: the stock VMIN ({} mV), which restores the stock bytes, is outside {floor} mV up to {} mV",
                    format_g(stock_mv),
                    format_g(top.unwrap())
                ))
            } else {
                None
            }
        } else {
            None
        };

        let editable = reason.is_none() && can_edit(image, parser);
        let key = format!("{}_vmin_mv", name.to_ascii_lowercase());
        let flags = if tree.is_some() || clone.is_some() {
            Some(true)
        } else {
            experimental_flag(parser, &key)
        };

        let (offsets, companion) = if editable {
            match parser {
                RomBackend::Blackwell(_) => {
                    let offs = if tree.is_some() {
                        vec![item.minimum_offset.unwrap(), item.maximum_offset.unwrap()]
                    } else {
                        vec![
                            item.minimum_offset.unwrap(),
                            item.maximum_offset.unwrap(),
                            item.value_offset.unwrap(),
                        ]
                    };
                    (offs, Vec::new())
                }
                RomBackend::Table(table) => {
                    let mut offs = table.copy_offsets(item.minimum_offset.unwrap(), 4)?;
                    offs.extend(table.copy_offsets(item.maximum_offset.unwrap(), 4)?);
                    let comp = match clone {
                        Some(c) => vmin_clone_companion(table, item, c)?,
                        None => Vec::new(),
                    };
                    (offs, comp)
                }
            }
        } else {
            (Vec::new(), Vec::new())
        };

        if reason.is_none() {
            if let Some(t) = tree {
                reason = Some(vmin_tree_reason(family, item, t, floor, top.unwrap()));
            } else {
                let added = item.added_uv.unwrap();
                let chained = format!(
                    "its chained equations add {} to {} mV, so the value stays at most the lowest REL value less {} mV",
                    format_g(added.0 / 1000.0),
                    format_g(added.1 / 1000.0),
                    format_g(added.1 / 1000.0),
                );
                reason = Some(if let Some(c) = clone {
                    vmin_clone_reason(&chained, c)
                } else if flags.is_none() {
                    match family {
                        "gb20x" => format!(
                            "constant equation selected at rail row +0x13, the evaluated VMIN; the edit writes its minimum, maximum and value; at most the lowest REL value; {}",
                            vmin_tested("gb20x")
                        ),
                        _ => format!(
                            "clamp of the equation selected at rail row byte 7, which pins the evaluated VMIN; the edit writes the clamp minimum and maximum; {chained}; {}",
                            vmin_tested("ada")
                        ),
                    }
                } else {
                    match family {
                        "gb20x" => "experimental: constant equation selected at rail row +0x13, the evaluated VMIN; the edit writes its minimum, maximum and value; at most the lowest REL value; hardware-tested on an RTX 5080 (800 -> 850 mV: the driver reported VMIN 850 mV and the idle voltage was 850 mV); other boards not hardware-tested".to_string(),
                        "ada" => format!("experimental: clamp of the equation selected at rail row byte 7, which pins the evaluated VMIN; the edit writes the clamp minimum and maximum; {chained}; on an RTX 2000 Ada the driver reported this value plus 90 mV (hardware test), and the offset may differ per board"),
                        "ampere" => format!("experimental: clamp of the equation selected at rail row byte 7, the Ada VMIN layout; the edit writes the clamp minimum and maximum; {chained}; on Ada the driver reported the value plus its chained equations; not hardware-tested on Ampere"),
                        _ => format!("experimental: clamp of the equation selected at rail row byte 9 (nvgpu 1x vmin_limit_vfe_equ_idx), the shape of the Ada VMIN equation; the edit writes the clamp minimum and maximum; {chained}; on Ada the driver reported the value plus its chained equations; the relation to the driver VMIN on Turing is unknown; {TURING_UNTESTED}"),
                    }
                });
            }
        }

        let mut selector = json!({
            "raw": item.selector_raw,
            "width_bits": if family == "gb20x" { 16 } else { 8 },
            "offset": item.selector_offset,
            "absent": item.equation_offset.is_none(),
        });
        attach_hook_selector(&mut selector, item.runtime_hook);

        let mut evidence = if family == "gb20x" {
            let mut ev = gb20x_vmin_evidence();
            if tree.is_some() {
                ev.push(gb20x_vmin_tree_evidence());
            }
            ev
        } else if family == "turing" {
            let mut ev = vec![turing_vmin_evidence(), turing_voltage_evidence()];
            ev.extend(ada_vmin_evidence());
            ev
        } else {
            let mut ev = ada_vmin_evidence();
            if family == "ampere" {
                ev.push(ampere_voltage_evidence());
            }
            if clone.is_some() {
                ev.push(ada_vmin_clone_evidence());
            }
            if tree.is_some() {
                ev.push(table_vmin_tree_evidence());
            }
            ev
        };
        let _ = &mut evidence;

        let group = if family == "turing" && editable {
            Some((FIXED_GROUP.to_string(), json_i64(floor), json_f64(MAX_UV_MV)))
        } else {
            None
        };

        let mut builder = field(&key, format!("{name} minimum voltage (VMIN)"), "mV")
            .current_opt_f64(current)
            .bounds_values(
                editable.then(|| json_i64(floor)),
                editable.then(|| json_f64(top.unwrap())),
            )
            .editable(editable)
            .evidence(evidence)
            .offsets(offsets)
            .encoding(if editable { Encoding::F32 } else { Encoding::None })
            .scale_i64(1000)
            .stored_units("uV")
            .companion(companion)
            .writable_status_opt(if editable { None } else { Some("unsupported") })
            .experimental_opt(flags)
            .value_semantics(VMIN_SEMANTICS)
            .ordering_group_opt(group)
            .reason_opt(reason)
            .extra(
                "rail_identity",
                rail_identity(parser, name, Some(item.rail_index), None, false),
            )
            .extra("selector", selector)
            .extra("equation_offset", json!(item.equation_offset))
            .extra("equation_type", json!(item.equation_type))
            .extra("runtime_role_candidate", json!("VMIN"));

        if let Some(c) = clone {
            builder = builder.extra(
                "vfe_clone",
                json!({
                    "state": c.state,
                    "referrer": c.referrer,
                    "slot": c.slot,
                    "stock_mv": c.stock_uv / 1000.0,
                    "constant_mv": c.constant_uv / 1000.0,
                    "memory_mhz": c.memory_mhz,
                    "idle_memory_mhz": c.idle_memory_mhz,
                }),
            );
        }
        if let Some(t) = tree {
            builder = builder.extra("vmin_tree", vmin_tree_descriptor(item, t));
        }

        result.push(builder.build());

        if let Some(t) = tree {
            result.push(vmin_fixed(image, parser, item, t, family)?);
        }
    }

    Ok(result)
}
