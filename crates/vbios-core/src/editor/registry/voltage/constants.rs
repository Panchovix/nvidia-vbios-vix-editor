//! Voltage evidence records, reason text constants, and shared internal helpers.

use crate::editor::registry::common::{
    ampere_structural_evidence, extend_json_object, format_g, json_f64, json_i64, turing_structural_evidence,
    REL_FLOOR_MV_ADA, REL_FLOOR_MV_GB20X,
};
use crate::errors::FormatResult;
use crate::families::Family;
use crate::rom::blackwell::InstalledHook;
use crate::rom::image::RomBackend;
use crate::rom::tables::{TableRom, SOURCE};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Upper encoding bound in mV matching Python `0x7FFFFFFF / 1000`.
pub(super) const MAX_UV_MV: f64 = (0x7FFF_FFFFu32 as f64) / 1000.0;

/// Ordering group shared by NVVDD fixed REL/ALT (and Turing evaluated VMIN / flat follow-OV).
pub(super) const FIXED_GROUP: &str = "nvvdd-rel-alt";

/// Lowest fixed value of a VMIN tree root or per-chip VMIN equation across all families (mV).
pub(super) const VMIN_TREE_FLOOR_MV: i64 = 450;

/// Ada NVVDD REL ceiling tested note.
pub(super) const ADA_REL_TESTED: &str =
    "tested on hardware: on an RTX 2000 Ada a 1100 mV REL ceiling moved the evaluated REL";

/// Read-only reason when REL and ALT follow OV.
pub(super) const FOLLOW_OV_CLAMP_REASON: &str =
    "read-only: REL and ALT follow OV: set the flat value with nvvdd_rel_alt_follow_ov_mv";

/// Read-only reason when REL alone follows OV (no ALT selector).
pub(super) const FOLLOW_OV_REL_CLAMP_REASON: &str =
    "read-only: REL follows OV: set the flat value with nvvdd_rel_alt_follow_ov_mv";

/// Read-only reason for `nvvdd_rel_alt_follow_ov` while runtime hooks occupy the selectors.
pub(super) const FOLLOW_OV_HOOKS_REASON: &str =
    "read-only while runtime voltage-offset hooks hold the NVVDD selectors this switch moves: set runtime_voltage_offsets to 0 and save first";

/// Read-only reason for `nvvdd_rel_alt_follow_ov_mv` while the follow-OV switch is 0.
pub(super) const FOLLOW_OV_SWITCH_OFF_REASON: &str =
    "read-only while nvvdd_rel_alt_follow_ov is 0: set it to 1, save, open the copy, then set this value";

/// GB20x REL floor editable reason.
pub(super) const REL_FLOOR_REASON: &str =
    "the clamp minimum (floor) of the REL equation; REL is the higher of the chip value and this floor, up to the REL ceiling (the clamp maximum); the floor stays at most the OV value of the rail, so REL and VMIN (kept below REL) stay at or below OV; the chip value comes from the fused leakage (about 990 to 1000 mV on RTX PRO 6000 Max-Q boards with a raised ceiling); tested on hardware: on three RTX PRO 6000 Max-Q boards (Linux driver 615.78.08, Linux loader) floors of 1100 mV on both rails, with the ceilings at 1125 mV, made the driver evaluate REL at 1100 mV on NVVDD and MSVDD without a runtime request; a tuning tool's runtime voltage offset still adds to the floor on drivers that apply it (on an RTX PRO 4000 SFF with the same floors, -100 mV gave 1000 mV), while on drivers that ignore runtime rail offsets on RTX 50 cards the VBIOS is the way to raise REL; more voltage means more heat, power and wear; removing the override brings the card back";

/// Ada REL floor editable reason prefix.
pub(super) const ADA_REL_FLOOR_REASON: &str =
    "experimental: the clamp minimum (floor) of the REL equation, in every chain; REL is the value of a temperature equation that falls as the GPU heats up (with the stock clamps, above about 97 C), kept between this floor and the REL ceiling (the clamp maximum), so the floor is the REL of a hot GPU, and a floor equal to the ceiling holds REL there at every temperature; the floor stays at most the OV value of the rail, so REL and VMIN (kept below REL) stay at or below OV; not hardware-tested (raising the clamp maximum of the same equation is: on an RTX 2000 Ada it moved the evaluated REL); more voltage means more heat, power and wear; removing the override brings the card back";

/// Hardware-tested suffix for `runtime_voltage_offsets`.
pub(super) const RUNTIME_OFFSETS_TESTED: &str =
    "tested on hardware on one RTX PRO 4000 SFF (Linux, driver 615.78.08): the VFE masks and selectors the GSP firmware reports matched the hooks, and a runtime tool wrote the hook variables";

/// Lowest VMIN offered per family (mV).
pub(super) fn vmin_floor_mv(family: &str) -> i64 {
    match family {
        "gb20x" => 450,
        _ => 400,
    }
}

/// Lowest REL floor offered per family (mV).
pub(super) fn rel_floor_mv(family: &str) -> i64 {
    match family {
        "ada" => REL_FLOOR_MV_ADA,
        _ => REL_FLOOR_MV_GB20X,
    }
}

