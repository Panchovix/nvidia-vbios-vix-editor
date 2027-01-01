//! DRAM offset points, GPC VF curve offset, clock offset ranges, max operating temperature,
//! factory clock offsets, and read-only placeholder resolvers.

use crate::editor::registry::common::{
    ada, ampere, ampere_structural_evidence, can_edit, chain_copies, dram_min_units_evidence, experimental_flag,
    extend_json_object, family_name, field, format_g, gpc_units_evidence, is_blackwell, json_f64, nvml_capture,
    pack_flag_i32, single_rail, third_party_evidence, turing, turing_structural_evidence, turing_xoc_evidence,
    DRAM_POINT_SEMANTICS, FACTORY_MEMORY_OFFSET_SEMANTICS, FACTORY_OFFSET_SEMANTICS, GPC_CURVE_SEMANTICS,
    MAX_TEMP_SEMANTICS, TURING_UNTESTED,
};
use crate::editor::registry::power_current;
use crate::editor::types::{Encoding, FieldBinding, LayoutEntry};
use crate::errors::{FormatResult, VbiosResult};
use crate::families::Family;
use crate::rom::image::{metadata, BiosImage, RomBackend};
use crate::rom::structure::{vfe_constant_mhz, vfe_free_slot, DRAM_POINT_OFFSET_BIT, GPC_CURVE_OFFSET_LIMIT};
use crate::rom::tables::SOURCE;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const MAX_TEMP_FLOOR_C: i64 = 40;
const MAX_TEMP_RAISE_C: i64 = 3;
const FACTORY_OFFSET_LIMIT_MHZ: i64 = 500;
const FACTORY_MEMORY_OFFSET_LIMIT_MHZ: i64 = 5000;

// ---------------------------------------------------------------------------
// 1. DRAM clock programming offset points (`dram_offset_points`)
// ---------------------------------------------------------------------------

fn dram_point_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), clock programming table parsers (versions 0x40 and 0x50)",
        "observation": "the flag byte of each clock programming entry is decoded bit by bit and bit 4 becomes a per-entry boolean; the code that applies a clock offset to the entries was not traced, so that bit 4 marks the entries an offset moves is inferred",
        "set_tested": false,
    })
}

fn dram_point_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ada, Ampere and GB20x VBIOS corpus",
        "observation": "the clocks table DRAM row names the DRAM entries of the clock programming table: one per memory clock the performance states use, rising, flag byte 0x03 or 0x13; bit 4 is set on the top memory levels of every image whose entries take this shape (all but the passive RTX A40) and never on the 405 and 810 MHz idle levels; four GA104/GA106 laptop images (RTX 3060, 3070 and 3080 Laptop GPU) also set it on their intermediate level, which the other images leave clear",
    })
}

fn dram_point_owner_evidence() -> Value {
    json!({
        "kind": "owner-report",
        "set_tested": false,
        "source": "RTX 3050 Laptop GPU owner (Windows), memory offset under load",
        "observation": "down to a -500 MHz offset the memory ran between 6001 and 5501 MHz; below that it left the 6001 MHz level for the 810 MHz one instead of running lower, and larger offsets crashed; 5501 MHz is the only level between them, stored without bit 4",
    })
}

fn dram_point_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "set_tested": true,
        "source": "owner report: an edited image loaded as an override (Windows loader, verified byte for byte)",
        "scope": "one RTX 3050 Laptop GPU (memory levels 405, 810, 5501 and 6001 MHz)",
        "observed": "with bit 4 set on the 5501 MHz level and the memory offset floor lowered to -2000 MHz (table scale; MSI Afterburner reached it), the memory still left the 6001 MHz level for the 810 MHz one below a -500 MHz offset: on that card the bit did not make the level follow the offset",
    })
}

/// DRAM clock programming point offset flags (`memory_point_N_follows_offset`).
pub fn dram_offset_points(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if turing(parser) {
        return Ok(Vec::new());
    }
    let table = match parser {
        RomBackend::Blackwell(bw) => match bw.dram_points() {
            Ok(t) => t,
            Err(_) => return Ok(Vec::new()),
        },
        RomBackend::Table(tbl) => match tbl.dram_points() {
            Ok(t) => t,
            Err(_) => return Ok(Vec::new()),
        },
    };
    if table.points.len() <= 3 {
        return Ok(Vec::new());
    }
    let points = &table.points[2..table.points.len() - 1];
    let moved: Vec<bool> = table.points[2..]
        .iter()
        .map(|p| (p.flags & DRAM_POINT_OFFSET_BIT) != 0)
        .collect();
    let writable = can_edit(image, parser);
    let mut result = Vec::with_capacity(points.len());
    for (k, point) in points.iter().enumerate() {
        let lo = if k > 0 && moved[k - 1] { 1i64 } else { 0i64 };
        let hi = if moved[k + 1] { 1i64 } else { 0i64 };
        let raw_layout = vec![
            (0i64, vec![vec![point.flags & !DRAM_POINT_OFFSET_BIT]]),
            (1i64, vec![vec![point.flags | DRAM_POINT_OFFSET_BIT]]),
        ];
        let (offsets, layout) = chain_copies(parser, &[point.offset], 1, &raw_layout)?;
        let mut builder = field(
            format!("memory_point_{}_follows_offset", k + 1),
            format!("Memory clock {} MHz follows the memory offset", point.mhz),
            "flag",
        )
        .current_i64(if moved[k] { 1 } else { 0 })
        .bounds_opt_i64(writable.then_some(lo), writable.then_some(hi))
        .editable(writable)
        .evidence(vec![
            dram_point_firmware_evidence(),
            dram_point_corpus_evidence(),
            dram_point_owner_evidence(),
            dram_point_hardware(),
        ])
        .offsets(if writable { offsets } else { Vec::new() })
        .encoding(if writable { Encoding::U8 } else { Encoding::None })
        .scale_i64(1)
        .layout(if writable { layout } else { Vec::new() })
        .writable_status_opt(if writable { None } else { Some("unsupported") })
        .experimental(true)
        .opt_in(true)
        .value_semantics(DRAM_POINT_SEMANTICS)
        .extra("memory_mhz", json!(point.mhz))
        .reason(format!(
            "experimental, opt-in: bit 4 of the flag byte of the {} MHz memory level in the clock programming table; stock images set it on the top memory levels, and a memory offset that takes the memory below the highest level without it drops it to a lower level instead (on one RTX 3050 Laptop GPU to 810 MHz); setting it was expected to let the offset move this level too (inferred), but on that card, tested on its 5501 MHz level with a lower memory offset floor, the memory still dropped to 810 MHz; the levels with it stay the top ones",
            point.mhz
        ));
        if writable {
            builder = builder.ordering_group("dram-points", json!(0), json!(1));
        }
        result.push(builder.build());
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 2. Default GPC VF curve VFE offset (`gpc_curve_offset`)
// ---------------------------------------------------------------------------

fn gpc_curve_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), clocks and clock programming table parsers",
        "observation": "the clocks table GPC row names one clock programming entry whose equation index is the root of the GPC VF curve in the VFE table; the stored GPC frequency deltas of the clocks table are ignored by default and could only raise the curve; a VFE equation adds its next equation to its clamped value (as the voltage equations show), so a constant linked from the root should move every point of the curve (inferred; the curve evaluation was not traced)",
        "set_tested": false,
    })
}

fn gpc_curve_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ada, Ampere and GB20x VBIOS corpus",
        "observation": "the GPC root is a compare equation with MHz output that no other equation references and that links no next equation; the first unused VFE slot is clean; compare equations with a next link and MHz output are common, and a newer RTX 4090 BIOS fills the older one's first unused slot with a constant equation (a 15 mV voltage constant that links the VMIN equation and that the memory clock programming entries name, see nvvdd_vmin_mv); no image links a constant to the GPC root: two SKUs of one chip (RTX 2080 Ti and TITAN RTX) differ by +45 MHz in the constant term of one polynomial inside the curve's floor and cap, and vendor factory-OC images keep the reference curve",
    })
}

/// Default GPC VF curve VFE offset (`gpc_curve_offset_mhz`).
pub fn gpc_curve_offset(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if turing(parser) {
        return Ok(Vec::new());
    }
    let curve = match parser {
        RomBackend::Blackwell(bw) => match bw.gpc_curve() {
            Ok(c) => c,
            Err(_) => return Ok(Vec::new()),
        },
        RomBackend::Table(tbl) => match tbl.gpc_curve() {
            Ok(c) => c,
            Err(_) => return Ok(Vec::new()),
        },
    };
    let size = curve.size;
    let width = curve.width;
    let slot = curve.slot;
    let var = curve.var;
    let root_at = curve.root_offset;
    let root_bytes = &parser.blob()[root_at..root_at + size];

    let mut root_parts = vec![1usize];
    if width == 2 {
        root_parts.push(23);
    }
    let slot_parts: Vec<usize> = (0..24).step_by(2).collect();
    let mut raw_offsets = Vec::with_capacity(root_parts.len() + slot_parts.len());
    for &k in &root_parts {
        raw_offsets.push(root_at + k);
    }
    for &k in &slot_parts {
        raw_offsets.push(curve.slot_offset + k);
    }

    let limit = i64::from(GPC_CURVE_OFFSET_LIMIT);
    let mut raw_layout: Vec<LayoutEntry> = Vec::with_capacity((2 * limit + 1) as usize);
    let free_body = vfe_free_slot(size);
    for value in -limit..=limit {
        let mut linked = root_bytes.to_vec();
        if value != 0 {
            linked[2] = (slot & 0xFF) as u8;
            if width == 2 {
                linked[24] = (slot >> 8) as u8;
            }
        } else {
            linked[2] = 0xFF;
            if width == 2 {
                linked[24] = 0xFF;
            }
        }
        let body = if value != 0 {
            vfe_constant_mhz(size, var, value as f32)
        } else {
            free_body.clone()
        };
        let mut chunks = Vec::with_capacity(root_parts.len() + slot_parts.len());
        for &k in &root_parts {
            chunks.push(linked[k..k + 2].to_vec());
        }
        for &k in &slot_parts {
            chunks.push(body[k..k + 2].to_vec());
        }
        raw_layout.push((value, chunks));
    }

    let (offsets, layout) = chain_copies(parser, &raw_offsets, 2, &raw_layout)?;
    let writable = can_edit(image, parser);
    let shared = match parser {
        RomBackend::Table(tbl) => tbl
            .rail_vmin()
            .map(|items| items.iter().any(|item| item.clone.is_some()))
            .unwrap_or(false),
        RomBackend::Blackwell(_) => false,
    };
    let shared_note = if shared {
        "on this ROM a VMIN edit also uses an unused VFE slot, so change VMIN in a separate edit; "
    } else {
        ""
    };

    Ok(vec![field("gpc_curve_offset_mhz", "GPC curve offset", "MHz")
        .current_i64(i64::from(curve.current))
        .bounds_opt_i64(writable.then_some(-limit), writable.then_some(limit))
        .editable(writable)
        .evidence(vec![gpc_curve_firmware_evidence(), gpc_curve_corpus_evidence()])
        .offsets(if writable { offsets } else { Vec::new() })
        .encoding(if writable { Encoding::I16 } else { Encoding::None })
        .scale_i64(1)
        .layout(if writable { layout } else { Vec::new() })
        .writable_status_opt(if writable { None } else { Some("unsupported") })
        .experimental(true)
        .opt_in(true)
        .value_semantics(GPC_CURVE_SEMANTICS)
        .reason(format!(
            "experimental, opt-in: a constant MHz equation linked as the next equation of the GPC VF curve root in the VFE table (first unused slot); it is expected to move every point of the stock curve by this many MHz (inferred); a tuning tool's offset still applies on top, and nvidia-smi max clocks and the rated boost do not change; values far from 0 can make the card unstable; 0 restores the stock bytes; {shared_note}not hardware-tested"
        ))
        .build()])
}

// ---------------------------------------------------------------------------
// 3. Memory and domain clock offset ranges (`memory`)
// ---------------------------------------------------------------------------

struct ClockRow {
    row: usize,
    domain: String,
    minimum_mhz: i16,
    maximum_mhz: i16,
    minimum_offset: usize,
    maximum_offset: usize,
    range_stored: bool,
}

fn load_clock_rows(parser: &RomBackend) -> FormatResult<Vec<ClockRow>> {
    match parser {
        RomBackend::Blackwell(bw) => Ok(bw
            .clock_ranges()?
            .into_iter()
            .map(|r| ClockRow {
                row: r.row,
                domain: r.domain,
                minimum_mhz: r.minimum_mhz,
                maximum_mhz: r.maximum_mhz,
                minimum_offset: r.minimum_offset,
                maximum_offset: r.maximum_offset,
                range_stored: true,
            })
            .collect()),
        RomBackend::Table(tbl) => Ok(tbl
            .clock_ranges()?
            .into_iter()
            .map(|r| ClockRow {
                row: r.row,
                domain: r.domain,
                minimum_mhz: r.minimum_mhz,
                maximum_mhz: r.maximum_mhz,
                minimum_offset: r.minimum_offset,
                maximum_offset: r.maximum_offset,
                range_stored: r.range_stored.unwrap_or(true),
            })
            .collect()),
    }
}

fn clock_range_evidence() -> Vec<Value> {
    vec![
        json!({
            "kind": "reviewed-domain-identity",
            "source": "reviewed table layout",
            "format": "GB20x clock v50 descriptors and two reviewed domain layouts",
        }),
        extend_json_object(
            third_party_evidence(),
            json!({
                "observation": "object 0x03 rows hold signed MHz offset minimum/maximum per domain; only the DRAM maximum edit was verified on hardware there",
            }),
        ),
    ]
}

fn ada_clock_evidence() -> Vec<Value> {
    vec![
        json!({
            "kind": "nvidia-struct-and-hal-order",
            "source": SOURCE,
            "format": "Ada clocks table C+8 v0x40 (40 0d 0f 0a 03 01 03 e8 03), ten 18-byte rows in the nvgpu GV HAL order GPC, XBAR, MCLK (DRAM), SYS, HUB, NVD (VID), PWR, DISP, PCIEGEN, HOST",
            "observation": "row usage, ordering byte, rail sub-entry type and fixed bytes match on every parseable Ada image; master rows hold signed MHz offset minimum/maximum at bytes 3/5 (nvgpu PARAM1); both chains written",
        }),
        json!({
            "kind": "saved-runtime-domain-list",
            "use": "cross-check only",
            "source": "saved RM clock-domain list of the RTX 2000 Ada",
            "observation": "domain ids by row 0,1,4,2,3,20,19,6,21,5 follow the GV HAL order; the XBAR entry repeats its row",
        }),
    ]
}

fn ada_gpc_units_evidence() -> Value {
    extend_json_object(
        nvml_capture(),
        json!({
            "relation": "NVML MHz = table MHz",
            "api": "nvmlDeviceGetGpcClkMinMaxVfOffset",
            "observed": "-1000..1000 for table rows -1000..1000",
            "scope": "RTX 2000 Ada 95.07.47.00.19",
        }),
    )
}

fn ada_dram_units_evidence() -> Value {
    extend_json_object(
        nvml_capture(),
        json!({
            "relation": "NVML MHz = 2 * table MHz",
            "api": "nvmlDeviceGetMemClkMinMaxVfOffset",
            "observed": "-2000..6000 for table -1000..3000",
            "scope": "RTX 2000 Ada 95.07.47.00.19",
        }),
    )
}