/// Flat follow-OV voltage bounds `(min_mv, max_mv)` per family.
pub(super) fn follow_ov_voltage_mv(family: &str) -> (i64, i64) {
    match family {
        "gb20x" => (850, 1560),
        "ada" => (830, 1560),
        "ampere" => (900, 1430),
        "turing" => (950, 1462),
        _ => (850, 1560),
    }
}

/// VFE voltage variable range `(min_mv, max_mv)` per family.
pub(super) fn vfe_voltage_range_mv(family: &str) -> (f64, f64) {
    match family {
        "turing" => (450.0, 1243.75),
        _ => (450.0, 1250.0),
    }
}

/// Ada/Ampere/Turing equation-kind refusal message.
pub(super) fn ada_equation_reason(kind: Option<&str>) -> &'static str {
    match kind {
        Some("constant") => {
            "constant equation (zero slopes); a ceiling-only edit would not change the evaluated voltage"
        }
        Some("compare") => "compare expression; the evaluated voltage comes from child terms on fused (speedo) inputs",
        Some("fixed-point") => "fixed-point equation with an unverified output scale",
        _ => "equation shape outside the reviewed temperature-derated form",
    }
}

/// Read-only explanation for the rail INFO VMIN slot per family.
pub(super) fn vmin_slot_reason(family: &str) -> &'static str {
    match family {
        "gb20x" => {
            "rail INFO VMIN slot (row +0x21); the driver reports the evaluated VMIN of the row +0x13 equation (the *_vmin_mv field) and does not report this one"
        }
        "ada" => {
            "rail INFO VMIN slot (row byte 11); on an RTX 2000 Ada a new value here, in its equation and in the identical equation 1, did not change the driver VMIN, which follows the row byte 7 equation (nvvdd_vmin_mv)"
        }
        _ => {
            "rail INFO VMIN slot (row byte 11) as on Ada, where a new value here did not change the driver VMIN; the evaluated VMIN follows the row byte 7 equation (the *_vmin_mv field)"
        }
    }
}

/// Editable shape requirement description for evaluated VMIN per family.
pub(super) fn vmin_shapes(family: &str) -> &'static str {
    match family {
        "gb20x" => "a constant equation, or a min/max or compare tree root that nothing else uses, takes this edit",
        "ada" | "ampere" => {
            "a clamp that pins the value, or a tree root or per-chip equation that nothing else uses, takes this edit"
        }
        _ => "a clamp that pins the value takes this edit",
    }
}

/// Hardware-tested prose for constant/pinned NVVDD VMIN on GB20x and Ada.
pub(super) fn vmin_tested(family: &str) -> &'static str {
    match family {
        "gb20x" => {
            "tested on hardware: on an RTX 5080 800 -> 850 mV made the driver report VMIN 850 mV and the card idled at 850 mV"
        }
        _ => {
            "tested on hardware: on an RTX 2000 Ada the driver reported this value plus 90 mV (790 mV for 700 mV stored), and the offset may differ per board"
        }
    }
}

/// Capitalizes legacy family name (`"ada" -> "Ada"`, `"ampere" -> "Ampere"`, `"turing" -> "Turing"`).
pub(super) fn capitalize_family(family: &str) -> &'static str {
    match family {
        "ada" => "Ada",
        "ampere" => "Ampere",
        "turing" => "Turing",
        _ => "Gb20x",
    }
}

// ---------------------------------------------------------------------------
// Evidence builders (1:1 parity with Python registry.py)
// ---------------------------------------------------------------------------

pub(super) fn single_rail_evidence() -> Value {
    json!({
        "kind": "structural-row-comparison",
        "source": "reviewed single-rail Blackwell table layout",
        "scope": "RTX PRO 6000 Blackwell Workstation Edition 98.02.81.00.07 (10de:2bb1)",
        "format": "Blackwell rail30/05/41/01/00 (NVVDD only) and VFE30/0e/1d/ff/19",
        "observation": "NVVDD row identity, REL/ALT/OV/VMIN selector and boot offsets as in the reviewed split-rail row; MSVDD voltage devices disabled",
        "set_tested": false,
    })
}

pub(super) fn ada_voltage_evidence() -> Value {
    json!({
        "kind": "structural-selector-and-equation-rule",
        "source": SOURCE,
        "format": "Ada rail20/05/1f/01/00 row selectors REL +4, ALT +5, OV +6, VMIN +11 (u8, ff absent); VFE30/0b/19/32/19 with u16 equation count (header bytes 5/10) and u16 links (bytes 2/24)",
        "observation": "RTX 2000 Ada runtime INFO selectors REL 2, ALT absent, OV 4, VMIN 3 equal rail bytes +4/+5/+6/+11; every parseable Ada image keeps REL < ALT < VMIN = OV - 1 as the GET-reviewed GB20x rows; the editable kind is the hardware-tested REL shape: float quadratic in uV on sensed temperature, nonzero slope, no link and no reference from another equation",
        "set_tested": false,
    })
}