fn ampere_clock_evidence() -> Vec<Value> {
    vec![extend_json_object(
        ampere_structural_evidence(),
        json!({
            "kind": "nvidia-struct-and-hal-order",
            "source": SOURCE,
            "format": "Ampere clocks table C+8 v0x40 (40, header size 0b or 0c, 0d 0a 03, one or two rails, 03 e8 03), ten 13-byte rows with one 3-byte rail sub-entry per rail, in the nvgpu GV HAL order GPC, XBAR, MCLK (DRAM), SYS, HUB, NVD (VID), PWR, DISP, PCIEGEN, HOST",
            "observation": "row usage, ordering byte and fixed bytes match on every image and exactly one sub-entry per row has a nonzero type, as on Ada except VID (type 2); the table ends at the next C-token table; master rows hold signed MHz offset minimum/maximum at bytes 3/5; GPC -1000..1000 and DRAM -1000..3000 on every image except the A40 (0..0 on every domain); every duplicate chain written",
        }),
    )]
}

fn ampere_gpc_units_evidence() -> Value {
    extend_json_object(
        ampere_structural_evidence(),
        json!({
            "kind": "unit-analogy",
            "relation": "NVML MHz = table MHz",
            "use": "analogy with the Ada and GB20x NVML readings; no Ampere NVML reading",
        }),
    )
}

fn ampere_dram_units_evidence() -> Value {
    extend_json_object(
        ampere_structural_evidence(),
        json!({
            "kind": "unit-analogy",
            "relation": "NVML MHz = 2 * table MHz",
            "use": "analogy with the Ada and GB20x NVML readings; no Ampere NVML reading",
        }),
    )
}

fn turing_clock_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            turing_structural_evidence(),
            json!({
                "kind": "nvidia-struct-and-hal-order",
                "source": SOURCE,
                "format": "Turing clocks table C+8 v0x35 (35 09 0b 0a 03 e8 03 00 00) in the legacy image, ten 11-byte rows (nvgpu vbios_clocks_table_35) in the nvgpu GV HAL order GPC, XBAR, MCLK (DRAM), SYS, HUB, NVD (VID), PWR, DISP, PCIEGEN, HOST",
                "observation": "row usage (1 master: GPC, DRAM, DISP; 2 slave; 0 PWR), ordering byte and fixed bytes match on every image; master rows hold signed MHz offset minimum/maximum at bytes 3/5 (nvgpu parameter 1): GPC -1000..1000 and DRAM -1000..3000 on every image except the Quadro RTX 8000 (0..0) and the ASUS (below) and Galax HOF XOC images (GPC maximum 8000, DRAM maximum 5000); the slave rows store other parameters there and give no field; every duplicate chain written",
            }),
        ),
        extend_json_object(
            turing_xoc_evidence(),
            json!({
                "observation": "the XOC image raises the GPC offset maximum 1000 -> 8000 and the DRAM maximum 3000 -> 5000 (table MHz)",
            }),
        ),
    ]
}

fn turing_gpc_units_evidence() -> Value {
    extend_json_object(
        turing_structural_evidence(),
        json!({
            "kind": "unit-analogy",
            "relation": "NVML MHz = table MHz",
            "use": "analogy with the Ada and GB20x NVML readings; no Turing NVML reading",
        }),
    )
}

fn turing_dram_units_evidence() -> Value {
    extend_json_object(
        turing_structural_evidence(),
        json!({
            "kind": "unit-analogy",
            "relation": "NVML MHz = 2 * table MHz",
            "use": "analogy with the Ada and GB20x NVML readings; no Turing NVML reading",
        }),
    )
}

fn ada_clock_boot_evidence() -> Value {
    json!({
        "kind": "boot-readback",
        "source": "NVML clock offset ranges after booting an edited image",
        "scope": "RTX 2000 Ada 95.07.47.00.19",
        "observed": "table GPC maximum 1500 -> NVML core maximum 1500; table DRAM minimum -2500 -> NVML memory minimum -5000",
        "applied_offsets_tested": false,
    })
}

const AMPERE_DISABLED_RANGE_REASON: &str = "read-only: the stored offset range of this domain is 0..0 (offsets disabled on this board, as on the A40); whether a wider range would take effect is unknown";
const TURING_DISABLED_RANGE_REASON: &str = "read-only: the stored offset range of this domain is 0..0 (offsets disabled on this board, as on the Quadro RTX 8000 image); whether a wider range would take effect is unknown";
const TURING_UNPADDED_CLOCK_REASON: &str = "read-only: the legacy image holding the clock table lacks the reviewed checksum padding, so its checksum is not repaired; the other fields stay editable";

fn disabled_range(parser: &RomBackend, row: &ClockRow) -> bool {
    (ampere(parser) || turing(parser)) && row.minimum_mhz == 0 && row.maximum_mhz == 0
}

fn clock_read_only(parser: &RomBackend, row: &ClockRow) -> FormatResult<Option<&'static str>> {
    if disabled_range(parser, row) {
        return Ok(Some(if turing(parser) {
            TURING_DISABLED_RANGE_REASON
        } else {
            AMPERE_DISABLED_RANGE_REASON
        }));
    }
    if let RomBackend::Table(tbl) = parser {
        if tbl.family() == Family::Turing && !tbl.padded(tbl.pointer('C', 8)?)? {
            return Ok(Some(TURING_UNPADDED_CLOCK_REASON));
        }
    }
    Ok(None)
}

fn clock_tested_note(key: &str, family: Option<&str>) -> Option<&'static str> {
    match (key, family) {
        ("gpc_offset_max_mhz", Some("ada")) => {
            Some("tested on hardware: an RTX 4090 (95.02.18, Windows loader) took a +1200 MHz ceiling")
        }
        ("gpc_offset_max_mhz", Some("gb20x")) => Some("tested on hardware on RTX 50 boards"),
        ("memory_offset_min_mhz", Some("gb20x")) => Some("tested on hardware on RTX 50 boards"),
        _ => None,
    }
}