pub(super) fn ampere_voltage_evidence() -> Value {
    extend_json_object(
        ampere_structural_evidence(),
        json!({
            "source": SOURCE,
            "format": "Ampere rail 20/05/11 with one (01 00) or two (02 01) 17-byte rows; selectors REL +4, ALT +5, OV +6, VMIN +11 (u8, ff absent) as on Ada; VFE 30/09/19/32/18 with 24-byte equations, u8 count (header byte 5) and u8 links (byte 2; children bytes 11/12 and 15/16)",
            "observation": "every rail of every image keeps REL < ALT (if present) < VMIN = OV - 1; REL and OV are constant equations (value, minimum and maximum one constant) on all 35 images; ALT is constant (1100 mV) on the 18 desktop GeForce images and absent (selector 0xff) on the 17 workstation and laptop images; rail 1 of the two-rail GA102 images is named MSVDD by inference only (GPC runs on rail 0; XBAR, DRAM and DISP on rail 1)",
        }),
    )
}

pub(super) fn turing_voltage_evidence() -> Value {
    extend_json_object(
        turing_structural_evidence(),
        json!({
            "source": SOURCE,
            "format": "Turing rail 10/05/0e/01/00, one 14-byte nvgpu 1x row (vbios_voltage_rail_table_1x_entry): selectors REL +4, ALT +5, OV +6, boot voltage +8, VMIN limit +9 (u8, ff absent); VFE 30/09/19/14/18 with 20 variables, 24-byte equations, u8 count (header byte 5) and u8 links, as on Ampere",
            "observation": "every image but one keeps REL < ALT (if present) < BOOT = OV - 1, VMIN = OV + 1; the Galax HOF XOC image points REL and ALT at the OV equation (REL = ALT = OV = 1125 mV); REL, ALT and OV are constant equations on all 25 images (REL 1068.75 mV, 950 mV on three Max-Q and laptop images; ALT 1093.75 mV, 1118.25 mV on one partner RTX 2080 image, absent on the Quadro RTX 8000 and six Max-Q and laptop images; OV 1125 mV); the boot voltage equation is fixed point",
        }),
    )
}

pub(super) fn turing_vmin_evidence() -> Value {
    extend_json_object(
        turing_structural_evidence(),
        json!({
            "source": SOURCE,
            "format": "Turing rail row byte 9 (u8, nvgpu 1x vmin_limit_vfe_equ_idx) selects the VFE equation of the VMIN limit",
            "observation": "on all 25 images a float voltage output whose clamp pins 668-703.75 mV, referenced by no other equation or selector, with chained equations adding -112.5 to +75 mV: the shape of the Ada row byte 7 equation whose edit moved the driver VMIN (hardware test)",
        }),
    )
}

pub(super) fn rel_floor_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "format": "GB20x VFE equation (25 bytes) selected at rail row +0x0d: clamp minimum float32 uV at byte 3, maximum at byte 7; the evaluated REL is the equation clamped to them (plus its next equation)",
        "observation": "every GB20x REL equation is a type 7 polynomial of the fused leakage (IDDQ), but the NVVDD one of the vendor XOC images, which select the OV constant; clamped to 875..900 mV (RTX PRO 6000 Max-Q), 850..850 mV (RTX PRO 4000 SFF), 900..1080 mV (RTX PRO 6000 Workstation), 900 to 1100..1120 mV (GeForce desktops), 960..1025 mV (RTX 5080 and 5090 Laptop GPU) and 900..1025 mV (RTX 5050 Laptop GPU); with the clamp maximum raised to 1125 mV the driver reported REL 990 to 1000 mV on three RTX PRO 6000 Max-Q (the chip value), so the GSP applies an edited clamp",
        "set_tested": false,
    })
}

pub(super) fn rel_floor_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "set_tested": true,
        "source": "edited images loaded as an override (Linux loader, Linux driver 615.78.08); read-only driver rail status",
        "scope": "three RTX PRO 6000 Blackwell Max-Q and one RTX PRO 4000 Blackwell SFF, NVVDD and MSVDD; other boards are untested",
        "observed": "with nvvdd_rel_equation_min_mv and msvdd_rel_equation_min_mv at 1100 mV and both REL ceilings at 1125 mV, the driver evaluated REL at 1100 mV on NVVDD and MSVDD of the Max-Q boards with no runtime request (their chip value, the REL reported with only the ceiling raised: about 990 to 1000 mV); on the RTX PRO 4000 SFF a runtime request of 1000 mV on both rails (a -100 mV offset written by a tuning tool) evaluated 1000 mV, so a runtime offset still adds to the floor where the driver applies it",
    })
}

pub(super) fn ada_rel_floor_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ada VBIOS corpus",
        "format": "Ada VFE equation (25 bytes) selected at rail row byte 4: clamp minimum float32 uV at byte 3, maximum at byte 7, in every chain; the evaluated REL is the equation clamped to them",
        "observation": "the temperature-derated REL equations (float quadratics on the sensed temperature, falling 2.7 to 5.7 mV per degree C, no next equation) are clamped to 900..940 mV (RTX 4000 SFF Ada) up to 1060..1100 mV (RTX 4070); with those clamps their value stays above the maximum up to about 97 C and reaches the minimum at about 105 to 110 C; on an RTX 2000 Ada a raised clamp maximum moved the evaluated REL (hardware test)",
        "set_tested": false,
    })
}