fn clock_offset_ranges(image: &BiosImage, parser: &RomBackend, rows: &[ClockRow]) -> VbiosResult<Vec<FieldBinding>> {
    let editable = can_edit(image, parser);
    let named: BTreeMap<&str, &ClockRow> = rows.iter().map(|r| (r.domain.as_str(), r)).collect();
    let blackwell = is_blackwell(parser);
    let base = if blackwell {
        clock_range_evidence()
    } else if ada(parser) {
        ada_clock_evidence()
    } else if turing(parser) {
        turing_clock_evidence()
    } else {
        ampere_clock_evidence()
    };
    let gpc_units = if blackwell {
        gpc_units_evidence()
    } else if ada(parser) {
        ada_gpc_units_evidence()
    } else if turing(parser) {
        turing_gpc_units_evidence()
    } else {
        ampere_gpc_units_evidence()
    };
    let dram_units = if blackwell {
        dram_min_units_evidence()
    } else if ada(parser) {
        ada_dram_units_evidence()
    } else if turing(parser) {
        turing_dram_units_evidence()
    } else {
        ampere_dram_units_evidence()
    };
    let booted: Vec<Value> = if ada(parser) {
        vec![ada_clock_boot_evidence()]
    } else {
        Vec::new()
    };

    let make_bound = |key: &str,
                      label: &str,
                      row: &ClockRow,
                      side: &str,
                      units: &str,
                      factor: i64,
                      evidence: Vec<Value>,
                      alias_of: Option<&str>|
     -> VbiosResult<FieldBinding> {
        let (current, lo, hi, at) = if side == "max" {
            (
                i64::from(row.maximum_mhz),
                0i64.max(i64::from(row.minimum_mhz)),
                32_767i64,
                row.maximum_offset,
            )
        } else {
            (
                i64::from(row.minimum_mhz),
                -32_768i64,
                0i64.min(i64::from(row.maximum_mhz)),
                row.minimum_offset,
            )
        };
        let blocked = if blackwell { None } else { clock_read_only(parser, row)? };
        let tested_key = alias_of.unwrap_or(key);
        let exp_flag = experimental_flag(parser, tested_key);
        let word = if side == "max" { "ceiling" } else { "floor" };
        let offsets = match parser {
            RomBackend::Blackwell(_) => vec![at],
            RomBackend::Table(tbl) => tbl.copy_offsets(at, 2)?,
        };
        let reason = if let Some(b) = blocked {
            b.to_string()
        } else if exp_flag.is_some() {
            let tail = if turing(parser) {
                TURING_UNTESTED
            } else {
                "edit not hardware-tested"
            };
            format!("experimental: firmware offset {word}; {tail}")
        } else {
            let tested = clock_tested_note(tested_key, family_name(parser)).unwrap_or("");
            format!("firmware offset {word}; {tested}")
        };
        let scale = if factor == 2 { Decimal::new(5, 1) } else { Decimal::ONE };
        let mut builder = field(key, label, units)
            .current_i64(factor * current)
            .bounds_i64(factor * lo, factor * hi)
            .editable(editable && blocked.is_none())
            .evidence(evidence)
            .offsets(offsets)
            .encoding(Encoding::I16)
            .scale(scale)
            .stored_units("table MHz")
            .value_semantics(format!("stored-offset-range-{side}imum"))
            .experimental_opt(exp_flag)
            .extra("clock_domain", json!(row.domain))
            .extra("clock_row", json!(row.row))
            .reason(reason)
            .writable_status_opt(blocked.map(|_| "unsupported"));
        if let Some(target) = alias_of {
            builder = builder.alias_of(target);
        }
        Ok(builder.build())
    };

    let dram = named["DRAM"];
    let gpc = named["GPC"];
    let mut dram_min_ev = base.clone();
    dram_min_ev.push(dram_units);
    dram_min_ev.extend(booted.iter().cloned());

    let mut dram_min_table_ev = base.clone();
    dram_min_table_ev.extend(booted.iter().cloned());

    let mut gpc_max_ev = base.clone();
    gpc_max_ev.push(gpc_units.clone());
    gpc_max_ev.extend(booted.iter().cloned());

    let mut gpc_min_ev = base.clone();
    gpc_min_ev.push(gpc_units);

    let mut result = vec![
        make_bound(
            "memory_offset_min_mhz",
            "Memory offset floor",
            dram,
            "min",
            "MHz",
            2,
            dram_min_ev,
            None,
        )?,
        make_bound(
            "dram_min_table_mhz",
            "Memory offset floor (table)",
            dram,
            "min",
            "table MHz",
            1,
            dram_min_table_ev,
            Some("memory_offset_min_mhz"),
        )?,
        make_bound(
            "gpc_offset_max_mhz",
            "Core (GPC) offset ceiling",
            gpc,
            "max",
            "MHz",
            1,
            gpc_max_ev,
            None,
        )?,
        make_bound(
            "gpc_offset_min_mhz",
            "Core (GPC) offset floor",
            gpc,
            "min",
            "MHz",
            1,
            gpc_min_ev,
            None,
        )?,
    ];

    for domain in ["XBAR", "SYS", "VID"] {
        let row = named[domain];
        if !row.range_stored {
            continue;
        }
        let lower = domain.to_ascii_lowercase();
        for (side, word) in [("max", "ceiling"), ("min", "floor")] {
            result.push(make_bound(
                &format!("{lower}_{side}_table_mhz"),
                &format!("{domain} offset {word} (table)"),
                row,
                side,
                "table MHz",
                1,
                base.clone(),
                None,
            )?);
        }
    }
    Ok(result)
}

/// Memory and domain clock offset ranges (`memory_offset_*`, `dram_*`, `gpc_offset_*`, `xbar_*`, `sys_*`, `vid_*`).
pub fn memory(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let rows = load_clock_rows(parser)?;
    let mut result = Vec::new();
    for row in &rows {
        if row.domain != "DRAM" {
            continue;
        }
        let lo_table = 0i64.max(i64::from(row.minimum_mhz));
        let cur_table = i64::from(row.maximum_mhz);
        match parser {
            RomBackend::Blackwell(_) => {
                let evidence = vec![
                    json!({
                        "kind": "reviewed-domain-identity",
                        "source": "reviewed table layout",
                        "format": "GB20x clock v50 descriptors and two reviewed domain layouts",
                    }),
                    json!({
                        "kind": "user-hardware-validated-units",
                        "relation": "MHz = 2 * table MHz (NVML scale)",
                        "scope": "reviewed GB202/GB203 corpus",
                    }),
                ];
                let editable = can_edit(image, parser);
                result.push(
                    field("dram_max_table_mhz", "Memory offset ceiling (table)", "table MHz")
                        .current_i64(cur_table)
                        .bounds_i64(lo_table, 32_767)
                        .editable(editable)
                        .evidence(evidence.clone())
                        .offsets(vec![row.maximum_offset])
                        .encoding(Encoding::I16)
                        .scale_i64(1)
                        .stored_units("table MHz")
                        .build(),
                );
                result.push(
                    field("memory_offset_max_mhz", "Memory offset ceiling", "MHz")
                        .current_i64(2 * cur_table)
                        .bounds_i64(2 * lo_table, 65_534)
                        .editable(editable)
                        .evidence(evidence)
                        .offsets(vec![row.maximum_offset])
                        .encoding(Encoding::I16)
                        .scale(Decimal::new(5, 1))
                        .stored_units("table MHz")
                        .build(),
                );
                result.extend(clock_offset_ranges(image, parser, &rows)?);
            }
            RomBackend::Table(tbl) => {
                let mut evidence = if ada(parser) {
                    let mut e = ada_clock_evidence();
                    e.push(ada_dram_units_evidence());
                    e
                } else if turing(parser) {
                    let mut e = turing_clock_evidence();
                    e.push(turing_dram_units_evidence());
                    e
                } else {
                    let mut e = ampere_clock_evidence();
                    e.push(ampere_dram_units_evidence());
                    e
                };
                let offsets = tbl.copy_offsets(row.maximum_offset, 2)?;
                let blocked = clock_read_only(parser, row)?;
                let editable = can_edit(image, parser) && blocked.is_none();
                let reason = if let Some(b) = blocked {
                    b.to_string()
                } else {
                    let tail = if turing(parser) {
                        TURING_UNTESTED
                    } else {
                        "edit not hardware-tested"
                    };
                    format!("experimental: firmware memory offset ceiling; {tail}")
                };
                let status = blocked.map(|_| "unsupported");
                let ev_copy = evidence.clone();
                result.push(
                    field("dram_max_table_mhz", "Memory offset ceiling (table)", "table MHz")
                        .current_i64(cur_table)
                        .bounds_i64(lo_table, 32_767)
                        .editable(editable)
                        .evidence(ev_copy)
                        .offsets(offsets.clone())
                        .encoding(Encoding::I16)
                        .scale_i64(1)
                        .stored_units("table MHz")
                        .experimental(true)
                        .extra("clock_domain", json!("DRAM"))
                        .extra("clock_row", json!(row.row))
                        .reason(reason.clone())
                        .writable_status_opt(status)
                        .build(),
                );
                result.push(
                    field("memory_offset_max_mhz", "Memory offset ceiling", "MHz")
                        .current_i64(2 * cur_table)
                        .bounds_i64(2 * lo_table, 65_534)
                        .editable(editable)
                        .evidence(std::mem::take(&mut evidence))
                        .offsets(offsets)
                        .encoding(Encoding::I16)
                        .scale(Decimal::new(5, 1))
                        .stored_units("table MHz")
                        .experimental(true)
                        .extra("clock_domain", json!("DRAM"))
                        .extra("clock_row", json!(row.row))
                        .reason(reason)
                        .writable_status_opt(status)
                        .build(),
                );
                result.extend(clock_offset_ranges(image, parser, &rows)?);
            }
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 4. Thermal policy maximum operating temperature (`max_operating_temperature`)
// ---------------------------------------------------------------------------

fn max_temp_stock_c(device: u16) -> Option<i64> {
    match device {
        // GB20x
        0x2B85 => Some(90),
        0x2BB1 => Some(93),
        0x2BB4 => Some(92),
        0x2C02 | 0x2C05 => Some(88),
        0x2C18 | 0x2C59 => Some(89),
        0x2C33 => Some(96),
        0x2D04 => Some(87),
        0x2F04 => Some(85),
        // Turing
        0x1E02 | 0x1E07 | 0x1E30 | 0x1E81 | 0x1F06 | 0x1F07 => Some(89),
        0x1E84 | 0x1E87 | 0x2187 => Some(88),
        0x1E90 | 0x1E91 | 0x1E93 | 0x1F10 | 0x1F11 | 0x2191 => Some(102),
        0x1F08 => Some(86),
        0x1F82 => Some(92),
        0x1F83 => Some(95),
        0x2182 => Some(90),
        0x2184 | 0x21C4 => Some(91),
        // Ampere
        0x2203 | 0x2507 | 0x2582 | 0x2584 => Some(92),
        0x2204 | 0x2206 | 0x2208 | 0x220A | 0x2230 | 0x2414 | 0x2482 | 0x2484 | 0x2486 | 0x2487 | 0x24C9 | 0x2501
        | 0x2503 | 0x2544 => Some(93),
        0x2231..=0x2233 => Some(90),
        0x2235 => Some(88),
        0x249C | 0x249D | 0x24A0 | 0x24DC | 0x2520 | 0x25A0 | 0x25A2 | 0x25A9 => Some(105),
        0x24B0 => Some(98),
        0x2531 | 0x2571 => Some(95),
        0x25B0 => Some(94),
        // Ada
        0x2684 | 0x2702 | 0x2704 | 0x2705 | 0x2783 | 0x2786 | 0x2803 | 0x2805 | 0x2882 => Some(90),
        0x26B1 | 0x26B2 | 0x27B1 => Some(91),
        0x2730 | 0x27E0 | 0x2860 | 0x28A0 | 0x28E1 => Some(105),
        0x27B0 => Some(95),
        0x27B2 => Some(98),
        0x28B0 => Some(96),
        _ => None,
    }
}

fn max_temp_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), thermal policy table parser (version 0x20)",
        "observation": "each 48-byte entry is unpacked as 2b3w10d; byte 0 is the policy class and an entry with class 0 is skipped; the three words after byte 1 are shifted left by 3 (1/32 C to 1/256 C) and handed to the policy together",
        "set_tested": false,
    })
}