pub(super) fn gb20x_vmin_evidence() -> Vec<Value> {
    vec![
        json!({
            "kind": "read-only-rail-status-correlation",
            "source": "read-only driver rail status",
            "set_tested": false,
            "format": "GB20x rail row +0x13 (u16) selects the VFE equation of the evaluated VMIN",
            "observation": "the driver VMIN equals that equation on the RTX 5080 (constant 800 mV on both rails) and the RTX PRO 4000 SFF (min/max trees, 630 mV NVVDD and 655 mV MSVDD); the rail INFO VMIN slot (+0x21) holds a 900 or 750 mV constant that the driver does not report; a third-party driver dump shows the VMIN_LOGIC perf limit carrying the +0x13 equation index",
        }),
        json!({
            "kind": "hardware-test",
            "source": "edited image loaded as an override; read-only driver rail status",
            "set_tested": true,
            "scope": "RTX 5080 (10de:2c02), NVVDD",
            "observed": "equation minimum, maximum and value 800 -> 850 mV: the driver reported VMIN 850 mV and the idle voltage was 850 mV",
        }),
    ]
}

pub(super) fn ada_vmin_evidence() -> Vec<Value> {
    vec![json!({
        "kind": "hardware-test",
        "source": "edited image loaded as an override; read-only driver rail status",
        "set_tested": true,
        "scope": "RTX 2000 Ada 95.07.47.00.19 (10de:28b0)",
        "format": "Ada rail row byte 7 (u8) selects the VFE equation of the evaluated VMIN",
        "observed": "that equation pins 560 mV with its clamp; driver VMIN 650 mV; with the clamp at 700 mV in both chains the driver reported 790 mV, the clamp value plus 90 mV both times; a new row byte 11 equation did not change the driver VMIN",
    })]
}

pub(super) fn gb20x_vmin_tree_evidence() -> Value {
    json!({
        "kind": "firmware-static-analysis",
        "source": "GSP-RM 615.78.08 (gsp_ga10x.bin): VFE equation parser 0x119dd48, common constructor 0x1bfa140, min/max export 0x16c4f7c, compare export 0x16c4ea8 and common export 0x16c4de0; GB20x VBIOS corpus; saved read-only driver rail status and VFE variable captures",
        "format": "GB20x VFE equation (25 bytes): the output clamp floats (bytes 3 and 7), the variable and the next link (bytes 2 | 24 << 8) are read into the common equation fields for every kind, before the per-kind switch; min/max (2): children bytes 11/12 | 15/16 << 8, maximum when byte 13 bit 0 is set; compare (3): function byte 17 (0 ==, 1 >=, 2 >), children bytes 15/16 | 19/20 << 8, criterion float at byte 11 or, with output byte 23 bit 4 set, the value of the equation named by the u16 at bytes 11..12",
        "observation": "the rail row +0x13 roots of the RTX PRO 6000 (Workstation, Max-Q), RTX PRO 4000 SFF, RTX 5060 Ti and notebook rows and the RTX 5090 MSVDD row are unclamped min/max trees: fixed floors and a table of values indexed by a fused bin chosen by temperature band (on the RTX PRO 6000 Max-Q below 60 C, 60 to 100 C and from 101 C), with speedo and temperature terms; evaluated with these rules and each chip's fuses, the trees give the VMIN the driver reported, rounded up to 5 mV, on all seven tree rails measured (three RTX PRO 6000 Max-Q: 690/715, 675/690 and 640/640 mV; RTX PRO 4000 SFF 630/655 mV; RTX 5090 MSVDD 880 mV); this match does not depend on any output clamp; GSP-RM copies the clamp of every equation kind unchecked, and the min/max, compare, quadratic and polynomial exports (0x16c4f7c, 0x16c4ea8, 0x16c5040, 0x16c5104) all call the common export 0x16c4de0, which writes its minimum and maximum for the evaluator; NVIDIA ships finite clamps on quadratic, polynomial and compare equations and on none of the min/max equations",
        "inferred": "that the evaluator (not in the GSP-RM image) applies the output clamp of a min/max root as it does for the other kinds; no hardware data shows an output clamp applied on any node but a quadratic (the RTX 2000 Ada VMIN test)",
        "set_tested": false,
    })
}

pub(super) fn table_vmin_tree_evidence() -> Value {
    json!({
        "kind": "firmware-static-analysis",
        "source": "GSP-RM 615.78.08 (gsp_ga10x.bin): VFE equation parser 0x119dd48, common constructor 0x1bfa140, compare export 0x16c4ea8, quadratic export 0x16c5040 and common export 0x16c4de0; Ada and Ampere VBIOS corpus",
        "format": "Ada (25-byte) and Ampere (24-byte) VFE equations: the output clamp floats (bytes 3 and 7) are read into the common equation fields for every kind, and the compare and quadratic exports both call the common export, which writes the minimum and maximum for the evaluator; compare (3) children bytes 15/16 (| 19/20 << 8 on Ada); a fused input is a type 4 VFE variable whose range is stored at bytes 1 and 5",
        "observation": "the row byte 7 equation of 13 GA104/GA106 images is an unclamped compare root that picks one chain per fused bin, each a base value with fuse and temperature terms; on ten Ada images it is a quadratic on a fused input whose clamp is its own range over that input (for example 640 to 780 mV), followed by chained terms; on the RTX 2000 Ada the same quadratic has a single fused value and its clamp pins it; NVIDIA ships finite clamps on compare equations (the GPC curve roots) and none on a VMIN tree root",
        "inferred": "that the evaluator applies the output clamp of a compare root as it does for a quadratic; a pinned quadratic clamp moved the driver VMIN on the RTX 2000 Ada (hardware test)",
        "set_tested": false,
    })
}

pub(super) fn ada_vmin_clone_evidence() -> Value {
    json!({
        "kind": "firmware-static-analysis",
        "source": "GSP-RM 615.78.08 (gsp_ga10x.bin), VFE equation parser 0x119dd48; RTX 4090 95.02.18 and 95.02.3C images",
        "format": "Ada VFE equation (25 bytes): next link bytes 2 | 24 << 8; clock programming entry (C+0x0c, 15 bytes): VFE equation byte 3 | byte 13 << 8",
        "observation": "the 95.02.3C images store a pinned 15 mV voltage constant in the first unused slot of the 95.02.18 image and link the row byte 7 VMIN equation as its next equation; the memory clock entries from 810 MHz up name that constant (on 95.02.18 they name their own equations), the 405 MHz entry names its own; the parser reads all u16-counted entries, skips unused ones (type 0) wherever they are and builds a type-1 equation in any slot",
        "inferred": "that the constant is the NVVDD floor of those memory clocks, and that the driver accepts a copy of the VMIN equation in an unused slot (the per-kind constructors and later link checks were not traced)",
        "set_tested": false,
    })
}

pub(super) fn legacy_directory_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "format": "GB20x legacy image v3 object directory (objects 0xfa, 0xbd first), SHA384 per object, directory digest at legacy+0x209",
        "observation": "every hash and digest matches on every GB20x image of the corpus; object 0x21 spans exactly the rail table (P+0x68) and object 0x35 holds it too; the vendor XOC images update both hashes, the digest and the legacy image checksum",
    })
}

pub(super) fn follow_ov_evidence() -> Value {
    json!({
        "kind": "vendor-image-comparison",
        "source": "ASUS RTX 5090 XOC and MSI RTX 5090 Lightning images",
        "observation": "against the stock ASUS RTX 5090 image the XOC images point the NVVDD REL and ALT selectors (row +0x0d and +0x0f) at the OV equation, a constant 1200 mV, so REL = ALT = OV; their VFE equations and MSVDD row are unchanged",
        "set_tested": false,
    })
}

pub(super) fn follow_ov_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "source": "edited image loaded as an override",
        "set_tested": true,
        "scope": "one RTX 5090",
        "observed": "the copy with REL and ALT following OV loaded without problems",
    })
}

pub(super) fn ada_follow_ov_evidence() -> Value {
    json!({
        "kind": "structural-selector-rule",
        "source": "Ada VBIOS corpus, 21 parseable images",
        "format": "Ada rail row REL +4 and ALT +5 (u8) in the legacy image of every chain; additive image checksum",
        "observation": "every parseable image selects a constant 1200 mV OV equation and keeps REL < ALT < VMIN = OV - 1; no Ada image points REL or ALT at OV; row byte 10 holds 2, the REL index, on every image: its meaning is unknown and the field leaves it",
        "set_tested": false,
    })
}

pub(super) fn ampere_follow_ov_evidence() -> Value {
    extend_json_object(
        ampere_structural_evidence(),
        json!({
            "source": SOURCE,
            "format": "Ampere NVVDD rail row (row 0) REL +4 and ALT +5 (u8) in the legacy image of every chain; the constant VFE equation (24 bytes) OV +6 selects: clamp minimum and maximum and constant (bytes 3, 7 and 11), written in every chain",
            "observation": "every image selects a constant 1100 mV OV equation on each rail and keeps REL < ALT (if present) < VMIN = OV - 1; no Ampere image points REL or ALT at OV; no other rail row selector or evaluated VMIN byte (row byte 7), VFE equation or clock programming, FLL or voltage policy entry uses the NVVDD OV constant; row byte 10 holds 2 on the NVVDD row and 3 on the MSVDD row, whatever equation that index holds: its meaning is unknown and the fields leave it",
        }),
    )
}

pub(super) fn turing_follow_ov_evidence() -> Value {
    extend_json_object(
        turing_structural_evidence(),
        json!({
            "source": SOURCE,
            "format": "Turing rail row (nvgpu 1x) REL +4 and ALT +5 (u8) in the legacy image of both banks; the constant VFE equation (24 bytes) OV +6 selects: clamp minimum and maximum and constant (bytes 3, 7 and 11), written in both banks; the clock programming 3.5 (C+0x0c), FLL descriptor 1.0 (C+0x10) and voltage policy 1x (P+0x70) entries read at their nvgpu layouts",
            "observation": "every image selects a constant 1125 mV OV equation that no other rail row selector (boot voltage +8 and VMIN limit +9 included), VFE equation or clock programming, FLL or voltage policy entry uses; the Galax HOF XOC image points REL and ALT at it (REL = ALT = OV = 1125 mV) and leaves its stock REL and ALT constants unused",
        }),
    )
}