fn max_temp_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "observation": "entry 0 is class 1 with byte 1 = 1 on every image and stores three equal temperatures: 90 C on every RTX 5090, 88 C on the RTX 5080 and 5070 Ti, 85 C on the RTX 5070, 87 C on the RTX 5060 Ti, 92 C on the RTX PRO 6000 Max-Q, 93 C on the RTX PRO 6000 Workstation, 96 C on the RTX PRO 4000 SFF and 89 C on the RTX 5050, 5080 and 5090 Laptop GPUs; entries 1 and 4 store 105 C (entry 4: 103 C on the laptops); the laptops alone store a second class 1 entry with byte 1 = 1, entry 2 at 87/75/87 C, whose role was not traced; the ASUS XOC and MSI Lightning images keep the temperatures and set byte 0 of entries 0, 1 and 4 to 0",
    })
}

fn max_temp_nvml_evidence() -> Value {
    extend_json_object(
        nvml_capture(),
        json!({
            "source": "read-only nvidia-smi capture",
            "relation": "'GPU Current Temp' + 'GPU Current T.Limit Temp' = stored entry 0 temperature",
            "scope": "five reviewed GB20x devices: two RTX PRO 6000 Max-Q, an RTX 5080, an RTX 5070 Ti and an RTX PRO 4000 SFF",
        }),
    )
}

fn legacy_max_temp_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_tu10x.bin for Turing, gsp_ga10x.bin for Ampere and Ada), thermal policy table parser (version 0x10)",
        "observation": "the header is read as 7b1w1b (10 bytes) or 7b1w2b (11 bytes) and each 40-byte entry as 2b3w8d; an entry with class 0 is skipped and class 1 is read; the three words after byte 1 are shifted left by 3 (1/32 C to 1/256 C) and handed to the policy together; header bytes 4, 5, 6 and 9 are kept as four policy indices (0xff: none), the fields the version 0x20 parser (GB20x) fills from its header bytes 7..10, and at load the driver drops the index from byte 9 (sets it to 0xff) when it does not name a policy it read; on GB20x that index (header byte 10 there) names entry 0, the maximum operating temperature, on every image but the XOC-style ones (0xff, every entry disabled)",
        "set_tested": false,
    })
}

fn legacy_max_temp_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Turing, Ampere and Ada VBIOS corpus",
        "observation": "header byte 9 names entry 0 on every desktop and workstation image and on the Turing and Ampere laptop images, entry 1 on the Ada laptop images, and none (0xff) on the Turing XOC images, whose entries are all disabled; the named entry is class 1 with three equal temperatures, one value per product: 86 to 98 C on desktop and workstation products, 102 C on the Turing laptop and Max-Q products, 105 C on the Ampere and Ada laptops; the Ampere and Ada laptop images also store an enabled 89 C entry that no header byte names",
    })
}

fn legacy_max_temp_nvml_evidence() -> Value {
    extend_json_object(
        nvml_capture(),
        json!({
            "source": "read-only nvidia-smi capture",
            "relation": "'GPU Current Temp' + 'GPU Current T.Limit Temp' = the temperature of the entry header byte 9 names (entry 0, 96 C); 'GPU Target Temperature Specification' = the first temperature of the entry header byte 4 names (88 C)",
            "scope": "one RTX 2000 Ada (95.07.47.00.19): a desktop entry with byte 1 (thermal channel) = 0; not checked on the laptop and Max-Q entries, which have byte 1 = 1",
        }),
    )
}

const MAX_TEMP_DISABLED_REASON: &str = "read-only: the thermal policy entry that holds the maximum operating temperature is disabled on this image (byte 0 = 0, as on XOC-style images), so its temperature is not applied; the editor does not enable it";
const MAX_TEMP_UNEQUAL_REASON: &str = "read-only: the three temperatures of the thermal policy entry that holds the maximum operating temperature differ on this image; the editor writes them only together";
const MAX_TEMP_UNRECOGNIZED_REASON: &str = "read-only: the thermal policy entry that holds the maximum operating temperature does not have the reviewed layout (GB20x: entry 0, class 1 with byte 1 = 1; Turing, Ampere and Ada: a class 1 entry that header byte 9 names)";
const MAX_TEMP_NO_POLICY_REASON: &str = "read-only: the thermal policy table of this image names no maximum operating temperature policy (header byte 9 = 0xff, as on XOC-style images), so none is applied; the editor does not add one";
const MAX_TEMP_LOWER_LIMIT_REASON: &str = "read-only: this image also stores a lower temperature limit of the same kind that the table header does not name (as on Ampere and Ada laptop images); which one limits the GPU first is not known, so the editor keeps both as stored";