pub(super) fn follow_ov_table_evidence(family: Family) -> (Value, Value) {
    match family {
        Family::Ada => (ada_follow_ov_evidence(), ada_voltage_evidence()),
        Family::Ampere => (ampere_follow_ov_evidence(), ampere_voltage_evidence()),
        _ => (turing_follow_ov_evidence(), turing_voltage_evidence()),
    }
}

pub(super) fn follow_ov_voltage_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "format": "GB20x VFE equation (25 bytes): type (byte 0), variable (byte 1), next link (bytes 2 | 24 << 8), clamp minimum and maximum (bytes 3 and 7), constant and slopes (bytes 11, 15 and 19), output unit (byte 23); NVVDD rail row selectors REL +0x0d, ALT +0x0f and OV +0x11 in the legacy image",
        "observation": "the NVVDD OV selector picks a constant 1200 mV equation on every GB20x image; only that selector uses it on the RTX 5090, 5070 and 5060 Ti images (REL and ALT too on the vendor XOC ones); the MSVDD row word +0x15 also selects it on the two-rail RTX PRO 6000, RTX PRO 4000 SFF and notebook images; the u16 values of the clock programming table include its index on those images, the RTX PRO 6000 Workstation, the RTX 5080 and the RTX 5070 Ti, and those of the FLL table on all of them but the RTX 5080 and 5070 Ti; every image keeps its unused VFE slots (type 0) clean at the end of the table",
        "set_tested": false,
    })
}

pub(super) fn ada_follow_ov_voltage_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ada VBIOS corpus",
        "format": "Ada VFE equation (25 bytes) selected at rail row byte 6 (OV): clamp minimum and maximum (bytes 3 and 7) and constant (byte 11), written in every chain",
        "observation": "every parseable Ada image selects a constant 1200 mV OV equation (zero slopes, no next equation) that no other rail row selector, evaluated VMIN byte (row byte 7), VFE equation or clock programming, FLL or voltage policy entry uses; row byte 20 holds 4 on every image, whatever its OV index (4 on the images without ALT), as byte 10 holds 2, the REL index: their meaning is unknown, and the field leaves them",
        "set_tested": false,
    })
}

pub(super) fn runtime_offsets_evidence() -> Value {
    json!({
        "kind": "third-party-layout",
        "source": "mVolt+ 0.50.9 and 0.50.11 (Windows), \"Voltage offsets (experimental)\"; static analysis of what it writes, no code reused",
        "format": "GB20x rail row words REL +0x0d, ALT +0x0f, OV +0x11 and VMIN +0x13 (u16, legacy image) of each rail; per present word a VFE variable (29 bytes, a byte copy of the stock type-9 template 09 00x8 07 08 00 04 00x5 10 00x10) and a VFE equation (25 bytes: 01, the variable, next link low byte, clamp -1250000.0 and +1250000.0, constant 0, slope 1.0, curvature 0, 02, next link high byte) that links the original equation, in the first unused VFE entries (variables, then equations, in word order); the word then selects that equation; VFE header 30 0e 1d ff 19 00 (bytes 0..5) and 00 00 01 08 05 00 20 (bytes 7..13)",
        "observation": "a runtime tool writes the variable, a VALUE in uV within +-1.25 V, through the NVIDIA VFE variable control (RM control 0x2080e0b4, NvAPI PerfVfeVarSetControl), which mVolt+ uses on RTX 50 cards where the driver ignores rail voltage offsets (Windows 621.01 and newer); with the variable at its stored 0 every limit equals its original equation, so values fixed in those equations still apply; whether a driver applies a written value was not tested here; the GSP-RM 615 and 620 VFE parsers read the hook like any type-1 equation (the evaluator was not traced), and the VMIN hook links a min/max root on most images, a link no NVIDIA image has",
        "set_tested": false,
    })
}

pub(super) fn runtime_offsets_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "observation": "every GB20x image has that VFE header, a BIT P token of 0x138 bytes, the template in variables 4, 5, 11, 12 and 13, and its unused VFE variables and equations (type 0) as one block at the end of each table, with room for every hook (the fewest: 9 unused equations on a notebook image with 6 words); the vendor XOC images select one equation for NVVDD REL, ALT and OV (each word gets its own hook linking it, as mVolt+ installs them); on the RTX PRO 6000 Max-Q images the first two unused variables hold leftover bytes",
        "set_tested": false,
    })
}

pub(super) fn ada_fixed_evidence() -> Value {
    json!({
        "kind": "structural-selector-and-equation-rule",
        "source": SOURCE,
        "format": "Ada VFE equation selected at rail row byte 4 (REL) or 5 (ALT): float quadratic voltage output with zero slopes, no link and no reference; clamp maximum (byte 7) and constant (byte 11) written in every chain, clamp minimum (byte 3) kept",
        "observation": "REL is such a constant on the RTX 4090, 4080 and RTX 4000 Ada images and ALT on the 4090, 4080, 4080 SUPER, 4070 Ti SUPER and 4060 ones, each with minimum = maximum = constant; every OV is a constant 1200 mV; on an RTX 2000 Ada a REL ceiling edit (a temperature-derated REL) moved the evaluated REL",
        "set_tested": false,
    })
}