/// Thermal policy maximum operating temperature (`max_operating_temp_c`).
pub fn max_operating_temperature(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    struct TempEntryView {
        byte1: u8,
        temperature_offset: usize,
        temperatures_raw: [i16; 3],
    }

    let (index, entry, reason, others, lower, evidence, device) = match parser {
        RomBackend::Blackwell(bw) => {
            let Some(table) = bw.thermal_policies()? else {
                return Ok(Vec::new());
            };
            let e = table.entries[0];
            let raw = e.temperatures_raw;
            let reason = if e.policy_class == 0 {
                Some(MAX_TEMP_DISABLED_REASON)
            } else if e.policy_class != 1 || e.byte1 != 1 || raw[0] <= 0 {
                Some(MAX_TEMP_UNRECOGNIZED_REASON)
            } else if !(raw[0] == raw[1] && raw[1] == raw[2]) {
                Some(MAX_TEMP_UNEQUAL_REASON)
            } else {
                None
            };
            let others: Vec<String> = table.entries[1..]
                .iter()
                .filter(|x| x.policy_class == 1 && x.byte1 == 1)
                .map(|x| {
                    let temps = x
                        .temperatures_raw
                        .iter()
                        .map(|&t| format_g(f64::from(t) / 32.0))
                        .collect::<Vec<_>>()
                        .join("/");
                    format!("entry {} ({temps} C)", x.index)
                })
                .collect();
            (
                0usize,
                Some(TempEntryView {
                    byte1: e.byte1,
                    temperature_offset: e.temperature_offset,
                    temperatures_raw: raw,
                }),
                reason,
                others,
                Vec::new(),
                vec![
                    max_temp_firmware_evidence(),
                    max_temp_corpus_evidence(),
                    max_temp_nvml_evidence(),
                ],
                bw.legacy.device,
            )
        }
        RomBackend::Table(tbl) => {
            let Some(table) = tbl.thermal_policies()? else {
                return Ok(Vec::new());
            };
            let idx = usize::from(table.max_temp_index);
            let found = table.entries.get(idx);
            let mut lower = Vec::new();
            let reason = if idx == 0xFF {
                Some(MAX_TEMP_NO_POLICY_REASON)
            } else if let Some(e) = found {
                let raw = e.temperatures_raw;
                if !(e.policy_class == 0 || e.policy_class == 1) || raw[0] <= 0 {
                    Some(MAX_TEMP_UNRECOGNIZED_REASON)
                } else if e.policy_class == 0 {
                    Some(MAX_TEMP_DISABLED_REASON)
                } else if !(raw[0] == raw[1] && raw[1] == raw[2]) {
                    Some(MAX_TEMP_UNEQUAL_REASON)
                } else {
                    for other in &table.entries {
                        let oraw = other.temperatures_raw;
                        if other.index != e.index
                            && !table.role_indices.contains(&(other.index as u8))
                            && other.policy_class == 1
                            && oraw[0] == oraw[1]
                            && oraw[1] == oraw[2]
                            && oraw[0] > 0
                            && oraw[0] < raw[0]
                        {
                            lower.push(format!(
                                "entry {} ({} C)",
                                other.index,
                                format_g(f64::from(oraw[0]) / 32.0)
                            ));
                        }
                    }
                    if lower.is_empty() {
                        None
                    } else {
                        Some(MAX_TEMP_LOWER_LIMIT_REASON)
                    }
                }
            } else {
                Some(MAX_TEMP_UNRECOGNIZED_REASON)
            };
            let view = found.map(|e| TempEntryView {
                byte1: e.byte1,
                temperature_offset: e.temperature_offset,
                temperatures_raw: e.temperatures_raw,
            });
            (
                idx,
                view,
                reason,
                Vec::new(),
                lower,
                vec![
                    legacy_max_temp_firmware_evidence(),
                    legacy_max_temp_corpus_evidence(),
                    legacy_max_temp_nvml_evidence(),
                ],
                tbl.legacy().device,
            )
        }
    };

    let current = entry.as_ref().map(|e| f64::from(e.temperatures_raw[0]) / 32.0);
    let stock = max_temp_stock_c(device);
    let editable = reason.is_none() && can_edit(image, parser);
    let (offsets, floor, ceiling) = if editable {
        let cur = current.expect("editable implies entry present");
        let ceil = match stock {
            Some(s) => cur.max((s + MAX_TEMP_RAISE_C) as f64),
            None => cur,
        };
        let fl = cur.min(MAX_TEMP_FLOOR_C as f64);
        let at = entry
            .as_ref()
            .expect("editable implies entry present")
            .temperature_offset;
        let starts = match parser {
            RomBackend::Table(tbl) => tbl.copy_offsets(at, 6)?,
            RomBackend::Blackwell(_) => vec![at],
        };
        let mut offs = Vec::with_capacity(starts.len() * 3);
        for start in starts {
            offs.push(start);
            offs.push(start + 2);
            offs.push(start + 4);
        }
        (offs, Some(fl), Some(ceil))
    } else {
        (Vec::new(), None, None)
    };

    let limits = match stock {
        Some(s) => format!("from 40 C up to 3 C above the stock {s} C of this product"),
        None => {
            "from 40 C up to the stored value (this product has no reviewed stock value, so it can only be lowered)"
                .to_string()
        }
    };
    let caveat = if !others.is_empty() {
        format!(
            "; this image also stores {}, a policy of the same kind whose role was not traced and that may limit the GPU first, so raising this value may have no effect",
            others.join(", ")
        )
    } else {
        String::new()
    };
    let named = if is_blackwell(parser) {
        "thermal policy entry 0".to_string()
    } else {
        format!("thermal policy entry {index} (the one header byte 9 names)")
    };
    let relation = if is_blackwell(parser) || entry.as_ref().is_none_or(|e| e.byte1 == 0) {
        "nvidia-smi current temperature + T.Limit equals it".to_string()
    } else {
        format!(
            "on desktop cards nvidia-smi current temperature + T.Limit equals it; this entry is on another thermal channel, byte 1 = {}, where that was not checked",
            entry.as_ref().unwrap().byte1
        )
    };

    let final_reason = match reason {
        Some(r) => r.to_string(),
        None => format!(
            "experimental: the three temperatures (1/32 C, written together) of {named}, which the driver reports as the maximum operating temperature ({relation}); {limits}; byte 0 and the other entries stay as stored{caveat}; not hardware-tested"
        ),
    };

    let mut builder = field("max_operating_temp_c", "Max operating temperature", "C")
        .current_opt_f64(current)
        .bounds_opt_f64(floor, ceiling)
        .editable(editable)
        .evidence(evidence)
        .offsets(offsets)
        .encoding(if editable { Encoding::I16 } else { Encoding::None })
        .scale_i64(32)
        .stored_units("1/32 C")
        .writable_status_opt(if editable { None } else { Some("unsupported") })
        .experimental(true)
        .value_semantics(MAX_TEMP_SEMANTICS)
        .extra("thermal_policy", json!(index))
        .extra("stock_c", json!(stock))
        .reason(final_reason);
    if matches!(parser, RomBackend::Table(_)) && !lower.is_empty() {
        builder = builder.extra("lower_limits", json!(lower));
    }
    Ok(vec![builder.build()])
}

// ---------------------------------------------------------------------------
// 5. Factory static GPC/memory offsets and rated boost (`factory_clocks`)
// ---------------------------------------------------------------------------

fn factory_clock_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), factory clock record readers",
        "observation": "at boot one reader maps each array-A entry through a descriptor table chosen by the clocks table HAL (entry 0: the GPC domain, its value copied to the companion domain; entry 1: the memory clock domain), looks the domain up and reads the entry's flag: 0 skips the entry, 1 stores its 32-bit kHz value as the domain's static frequency delta and any other flag fails the read; the delta is stored for the domain class that every GB20x clocks table row (usage 2, the GPC and memory clock rows included) gets, and refused for fixed rows; the function that applies a static delta to a clock loads the 32-bit value sign-extended, divides it by 1000 with a signed division (truncating toward zero to whole MHz), adds it to the clock in MHz and returns 0 when the sum is negative, so the value is a signed kHz offset and a negative one lowers the clock; a second reader writes each array-B entry with flag 1, in MHz, into a performance-state clock entry",
        "set_tested": false,
    })
}

fn factory_clock_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "observation": "the record header is 10 07 05 02 05 02 00 on every image; vendor factory-OC images set entry A0 (flag 1) to their factory GPC offset and entry B1 to their rated boost clock: 120/2655 MHz on an RTX 5090 Aorus Master, 195/2730 MHz on three other RTX 5090 images (ASUS ROG, MSI Lightning), 45/2580 MHz on the ASUS XOC images, 30/2640 MHz on an RTX 5080, 120/2572 MHz on an RTX 5070 Ti, 60/2572 MHz on an RTX 5070 and 30/2602 MHz on two RTX 5060 Ti; the Founders Edition, reference RTX 5070, notebook and RTX PRO images store zeros with flag 0; entries A1 and B0 are 0 with flag 0 everywhere",
    })
}

fn legacy_factory_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_tu10x.bin for Turing, gsp_ga10x.bin for Ampere and Ada), factory clock record reader",
        "observation": "the same array-A reader as on GB20x, in both firmware images: the header must have version 0x10 and is read as 6b when it is 6 bytes long (Turing) and as 7b when it is longer (header byte 6 is kept as a clock flag); the descriptor table is the same in both images, and its entry for the GV clocks HAL of the Turing (v0x35), Ampere and Ada (v0x40) clocks tables maps A0 to the GPC domain (copied to its companion domain) and A1 to the memory clock domain; flag 0 skips an entry, 1 stores the value as the domain's static frequency delta (applied as on GB20x), any other value fails the read; the Ampere and Ada clocks table loader gives every row of one usage the same domain class (usage 1: one the reader accepts; usage 0, fixed: refused); the GPC and memory clock rows have usage 1 on every Turing, Ampere and Ada image; on Turing, whose clocks table loader was not traced, two vendor images ship with A1 enabled",
        "set_tested": false,
    })
}

fn legacy_factory_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Turing, Ampere and Ada VBIOS corpus",
        "observation": "the header is 10 06 05 02 05 02 on every Turing image and 10 07 05 02 05 02 00 on every Ampere and Ada image except three Ada factory-OC images (two RTX 4090, one RTX 4080) with byte 6 = 1; factory-OC images set A0 (flag 1) and B1: 75/1650, 135/1800 and 120/1680 MHz on RTX 2080 Ti images, 120/1890 MHz on an RTX 2080, 30/1845 on an RTX 2080 SUPER, 15 to 60 MHz on RTX 2060/2070 and GTX 16 images; 15 to 45 MHz on RTX 30 images (RTX 3060 to 3090 Ti); 60/2625 MHz on RTX 4090 images, 15/2595 and 75/2640 MHz on RTX 4080 images, 15/2565 MHz on an RTX 4070 SUPER; two RTX 3060 Ti images, an RTX 3070, an RTX 4060, two RTX 4060 Ti and a GTX 1660 Ti laptop image set A0's flag to 1 with 0 MHz, and an RTX 3060, an RTX 4080 SUPER and an RTX 4070 image set B1 alone; the TITAN RTX image stores 60 MHz with flag 0, which the driver skips; Founders Edition, reference, workstation and laptop images store zeros with flag 0; A1 is enabled on two Turing images only (70 and 400 MHz) and B0 nowhere",
    })
}

fn factory_memory_units_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Turing VBIOS corpus",
        "observation": "an RTX 2080 factory-OC image stores A0/B1 = 120/1890 MHz and A1 = 70 MHz with flag 1: its vendor rates that board at 1890 MHz boost and 14140 MT/s memory, 7000 + 70 = 7070 MHz of memory clock, so A1 is in the memory clock scale nvidia-smi and MSI Afterburner show (half the transfer rate)",
    })
}

const FACTORY_OFFSET_FRACTION_REASON: &str = "read-only: the stored factory offset is not a whole number of MHz, which no reviewed image stores; the driver uses it truncated to whole MHz";
const FACTORY_UNREVIEWED_REASON: &str = "read-only: the factory clock record or the clocks table of this image does not have the reviewed layout (a record header, or an entry flag other than 0 or 1, that the driver refuses; a clocks table the editor does not read), so the editor keeps the record as stored";
const FACTORY_BOOST_REASON: &str = "read-only: the rated boost clock of the factory clock record (entry B1); the driver writes it into a performance-state clock entry, and the editor keeps it as stored";

struct FactoryOffsetSpec {
    index: usize,
    key: &'static str,
    label: &'static str,
    limit: i64,
    semantics: &'static str,
    note: &'static str,
}

const FACTORY_OFFSETS: [FactoryOffsetSpec; 2] = [
    FactoryOffsetSpec {
        index: 0,
        key: "factory_gpc_offset_mhz",
        label: "Factory GPC offset (vendor overclock)",
        limit: FACTORY_OFFSET_LIMIT_MHZ,
        semantics: FACTORY_OFFSET_SEMANTICS,
        note: "experimental: the factory GPC offset (entry A0 of the factory clock record: a flag and a signed kHz value), which the driver applies at boot as the GPC clock frequency delta while the flag is 1; -500..+500 MHz in whole MHz (the driver truncates to whole MHz); a negative value lowers the clock; a value other than 0 sets the entry's flag, so on a ROM whose entry is off (flag 0, whatever value it stores) it turns one on (not tested on such ROMs); 0 turns it off with flag 0 and 0 kHz, as ROMs without a factory offset store it, so such a ROM goes back to its own bytes even after an edited copy was saved; 0 on an entry that already reads 0 keeps its bytes; a separate mechanism from the GPC curve offset, so both apply; the rated boost (entry B1) stays as stored; values far from the stock one can make the card unstable; not hardware-tested",
    },
    FactoryOffsetSpec {
        index: 1,
        key: "factory_memory_offset_mhz",
        label: "Factory memory offset (vendor overclock)",
        limit: FACTORY_MEMORY_OFFSET_LIMIT_MHZ,
        semantics: FACTORY_MEMORY_OFFSET_SEMANTICS,
        note: "experimental: the factory memory offset (entry A1 of the factory clock record: a flag and a signed kHz value), which the driver applies at boot as the memory clock frequency delta while the flag is 1, in the memory clock that nvidia-smi and MSI Afterburner show (7000 MHz on 14 Gbps GDDR6); tools that show the transfer rate, such as nvidia-settings, and the memory offset floor and ceiling of this editor show twice this number; -5000..+5000 MHz in whole MHz; a negative value lowers the clock; a value other than 0 sets the entry's flag, so on a ROM whose entry is off (flag 0, whatever value it stores) it turns one on (not tested on such ROMs); 0 turns it off with flag 0 and 0 kHz, as ROMs without a factory offset store it, so such a ROM goes back to its own bytes even after an edited copy was saved; 0 on an entry that already reads 0 keeps its bytes; values far from the stock one can make the memory unstable or keep the card from starting; not hardware-tested",
    },
];

fn mhz_value(khz: i64) -> Value {
    if khz % 1000 == 0 {
        json!(khz / 1000)
    } else {
        json_f64((khz as f64) / 1000.0)
    }
}

struct FactoryEntryView {
    offset: usize,
    flag: u8,
    khz: i64,
}