pub(super) fn turing_fixed_evidence() -> Value {
    extend_json_object(
        turing_structural_evidence(),
        json!({
            "source": SOURCE,
            "format": "Turing rail row selectors REL (+4) and ALT (+5), nvgpu 1x rel_limit_vfe_equ_idx and alt_rel_limit_vfe_equ_idx, name constant VFE equations: value = clamp maximum (the stock images also store it as the minimum), no slope, no link and no reference from another equation; clamp maximum (byte 7) and constant (byte 11) written in every chain, clamp minimum (byte 3) kept",
            "observation": "REL 1068.75 mV (950 mV on three Max-Q and laptop images), ALT 1093.75 mV (1118.25 mV on one partner RTX 2080 image), OV 1125 mV on every image, the ASUS XOC image included; the Galax HOF XOC image selects the OV equation for REL and ALT instead; the values match the commonly reported Turing voltage caps (not verified here)",
        }),
    )
}

pub(super) fn ampere_fixed_evidence() -> Value {
    extend_json_object(
        ampere_structural_evidence(),
        json!({
            "source": SOURCE,
            "format": "Ampere rail row selectors REL (+4) and ALT (+5) of each rail name constant VFE equations: value = clamp maximum (the stock images also store it as the minimum), no slope, no link and no reference from another equation; clamp maximum (byte 7) and constant (byte 11) written in every chain, clamp minimum (byte 3) kept",
            "observation": "REL 900 to 1087.5 mV and OV 1100 mV on every rail of every image, ALT 1100 mV on the desktop GeForce images (absent on the workstation and laptop ones), each with minimum = maximum = constant; the two rails of the GA102 images select equations of their own",
        }),
    )
}

// ---------------------------------------------------------------------------
// Unified rail-equation view and cross-resolver helpers
// ---------------------------------------------------------------------------

/// Normalized role record spanning both `BlackwellRom::rail_equations` and `TableRom::rail_equations`.
#[derive(Debug, Clone)]
pub(super) struct RoleRecord {
    pub logical_rail_id: String,
    pub rail_index: usize,
    pub role: String,
    pub selector_offset: usize,
    pub selector_width_bits: u8,
    pub selector_raw: usize,
    pub absent: bool,
    pub boot_voltage_uv: u32,
    pub equation_offset: Option<usize>,
    pub maximum_offset: Option<usize>,
    pub output_minimum_uv: Option<f64>,
    pub output_maximum_uv: Option<f64>,
    pub layout_recognized: bool,
    pub runtime_hook: Option<InstalledHook>,
    pub equation_type: Option<u8>,
    pub output_unit_code: Option<u8>,
    pub output_flags: Option<u8>,
    pub equation_kind: Option<String>,
    pub editable_ceiling: Option<bool>,
    pub diagnostic: Option<String>,
}

pub(super) fn collect_role_records(parser: &RomBackend) -> FormatResult<Vec<RoleRecord>> {
    match parser {
        RomBackend::Blackwell(bw) => Ok(bw
            .rail_equations()?
            .into_iter()
            .map(|r| RoleRecord {
                logical_rail_id: r.logical_rail_id,
                rail_index: r.rail_index,
                role: r.role,
                selector_offset: r.selector_offset,
                selector_width_bits: r.selector_width_bits,
                selector_raw: r.selector_raw,
                absent: r.absent,
                boot_voltage_uv: r.boot_voltage_uv,
                equation_offset: r.equation_offset,
                maximum_offset: r.maximum_offset,
                output_minimum_uv: r.output_minimum_uv,
                output_maximum_uv: r.output_maximum_uv,
                layout_recognized: r.layout_recognized,
                runtime_hook: r.runtime_hook,
                equation_type: r.equation_type,
                output_unit_code: r.output_unit_code,
                output_flags: r.output_flags,
                equation_kind: None,
                editable_ceiling: r.editable_ceiling,
                diagnostic: r.diagnostic,
            })
            .collect()),
        RomBackend::Table(table) => Ok(table
            .rail_equations()?
            .into_iter()
            .map(|r| RoleRecord {
                logical_rail_id: r.logical_rail_id,
                rail_index: r.rail_index,
                role: r.role,
                selector_offset: r.selector_offset,
                selector_width_bits: r.selector_width_bits,
                selector_raw: usize::from(r.selector_raw),
                absent: r.absent,
                boot_voltage_uv: r.boot_voltage_uv,
                equation_offset: r.equation_offset,
                maximum_offset: r.maximum_offset,
                output_minimum_uv: r.output_minimum_uv,
                output_maximum_uv: r.output_maximum_uv,
                layout_recognized: r.layout_recognized,
                runtime_hook: None,
                equation_type: r.equation_type,
                output_unit_code: r.output_unit_code,
                output_flags: r.output_flags,
                equation_kind: r.equation_kind,
                editable_ceiling: r.editable_ceiling,
                diagnostic: None,
            })
            .collect()),
    }
}

pub(super) fn follow_ov_reason(follow: &BTreeSet<(String, String)>) -> &'static str {
    if follow.contains(&("NVVDD".to_string(), "ALT".to_string())) {
        FOLLOW_OV_CLAMP_REASON
    } else {
        FOLLOW_OV_REL_CLAMP_REASON
    }
}