#[allow(clippy::too_many_arguments)]
fn build_factory_offset(
    parser: &RomBackend,
    entry: Option<FactoryEntryView>,
    spec: &FactoryOffsetSpec,
    evidence: Vec<Value>,
    writable: bool,
    blocked: Option<&str>,
    rated_boost_mhz: Option<Option<Value>>,
) -> VbiosResult<FieldBinding> {
    let Some(entry) = entry else {
        let mut none_extras = vec![("factory_entry".to_string(), json!(spec.index))];
        if let Some(boost_opt) = rated_boost_mhz {
            none_extras.push(("rated_boost_mhz".to_string(), boost_opt.unwrap_or(Value::Null)));
        }
        return Ok(field(spec.key, spec.label, "MHz")
            .editable(false)
            .evidence(evidence)
            .writable_status("unsupported")
            .experimental(true)
            .value_semantics(spec.semantics)
            .reason(blocked.unwrap_or(FACTORY_UNREVIEWED_REASON))
            .extras(none_extras)
            .build());
    };
    let mut extras = Vec::new();
    if let Some(boost_opt) = rated_boost_mhz {
        extras.push(("rated_boost_mhz".to_string(), boost_opt.unwrap_or(Value::Null)));
    }
    extras.push(("factory_entry".to_string(), json!(spec.index)));
    let effective = if entry.flag == 1 { entry.khz } else { 0 };
    let whole = effective % 1000 == 0;
    let current_val = mhz_value(effective);
    let editable = writable && whole && blocked.is_none();
    let reason = if editable {
        spec.note
    } else if let Some(b) = blocked {
        b
    } else if whole {
        spec.note
    } else {
        FACTORY_OFFSET_FRACTION_REASON
    };
    extras.push(("stored_flag".to_string(), json!(entry.flag)));
    if !editable {
        return Ok(field(spec.key, spec.label, "MHz")
            .current_value(Some(current_val))
            .editable(false)
            .evidence(evidence)
            .stored_units("kHz")
            .writable_status("unsupported")
            .experimental(true)
            .value_semantics(spec.semantics)
            .reason(reason)
            .extras(extras)
            .build());
    }
    let current_int = effective / 1000;
    let lo = (-spec.limit).min(current_int);
    let hi = spec.limit.max(current_int);
    let at = entry.offset;
    let offsets = match parser {
        RomBackend::Table(tbl) => tbl.copy_offsets(at, 5)?,
        RomBackend::Blackwell(_) => vec![at],
    };
    let stored = parser.blob()[at..at + 5].to_vec();
    let zero_chunk = if effective == 0 { stored } else { pack_flag_i32(0, 0) };
    let copies = offsets.len();
    let mut layout: Vec<LayoutEntry> = Vec::with_capacity((hi - lo + 1) as usize);
    for mhz in lo..=hi {
        let chunk = if mhz != 0 {
            pack_flag_i32(1, (mhz * 1000) as i32)
        } else {
            zero_chunk.clone()
        };
        layout.push((mhz, vec![chunk; copies]));
    }
    Ok(field(spec.key, spec.label, "MHz")
        .current_i64(current_int)
        .bounds_i64(lo, hi)
        .editable(true)
        .evidence(evidence)
        .offsets(offsets)
        .encoding(Encoding::PadI32)
        .scale_i64(1)
        .layout(layout)
        .stored_units("kHz")
        .experimental(true)
        .value_semantics(spec.semantics)
        .reason(spec.note)
        .extras(extras)
        .build())
}

/// Factory static GPC/memory offsets and rated boost (`factory_*_mhz`).
pub fn factory_clocks(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    struct FactoryRecordView {
        reviewed: bool,
        offsets: Vec<FactoryEntryView>,
        boost: Option<u32>,
    }

    let record = match parser {
        RomBackend::Blackwell(bw) => {
            let Some(rec) = bw.factory_clocks()? else {
                return Ok(Vec::new());
            };
            let boost = if rec.reviewed && rec.clocks[1].flag == 1 {
                Some(rec.clocks[1].khz)
            } else {
                None
            };
            FactoryRecordView {
                reviewed: rec.reviewed,
                offsets: rec
                    .offsets
                    .into_iter()
                    .map(|e| FactoryEntryView {
                        offset: e.offset,
                        flag: e.flag,
                        khz: i64::from(e.khz),
                    })
                    .collect(),
                boost,
            }
        }
        RomBackend::Table(tbl) => {
            let Some(rec) = tbl.factory_clocks()? else {
                return Ok(Vec::new());
            };
            let boost = if rec.reviewed && rec.clocks[1].flag == 1 {
                Some(rec.clocks[1].khz)
            } else {
                None
            };
            FactoryRecordView {
                reviewed: rec.reviewed,
                offsets: rec
                    .offsets
                    .into_iter()
                    .map(|e| FactoryEntryView {
                        offset: e.offset,
                        flag: e.flag,
                        khz: i64::from(e.khz),
                    })
                    .collect(),
                boost,
            }
        }
    };

    let evidence = if is_blackwell(parser) {
        vec![factory_clock_firmware_evidence(), factory_clock_corpus_evidence()]
    } else {
        vec![legacy_factory_firmware_evidence(), legacy_factory_corpus_evidence()]
    };
    let clocks_read = load_clock_rows(parser).is_ok();
    let blocked = if record.reviewed && clocks_read {
        None
    } else {
        Some(FACTORY_UNREVIEWED_REASON)
    };
    let writable = can_edit(image, parser);
    let boost_mhz = record.boost.map(|khz| mhz_value(i64::from(khz)));

    let mut result = Vec::with_capacity(3);
    for spec in &FACTORY_OFFSETS {
        let entry = if record.reviewed {
            record.offsets.get(spec.index).map(|e| FactoryEntryView {
                offset: e.offset,
                flag: e.flag,
                khz: e.khz,
            })
        } else {
            None
        };
        let mut sources = evidence.clone();
        if spec.index == 1 {
            sources.push(factory_memory_units_evidence());
        }
        let rated_boost = if spec.index == 0 { Some(boost_mhz.clone()) } else { None };
        result.push(build_factory_offset(
            parser,
            entry,
            spec,
            sources,
            writable,
            blocked,
            rated_boost,
        )?);
    }
    if let Some(boost_val) = boost_mhz {
        result.push(
            field("factory_rated_boost_mhz", "Factory rated boost clock", "MHz")
                .current_value(Some(boost_val))
                .editable(false)
                .evidence(evidence)
                .writable_status("unsupported")
                .value_semantics("stored-factory-rated-boost")
                .reason(FACTORY_BOOST_REASON)
                .build(),
        );
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 6. Read-only placeholder fields (`unknown_fields`)
// ---------------------------------------------------------------------------

/// Read-only placeholder fields (`current_limit_a`, `ocp_limit_a`, fallback `memory_offset_max_mhz`, `msvdd_rel_max_mv`).
pub fn unknown_fields(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let mut current_reason = "per-policy units/semantics require independent evidence";
    if let Ok(items) = power_current::input_current(image, parser) {
        if items.iter().any(|b| b.descriptor.key == "input_current_rated_ma") {
            current_reason = "generic current mapping unknown; the reviewed 12 V input policy uses input_current_*_ma";
        }
    }
    let mut result = vec![
        field("current_limit_a", "Input current limit", "A")
            .editable(false)
            .reason(current_reason)
            .build(),
        field("ocp_limit_a", "Overcurrent protection limit", "A")
            .editable(false)
            .reason("generic OCP mapping unknown; reviewed per-rail output ceilings use *_output_ocp_max_ma")
            .build(),
    ];

    let family = metadata(image).architecture.family;
    let is_legacy_family = matches!(family, Family::Ada | Family::Ampere | Family::Turing);
    let known_memory = is_legacy_family
        && memory(image, parser)
            .map(|items| items.iter().any(|b| b.descriptor.key == "memory_offset_max_mhz"))
            .unwrap_or(false);
    if is_legacy_family && !known_memory {
        result.push(
            field("memory_offset_max_mhz", "Memory offset ceiling", "MHz")
                .editable(false)
                .reason("memory domain and MHz/table conversion need independent validation")
                .build(),
        );
    }

    let single_legacy = match parser {
        RomBackend::Table(tbl) if matches!(tbl.family(), Family::Ampere | Family::Turing) => tbl
            .rail_equations()
            .map(|rows| rows.iter().map(|r| r.rail_index).collect::<BTreeSet<_>>().len() == 1)
            .unwrap_or(false),
        _ => false,
    };
    if family == Family::Ada || single_rail(parser) || single_legacy {
        result.push(
            field("msvdd_rel_max_mv", "MSVDD REL ceiling", "mV")
                .editable(false)
                .writable_status("unsupported")
                .reason("this recognized single-rail layout exposes only logic/NVVDD")
                .build(),
        );
    }
    Ok(result)
}