pub(super) fn follow_ov_roles(parser: &RomBackend, records: &[RoleRecord]) -> FormatResult<BTreeSet<(String, String)>> {
    let roles: BTreeMap<&str, &RoleRecord> = records
        .iter()
        .filter(|r| r.logical_rail_id == "NVVDD")
        .map(|r| (r.role.as_str(), r))
        .collect();
    let Some(&ov) = roles.get("OV") else {
        return Ok(BTreeSet::new());
    };
    let Some(ov_off) = ov.equation_offset else {
        return Ok(BTreeSet::new());
    };
    if ov.absent {
        return Ok(BTreeSet::new());
    }
    let ov_const = match parser {
        RomBackend::Blackwell(bw) => bw.constant_equation(ov_off),
        RomBackend::Table(table) => table.constant_equation(ov_off)?,
    };
    if ov_const.is_none() {
        return Ok(BTreeSet::new());
    }
    let mut shared: BTreeSet<&str> = BTreeSet::new();
    for role in ["REL", "ALT"] {
        if let Some(&r) = roles.get(role) {
            if !r.absent && r.selector_raw == ov.selector_raw {
                shared.insert(role);
            }
        }
    }
    if shared.is_empty() {
        return Ok(BTreeSet::new());
    }
    shared.insert("OV");
    Ok(shared
        .into_iter()
        .map(|role| ("NVVDD".to_string(), role.to_string()))
        .collect())
}

/// Ada/Ampere highest value (uV) and reason note for a VMIN not kept below REL by edit checks.
pub(super) fn stock_vmin(parser: &RomBackend, rail: &str, what: &str) -> (Option<f64>, Option<String>) {
    let RomBackend::Table(table) = parser else {
        return (None, None);
    };
    let Ok(items) = table.rail_vmin() else {
        return (None, None);
    };
    let Some(item) = items.into_iter().find(|v| v.logical_rail_id == rail) else {
        return (None, None);
    };
    if item.tree.as_ref().is_some_and(|t| t.state == "stock") {
        if let Some(stock) = item.highest_uv {
            let note = format!(
                "VMIN is set per chip on this image and reaches {} mV with what its chained equations add, so the {what} stays at or above that (or the stored value, if lower) while VMIN is not fixed (nvvdd_vmin_mv)",
                format_g(stock / 1000.0)
            );
            return (Some(stock), Some(note));
        }
    }
    if let (Some(clone), Some(added)) = (&item.clone, item.added_uv) {
        let stock = clone.stock_uv + added.1;
        let note = format!(
            "the memory clock constant keeps the stock VMIN ({} mV), which reaches {} mV with what its chained equations add, so the {what} stays at or above that (or the stored value, if lower)",
            format_g(clone.stock_uv / 1000.0),
            format_g(stock / 1000.0)
        );
        return (Some(stock), Some(note));
    }
    (None, None)
}

/// Turing lowest fixed or flat NVVDD value (uV): max(boot_uv, pinned VMIN + max chained addition).
pub(super) fn turing_floor(table: &TableRom, boot_uv: u32) -> FormatResult<Option<f64>> {
    let items = table.rail_vmin()?;
    let Some(vmin) = items.into_iter().find(|v| v.logical_rail_id == "NVVDD") else {
        return Ok(None);
    };
    if !vmin.pinned {
        return Ok(None);
    }
    let (Some(val), Some(added)) = (vmin.value_uv, vmin.added_uv) else {
        return Ok(None);
    };
    Ok(Some((val + added.1).max(f64::from(boot_uv))))
}

/// Serializes an optional [`InstalledHook`] into the `selector.runtime_hook` descriptor object.
pub(super) fn attach_hook_selector(selector: &mut Value, hook: Option<InstalledHook>) {
    if let (Some(h), Some(obj)) = (hook, selector.as_object_mut()) {
        obj.insert(
            "runtime_hook".to_string(),
            json!({
                "word": h.word,
                "hook": h.hook,
                "variable": h.variable,
                "target": h.target,
                "hook_offset": h.hook_offset,
                "variable_offset": h.variable_offset,
            }),
        );
    }
}

/// Python-exact `min(int, float)` preserving JSON integer vs float type (`min(850, 850.0) -> 850`).
pub(super) fn py_min_int_f64(a: i64, b: f64) -> Value {
    if b < (a as f64) {
        json_f64(b)
    } else {
        json_i64(a)
    }
}

/// Python-exact `max(int, float)` preserving JSON integer vs float type (`max(1560, 1560.0) -> 1560`).
pub(super) fn py_max_int_f64(a: i64, b: f64) -> Value {
    if b > (a as f64) {
        json_f64(b)
    } else {
        json_i64(a)
    }
}

/// Formats `f64` matching Python's `str(float)` (e.g. `1068750.0` -> `"1068750.0"`, `700000.5` -> `"700000.5"`).
pub(super) fn py_float_str(v: f64) -> String {
    let s = format!("{v}");
    if v.is_finite() && !s.contains('.') && !s.contains(['e', 'E']) {
        format!("{s}.0")
    } else {
        s
    }
}
