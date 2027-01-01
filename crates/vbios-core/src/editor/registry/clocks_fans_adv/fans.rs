//! Fan channel count, PWM frequency, per-channel limits, curves, zero-RPM switch/temperatures/power,
//! and closed-loop control resolvers.

use crate::editor::registry::common::{
    ada, ampere_structural_evidence, can_edit, celsius_text, chain_copies, experimental_flag, extend_json_object,
    fan_stop_accepted, fan_stop_parameters, field, hardware_tested, is_blackwell, json_f64, json_i64, nvml_capture,
    turing, turing_structural_evidence, turing_xoc_evidence, FAN_ZERO_RPM_BITS, FAN_ZERO_RPM_POWER_FLOOR,
    FAN_ZERO_RPM_POWER_SEMANTICS, FAN_ZERO_RPM_TEMP_CEILING, FAN_ZERO_RPM_TEMP_FLOOR, TURING_UNTESTED,
};
use crate::editor::types::{CompanionEntry, CompanionWrite, Encoding, FieldBinding, LayoutEntry};
use crate::errors::{FormatResult, VbiosResult};
use crate::rom::blackwell::FAN_POLICY_FLAG_OFFSET;
use crate::rom::image::{BiosImage, RomBackend};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// 4-wire PWM fan specification band (Hz).
const FAN_PWM_BAND_HZ: (u32, u32) = (21_000, 28_000);

/// Bit 0 of the fan policy entry flag byte (`0x32`): closed-loop RPM target when set, open-loop PWM when clear.
const FAN_CLOSED_LOOP_BIT: u8 = 0x01;

/// Cooler row byte 0 value of every ROM that ships closed-loop bit 0 set.
const FAN_CLOSED_LOOP_COOLER: u8 = 2;

/// Fan-stop block byte range inside a 51-byte v0x20 fan policy entry: bytes `30..47`.
const FAN_STOP_BLOCK_START: usize = 30;
const FAN_STOP_BLOCK_SIZE: usize = 17;

/// Unset fan-stop block (16 zero bytes followed by `0xff`).
const FAN_STOP_UNSET: [u8; 17] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF];

/// Upper multiplier applied to stored zero-RPM power thresholds (`200 %`).
const FAN_ZERO_RPM_POWER_FACTOR: u64 = 2;

// ---------------------------------------------------------------------------
// Unified internal adapter over Blackwell and TableRom fan cooler tables
// ---------------------------------------------------------------------------

struct FanRow {
    index: usize,
    offset: usize,
    enable: u8,
    active: bool,
    pwm_frequency_hz: u32,
    pwm_frequency_offset: usize,
    level_minimum: u8,
    level_maximum: u8,
    rpm_minimum: u16,
    rpm_maximum: u16,
    curve_levels: [u8; 3],
    curve_points: [(u16, u16); 3],
    policy_offset: usize,
    policy_enable: u8,
    mapping_offset: usize,
    mapping_enable: u8,
    control_offset: Option<usize>,
    control_enable: u8,
    speed_offset: Option<usize>,
    speed_enable: u8,
    speed_rpm: u16,
    flag_offset: usize,
    flag_byte: u8,
    policy_copy_of: Option<usize>,
    policy_copy_offsets: Vec<usize>,
    stored: bool,
}

struct FanExtra {
    index: usize,
    policy_offset: usize,
    flag_offset: usize,
    flag_byte: u8,
    curve_levels: [u8; 3],
    curve_points: [(u16, u16); 3],
}

struct FanTable {
    offset: usize,
    channels: Vec<usize>,
    rows: Vec<FanRow>,
    extra_curves: Vec<FanExtra>,
}

/// Lightweight borrowed reference to either a channel row or an extra curve entry.
#[derive(Clone, Copy)]
struct FanEntryRef<'a> {
    index: usize,
    policy_offset: usize,
    flag_offset: usize,
    flag_byte: u8,
    curve_levels: [u8; 3],
    curve_points: [(u16, u16); 3],
    policy_copy_of: Option<usize>,
    policy_copy_offsets: &'a [usize],
}

impl FanRow {
    fn as_entry(&self) -> FanEntryRef<'_> {
        FanEntryRef {
            index: self.index,
            policy_offset: self.policy_offset,
            flag_offset: self.flag_offset,
            flag_byte: self.flag_byte,
            curve_levels: self.curve_levels,
            curve_points: self.curve_points,
            policy_copy_of: self.policy_copy_of,
            policy_copy_offsets: &self.policy_copy_offsets,
        }
    }
}

impl FanExtra {
    fn as_entry(&self) -> FanEntryRef<'_> {
        FanEntryRef {
            index: self.index,
            policy_offset: self.policy_offset,
            flag_offset: self.flag_offset,
            flag_byte: self.flag_byte,
            curve_levels: self.curve_levels,
            curve_points: self.curve_points,
            policy_copy_of: None,
            policy_copy_offsets: &[],
        }
    }
}

fn load_fan_table(parser: &RomBackend) -> FormatResult<Option<FanTable>> {
    match parser {
        RomBackend::Blackwell(bw) => {
            let Some(table) = bw.fan_coolers()? else {
                return Ok(None);
            };
            let rows = table
                .rows
                .into_iter()
                .map(|r| FanRow {
                    index: r.index,
                    offset: r.offset,
                    enable: r.enable,
                    active: r.active,
                    pwm_frequency_hz: r.pwm_frequency_hz,
                    pwm_frequency_offset: r.pwm_frequency_offset,
                    level_minimum: r.level_minimum,
                    level_maximum: r.level_maximum,
                    rpm_minimum: r.rpm_minimum,
                    rpm_maximum: r.rpm_maximum,
                    curve_levels: r.curve_levels,
                    curve_points: r.curve_points,
                    policy_offset: r.policy_offset,
                    policy_enable: r.policy_enable,
                    mapping_offset: r.mapping_offset,
                    mapping_enable: r.mapping_enable,
                    control_offset: Some(r.control_offset),
                    control_enable: r.control_enable,
                    speed_offset: Some(r.speed_offset),
                    speed_enable: r.speed_enable,
                    speed_rpm: r.speed_rpm,
                    flag_offset: r.flag_offset,
                    flag_byte: r.flag_byte,
                    policy_copy_of: None,
                    policy_copy_offsets: Vec::new(),
                    stored: r.stored,
                })
                .collect();
            let extra_curves = table
                .extra_curves
                .into_iter()
                .map(|c| FanExtra {
                    index: c.index,
                    policy_offset: c.policy_offset,
                    flag_offset: c.flag_offset,
                    flag_byte: c.flag_byte,
                    curve_levels: c.curve_levels,
                    curve_points: c.curve_points,
                })
                .collect();
            Ok(Some(FanTable {
                offset: table.offset,
                channels: table.channels,
                rows,
                extra_curves,
            }))
        }
        RomBackend::Table(tbl) => {
            let Some(table) = tbl.fan_coolers()? else {
                return Ok(None);
            };
            let blob = tbl.blob();
            let rows = table
                .rows
                .into_iter()
                .map(|r| {
                    let flag_offset = r.policy_offset + FAN_POLICY_FLAG_OFFSET;
                    let flag_byte = blob.get(flag_offset).copied().unwrap_or(0);
                    FanRow {
                        index: r.index,
                        offset: r.offset,
                        enable: r.enable,
                        active: r.active,
                        pwm_frequency_hz: r.pwm_frequency_hz,
                        pwm_frequency_offset: r.pwm_frequency_offset,
                        level_minimum: r.level_minimum,
                        level_maximum: r.level_maximum,
                        rpm_minimum: r.rpm_minimum,
                        rpm_maximum: r.rpm_maximum,
                        curve_levels: r.curve_levels,
                        curve_points: r.curve_points,
                        policy_offset: r.policy_offset,
                        policy_enable: r.policy_enable,
                        mapping_offset: r.mapping_offset,
                        mapping_enable: r.mapping_enable,
                        control_offset: r.control_offset,
                        control_enable: r.control_enable,
                        speed_offset: r.speed_offset,
                        speed_enable: r.speed_enable,
                        speed_rpm: r.speed_rpm,
                        flag_offset,
                        flag_byte,
                        policy_copy_of: r.policy_copy_of,
                        policy_copy_offsets: r.policy_copy_offsets,
                        stored: r.stored,
                    }
                })
                .collect();
            let extra_curves = table
                .extra_curves
                .into_iter()
                .map(|c| {
                    let flag_offset = c.policy_offset + FAN_POLICY_FLAG_OFFSET;
                    let flag_byte = blob.get(flag_offset).copied().unwrap_or(0);
                    FanExtra {
                        index: c.index,
                        policy_offset: c.policy_offset,
                        flag_offset,
                        flag_byte,
                        curve_levels: c.curve_levels,
                        curve_points: c.curve_points,
                    }
                })
                .collect();
            Ok(Some(FanTable {
                offset: table.offset,
                channels: table.channels,
                rows,
                extra_curves,
            }))
        }
    }
}

fn legacy_device(parser: &RomBackend) -> u16 {
    match parser {
        RomBackend::Blackwell(bw) => bw.legacy.device,
        RomBackend::Table(t) => t.legacy().device,
    }
}

// ---------------------------------------------------------------------------
// Evidence builders & static prose constants (exact parity with registry.py)
// ---------------------------------------------------------------------------

fn fan_evidence_gb20x() -> Vec<Value> {
    vec![
        json!({
            "kind": "structural-table",
            "format": "GB20x fan cooler table v0x10 at P+0x58 (object 0x1d); 9-byte header, four 26-byte rows",
            "observation": "header bytes 4..7 list exactly the rows with a nonzero byte 0 on all fourteen Blackwell sources; row bytes 11..13 hold 25000 or 27000, equal on the active rows; byte 13 is 0",
        }),
        json!({
            "kind": "read-only-nvml-correlation",
            "source": "read-only NVML capture",
            "set_tested": false,
            "api": "nvmlDeviceGetNumFans",
            "relation": "fan count = listed channels",
            "observed": "Max-Q 1, 5090 Matrix 3, 5080 2, 5070 Ti 2, SFF 1",
        }),
        json!({
            "kind": "third-party-tool-reading",
            "source": "mVolt BIOS override view",
            "use": "cross-check only",
            "observation": "mVolt shows fan layout 3 channels and PWM frequency 25 kHz on the 5090 Matrix, whose active rows hold 25000 at bytes 11..13",
        }),
    ]
}

fn nouveau_fan_evidence() -> Value {
    json!({
        "kind": "public-driver-source",
        "source": "Linux nouveau nvkm/subdev/bios/fan.c (MIT)",
        "observation": "reads the P+0x58 v0x10 cooler table; PWM frequency = 24-bit value at entry byte 0x0b",
    })
}

fn ada_fan_evidence() -> Vec<Value> {
    vec![
        json!({
            "kind": "structural-table",
            "format": "Ada fan cooler table v0x10 at P+0x58; 6-byte header, two 26-byte rows; per-channel policy, mapping, control and speed tables at P+0x5c/0x64/0xdc/0xe0",
            "observation": "header bytes 4..5 list exactly the rows with a nonzero byte 0 on the 15 GPU-driven Ada images; active rows hold 25000 or 27000 at bytes 11..13 and byte 13 is 0; row configuration bytes equal the GB20x rows 0/1; laptop images list no channel and enable none",
        }),
        nouveau_fan_evidence(),
        json!({
            "kind": "read-only-nvml-correlation",
            "source": "read-only NVML capture",
            "set_tested": false,
            "api": "nvmlDeviceGetNumFans",
            "relation": "fan count = listed channels",
            "observed": "RTX 2000 Ada 1",
        }),
    ]
}

fn ampere_fan_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            ampere_structural_evidence(),
            json!({
                "kind": "structural-table",
                "format": "Ampere fan tables: the Ada cooler, policy, mapping, control and speed tables at P+0x58/0x5c/0x64/0xdc/0xe0 with the same headers and entry sizes",
                "observation": "header bytes 4..5 list exactly the rows with a nonzero byte 0 on the GPU-driven images; active rows hold 25000 or 27000 at bytes 11..13 and byte 13 is 0; the RTX 3080/3090 boards (not the RTX 3080 Ti with two connector channels), the RTX 3060 8GB and the RTX 3050 6GB and 8GB leave the speed table disabled on every channel; laptops list no channel and enable none; the passive A40 tables disagree and keep no fan field; the RTX 3050 6GB and 8GB disable their second channel in every table but the policy table, whose entry 1 (thermal channel 1, a curve from 95 C) is enabled and named with entry 0 in the first policy mask of their one enabled control entry (byte 5 = 0x03): an extra curve stored at entry 1, where the other images store theirs at entries 2 and 3, which the editor shows as fan_extra_1; an HP OEM RTX 3060 12 GB image disables its second channel in every table but the policy table, whose entry 1 is enabled and byte for byte the channel 0 entry, while no enabled control entry names entry 1 in its policy masks (byte 5 = 0x05, as on the single-channel RTX 3060s, which disable entry 1; 0x0d/0x0e on the RTX 3080): a copy that drives no fan in GSP-RM (see the firmware entry), most likely unused, which the editor writes with its source",
            }),
        ),
        json!({
            "kind": "static-firmware-analysis",
            "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin): fan construct 0x12efa7c, control entry builder 0x12f135e and validator 0x12f9130, v0x20 fan policy dispatch 0x1b0ab80",
            "observation": "with a v0x20 policy table and the fan capability byte the GA102-GA107 initializer sets, GSP-RM builds each control table (P+0xdc) entry whose byte 0 is 1: byte 1 must be 0, byte 2 names a cooler row that must exist, bytes 3..4 must be nonzero (200 on every image) and bytes 5..8 and 9..12 are two nonempty masks of policy entries (the policies of the first share one control unit; the role of the second, 0x01 on every image, is unknown); the first names the enabled policy entries the control entry combines for its cooler, whatever their index (entries 0 and 1 on the RTX 3050 6GB and 8GB, 0 and 2 on the single-channel RTX 3060s); a v0x20 policy entry stores no cooler index and reaches a fan only through those masks, so an enabled entry that no enabled control entry names is built, validated and sent to the PMU with the others but linked to no fan in GSP-RM; what the PMU does with it was not examined",
            "set_tested": false,
        }),
        nouveau_fan_evidence(),
    ]
}

fn turing_fan_evidence() -> Vec<Value> {
    vec![
        extend_json_object(
            turing_structural_evidence(),
            json!({
                "kind": "structural-table",
                "format": "Turing fan tables: the Ada cooler (P+0x58, 10 06 1a 02) and mapping (P+0x64, 10 04 05 02) tables and a v0x10 policy table (P+0x5c, 10 06 36 02) with its own channel list (header bytes 4..5) and two 54-byte entries that keep the Ada and Ampere entry layout three bytes later (entry bytes 9..16 = 23 2b 0a 01 00 02 80 00, Ada bytes 6..13): levels at entry bytes 17..19 and three (1/32 C, RPM) curve points from byte 21; no control or speed table (the P token ends before their pointers)",
                "observation": "the cooler and policy lists agree and name exactly the enabled entries, with policy byte 2 and mapping byte 1 = channel, on the 18 GPU-driven images; active rows hold 25000 or 27000 at bytes 11..13 and byte 13 is 0, except on the MSI GTX 1650 (135000, RPM limits 0), whose PWM frequency, RPM limits and curve points stay read-only; Max-Q and laptop images list no channel and enable none; the GTX 1650 SUPER disables its fan 0 mapping entry while the other tables list it and keeps no fan field; the disabled entries hold bytes unlike the active ones, so the channel count stays read-only",
            }),
        ),
        nouveau_fan_evidence(),
        extend_json_object(
            turing_xoc_evidence(),
            json!({
                "observation": "the XOC image changes the PWM frequency 27 -> 25 kHz, the limits 0-100 % / 0-3000 RPM -> 30-100 % / 800-3600 RPM and the curve",
            }),
        ),
    ]
}

const TURING_FAN_CHANNELS_REASON: &str = "read-only: the Turing fan policy and mapping entries of a disabled channel hold bytes unlike the active ones and there is no control or speed table, so no other channel count is offered";
const FAN_POLICY_COPY_CHANNELS_REASON: &str = "read-only: a disabled fan channel of this image keeps a copy of an active channel's fan policy entry (curve, zero RPM temperatures and flags), most likely unused, which the editor writes together with its source; a channel count writes every channel's enable bytes, which would disable that copy or turn its channel on, so the count stays as stored";
const FAN_LOW_EXTRA_CHANNELS_REASON: &str = "read-only: this image stores an extra fan curve, which serves every active channel, in the fan policy entry of a disabled fan channel; a channel count writes every channel's enable bytes, which would disable that curve or turn its channel on, so the count stays as stored";

fn fan_limit_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "format": "fan cooler row bytes 2/3 (u8 %) and 14..15/16..17 (u16 RPM); policy entry bytes 14..16 (%) and three (1/32 C, RPM) curve points from byte 18; speed entry bytes 2..3 (u16 RPM)",
        "observation": "on every active row of the GB20x, Ada and Ampere corpus the row limits hold the channel's own policy curve (row minimum <= lowest curve point, highest curve point <= row maximum); the enabled policy curves past the cooler rows fit too, except on one Ada board whose second channel and one Ampere board whose two channels top out below them, and on a stock RTX 3090 blower image, which stores both extra curves at 1000/2203/3541 RPM and 30/55/80 %, starting below its 3000 RPM / 60 % row minimums; every curve rises strictly in temperature, RPM and level (channel curves 43-97 C, the other curves 92-108 C, three Ampere boards with a point off a whole degree); every enabled speed entry holds 0.51-0.79 of its row maximum RPM; byte 3 is 100; duplicate chains hold the same bytes; Ampere boards that stop the fan store 0 % and 0 RPM",
        "inferred": "the firmware accepts extra curves that start below the row minimums (that stock image ships them); the fan controller most likely runs the highest request of the curves that serve a fan and holds it inside the row limits, so a fan most likely never runs below its row minimum, whatever an extra curve requests; the fan controller code is encrypted, so this is not verified",
    })
}

fn fan_curve_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin): v0x20 fan policy, cooler row and control entry validators, fan policy export and fan controller load, read with the GA102-GA107 chip settings",
        "observation": "the fan policy validator checks each curve only against itself: temperatures rise strictly and levels and RPMs never fall, with no point compared with 100 % or with an RPM range; the cooler row validator checks each row only against itself: each maximum not below its minimum and the level maximum at most 100 %, with no lower bound on either minimum; the control entry validator reads neither curve points nor row limits; the policy export sends a curve's first and last points as its own minimum and maximum, and the load sends the cooler rows, policies and control entries to the fan controller without cross-checks; no load, validation or export path compares curve points with the row limits; the fan controller code is encrypted and was not examined",
        "set_tested": false,
    })
}

fn fan_control_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin): v0x20 fan policy entry parser, fan control unit, manual control and status of the fan cooler, read with the GA102-GA107 chip settings",
        "observation": "bit 0 of the policy flag byte (0x32) sets the control unit, which the policies a control entry combines must share; with bit 0 set (every enabled entry of the corpus but those of the ASUS XOC and MSI Lightning images, 0x16/0x06), a manual percent is clamped to 30-100 % and sets an RPM target linearly from the row minimum RPM at 30 % to the row maximum at 100 %, and the measured and target RPM are reported on the same scale; with bit 0 clear, a manual percent sets the PWM as a share of the level maximum, and the PWM between the level minimum and maximum is reported as 30-100 %; the level limits are validated and always sent to the fan controller, but with bit 0 set GSP-RM uses only the RPM limits for manual control and status",
        "set_tested": false,
    })
}

fn fan_limit_nvml() -> Value {
    extend_json_object(
        nvml_capture(),
        json!({
            "relation": "the driver fan percent maps linearly from 30 % = row minimum RPM to 100 % = row maximum RPM",
            "observed": "RTX 5080 (1050-3500 RPM): 73 % -> 2556 RPM, 79 % -> 2761-2774 (2555 and 2765 expected); RTX PRO 4000 SFF (3600-7300): 92 % -> 6887, 84 % -> 6438 (6877, 6454); RTX 5070 Ti (1050-3200): 68 % -> 2206-2213 (2217); RTX PRO 6000 Max-Q (1000-3350): 96 % -> 3213, 90 % -> 3010 (3216, 3014); the driver fan-speed range stays 30-100 % while row byte 2 is 10-22",
        }),
    )
}

fn fan_limit_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "source": "edited image loaded as an override; read-only NVML",
        "set_tested": true,
        "scope": "RTX 5080, both fan channels, fans under manual control",
        "observed": "speed maximum 3500 -> 4000 RPM: 72 % -> 2820 RPM and 30 % -> 1050 RPM, as the linear 30 % = minimum, 100 % = maximum map gives; level minimum 20 -> 10 %: the driver fan-speed range stays 30-100 %",
    })
}

fn fan_limit_tested(side: &str, unit: &str) -> &'static str {
    match (side, unit) {
        ("max", "rpm") => "hardware-tested on an RTX 5080: the driver runs 100 % at this speed and maps the percent linearly down to 30 % at the minimum; other boards not hardware-tested",
        ("min", "rpm") => "in the earlier RTX 5080 test, the driver's 30 % setting matched the unchanged 1050 RPM minimum; on another RTX 5080 a minimum lowered from 1050 to 900 RPM loaded, but 30 % still ran at about 1050-1110 RPM; what held that floor is unknown; other boards not hardware-tested",
        ("min", "pct") => "on an RTX 5080 a lower value left the driver fan-speed range at 30-100 %; other boards not hardware-tested",
        _ => "not hardware-tested",
    }
}

fn fan_hardware_tested_note(side: &str, unit: &str) -> Option<&'static str> {
    match (side, unit) {
        ("max", "rpm") => Some("tested on hardware: on an RTX 5080 a maximum raised from 3500 to 4000 RPM made the driver run 100 % at this speed and map the percent linearly down to 30 % at the minimum"),
        ("min", "rpm") => Some("tested on hardware: an RTX 4070 ran at 800 RPM at the driver's 30 % with the minimum level lowered to 15 % too (with the speed alone it stayed near 1050 RPM), and an RTX 3090 blower near 2000 RPM (issue #24), and a modded RTX 4080 32 GB blower at 1500 RPM, down from 3000, with the level at 15 % (PR #39); lower the minimum level with it"),
        ("min", "pct") => Some("tested on hardware: lowered with the minimum speed, to 15 % on an RTX 4070 (800 RPM) and to 30 % on an RTX 3090 blower (about 2000 RPM, issue #24); most likely the fan does not run slower than it spins at this level"),
        _ => None,
    }
}

const FAN_CURVE_TESTED: &str = "tested on hardware: point 1 at 2000 RPM and 45 % raised the idle speed of an HP RTX 3060 to about 2000 RPM (issue #22), and at 2000 RPM and 40 %, with the minimums lowered, an RTX 3090 blower idled near 2000 RPM (issue #24)";
const FAN_OPEN_LOOP_SPEED: &str = "bit 0 of this channel's fan policy flag byte (0x32) is clear (fan_closed_loop 0, as on the ASUS XOC and MSI Lightning images), so a manual percent sets the PWM as a share of the level maximum and GSP-RM uses neither speed limit for manual control or the reported percent (the fan controller still receives them); the hardware tests of the speed limits ran with bit 0 set; not hardware-tested with bit 0 clear";
const FAN_OPEN_LOOP_LEVEL: &str = "; bit 0 of this channel's fan policy flag byte (0x32) is clear (fan_closed_loop 0), so a manual percent sets the PWM as a share of the level maximum";
const FAN_OPEN_LOOP_CURVE_SPEED: &str = "; bit 0 of this curve's fan policy flag byte (0x32) is clear (fan_closed_loop 0), so a percent sets the PWM; on the one card tested that way the fans followed the level points of the curves, not the speed points (the fan controller code is encrypted, so this is not verified)";
const FAN_LOW_LEVEL_NOTE: &str = "; every GB20x ROM ships a level maximum of 100 % and no GB20x curve tops out below 81 %; on one ASUS ROG RTX 5090 whose channel 2 tachometer read 0 RPM (a damaged fan header), a copy with that channel's level maximum at 45 % and level points 2 and 3 of its curve and of both extra curves at 40 and 45 % loaded, and about two minutes after boot Windows removed the GPU as failing (issue #33); the cause is unknown, so lower these values far below stock with care";
const FAN_SHAPE_REASON: &str = "fan row or policy curves hold values outside the reviewed shape";

#[derive(Clone, Copy)]
enum FanUnitKind {
    TempC,
    Rpm,
    Pct,
}

struct FanLimitSpec {
    unit: &'static str,
    kind: FanUnitKind,
    noun: &'static str,
    units: &'static str,
    low_at: usize,
    high_at: usize,
    encoding: Encoding,
    ceiling: i64,
}

const FAN_LIMITS: [FanLimitSpec; 2] = [
    FanLimitSpec {
        unit: "rpm",
        kind: FanUnitKind::Rpm,
        noun: "speed",
        units: "RPM",
        low_at: 14,
        high_at: 16,
        encoding: Encoding::U16,
        ceiling: 32_767,
    },
    FanLimitSpec {
        unit: "pct",
        kind: FanUnitKind::Pct,
        noun: "level",
        units: "%",
        low_at: 2,
        high_at: 3,
        encoding: Encoding::U8,
        ceiling: 100,
    },
];

struct FanCurveSpec {
    unit: &'static str,
    kind: FanUnitKind,
    noun: &'static str,
    units: &'static str,
    stored_units: &'static str,
    first: usize,
    step: usize,
    encoding: Encoding,
    scale: i64,
    ceiling: i64,
}

const FAN_CURVE: [FanCurveSpec; 3] = [
    FanCurveSpec {
        unit: "temp_c",
        kind: FanUnitKind::TempC,
        noun: "temperature",
        units: "C",
        stored_units: "1/32 C",
        first: 18,
        step: 4,
        encoding: Encoding::U16,
        scale: 32,
        ceiling: 110 * 32,
    },
    FanCurveSpec {
        unit: "rpm",
        kind: FanUnitKind::Rpm,
        noun: "speed",
        units: "RPM",
        stored_units: "RPM",
        first: 20,
        step: 4,
        encoding: Encoding::U16,
        scale: 1,
        ceiling: 32_767,
    },
    FanCurveSpec {
        unit: "pct",
        kind: FanUnitKind::Pct,
        noun: "level",
        units: "%",
        stored_units: "%",
        first: 14,
        step: 1,
        encoding: Encoding::U8,
        scale: 1,
        ceiling: 100,
    },
];

// ---------------------------------------------------------------------------
// Core fan helpers
// ---------------------------------------------------------------------------

fn fan_unit(parser: &RomBackend, policy_offset: usize) -> u8 {
    parser.blob()[policy_offset + FAN_POLICY_FLAG_OFFSET] & FAN_CLOSED_LOOP_BIT
}

fn fan_points(entry: FanEntryRef<'_>, kind: FanUnitKind) -> [i64; 3] {
    match kind {
        FanUnitKind::TempC => [
            i64::from(entry.curve_points[0].0),
            i64::from(entry.curve_points[1].0),
            i64::from(entry.curve_points[2].0),
        ],
        FanUnitKind::Rpm => [
            i64::from(entry.curve_points[0].1),
            i64::from(entry.curve_points[1].1),
            i64::from(entry.curve_points[2].1),
        ],
        FanUnitKind::Pct => [
            i64::from(entry.curve_levels[0]),
            i64::from(entry.curve_levels[1]),
            i64::from(entry.curve_levels[2]),
        ],
    }
}

fn fan_shaped(entry: FanEntryRef<'_>) -> bool {
    let temps = fan_points(entry, FanUnitKind::TempC);
    let rpm = fan_points(entry, FanUnitKind::Rpm);
    let levels = fan_points(entry, FanUnitKind::Pct);
    temps[0] < temps[1]
        && temps[1] < temps[2]
        && rpm[0] <= rpm[1]
        && rpm[1] <= rpm[2]
        && levels[0] <= levels[1]
        && levels[1] <= levels[2]
        && temps[2] <= FAN_CURVE[0].ceiling
        && rpm[2] <= FAN_CURVE[1].ceiling
        && levels[2] <= FAN_CURVE[2].ceiling
}

fn policy_mirrors(entry: FanEntryRef<'_>, at: usize) -> Vec<usize> {
    let mut places = Vec::with_capacity(1 + entry.policy_copy_offsets.len());
    places.push(at);
    for &copy in entry.policy_copy_offsets {
        places.push(copy + at - entry.policy_offset);
    }
    places
}

fn policy_copy_rows(table: &FanTable) -> Vec<&FanRow> {
    table.rows.iter().filter(|r| r.policy_copy_of.is_some()).collect()
}

fn low_extra_curves(table: &FanTable) -> Vec<&FanExtra> {
    let n = table.rows.len();
    table.extra_curves.iter().filter(|c| c.index < n).collect()
}

fn policy_copy_note(table: &FanTable, entries: &[FanEntryRef<'_>]) -> (String, Option<Value>) {
    let copies: Vec<&FanRow> = policy_copy_rows(table)
        .into_iter()
        .filter(|r| entries.iter().any(|e| e.policy_copy_offsets.contains(&r.policy_offset)))
        .collect();
    if copies.is_empty() {
        return (String::new(), None);
    }
    let named = copies
        .iter()
        .map(|r| {
            let src = r.policy_copy_of.expect("filtered to Some");
            format!(
                "the channel {} fan policy entry in entry {} (fan channel {}, disabled)",
                src + 1,
                r.index,
                r.index + 1
            )
        })
        .collect::<Vec<_>>()
        .join(" and ");
    let note = format!(
        "; this image also keeps a copy of {named}, most likely unused, and the editor writes the same bytes there"
    );
    let attr = json!(copies
        .iter()
        .map(|r| json!({
            "entry": r.index,
            "copy_of": r.policy_copy_of.expect("filtered to Some"),
        }))
        .collect::<Vec<_>>());
    (note, Some(attr))
}

fn fan_untested(parser: &RomBackend, note: &str) -> String {
    if !turing(parser) {
        return note.to_string();
    }
    if note == "not hardware-tested" {
        TURING_UNTESTED.to_string()
    } else {
        format!("{note}; {TURING_UNTESTED}")
    }
}

fn fan_layouts(
    parser: &RomBackend,
    table: &FanTable,
    control_unit: bool,
) -> (usize, usize, Vec<usize>, Vec<LayoutEntry>) {
    let b = parser.blob();
    let active: Vec<&FanRow> = table.rows.iter().filter(|r| r.active).collect();
    if !policy_copy_rows(table).is_empty() || !low_extra_curves(table).is_empty() {
        return (active.len(), active.len(), Vec::new(), Vec::new());
    }
    let frequency = active[0].pwm_frequency_hz;
    let identity = |r: &FanRow| ([b[r.offset + 4], b[r.offset + 5]], b[r.offset + 10]);
    let first = &table.rows[0];
    let holds = |r: &FanRow| {
        table.extra_curves.iter().all(|c| {
            let ce = c.as_entry();
            fan_points(ce, FanUnitKind::Rpm)[2] <= i64::from(r.rpm_maximum)
                && fan_points(ce, FanUnitKind::Pct)[2] <= i64::from(r.level_maximum)
        })
    };
    let mut units = BTreeSet::new();
    for r in &active {
        units.insert(fan_unit(parser, r.policy_offset));
    }
    for c in &table.extra_curves {
        units.insert(fan_unit(parser, c.policy_offset));
    }

    let mut most = active.len();
    for row in &table.rows[most..] {
        let earlier_id = table.rows[..row.index].iter().any(|r| identity(r) == identity(row));
        let unit_mismatch = control_unit && !(units.len() == 1 && units.contains(&fan_unit(parser, row.policy_offset)));
        if earlier_id
            || row.pwm_frequency_hz != frequency
            || b[row.offset + 13] != 0
            || !row.stored
            || !holds(row)
            || unit_mismatch
        {
            break;
        }
        most += 1;
    }

    let mut least = active.len();
    for row in active[1..].iter().rev() {
        let earlier_id = table.rows[..row.index].iter().any(|r| identity(r) == identity(row));
        let enable_diff = row.enable != first.enable
            || row.policy_enable != first.policy_enable
            || row.mapping_enable != first.mapping_enable
            || row.control_enable != first.control_enable
            || row.speed_enable != first.speed_enable;
        if earlier_id || enable_diff || !holds(row) {
            break;
        }
        least -= 1;
    }

    let n = table.rows.len();
    let mut offsets = Vec::with_capacity(n + 5 * n);
    for i in 0..n {
        offsets.push(table.offset + 4 + i);
    }
    for r in &table.rows {
        offsets.push(r.offset);
    }
    for r in &table.rows {
        offsets.push(r.policy_offset);
    }
    for r in &table.rows {
        offsets.push(r.mapping_offset);
    }
    for r in &table.rows {
        offsets.push(r.control_offset.expect("non-Turing fan table has control_offset"));
    }
    for r in &table.rows {
        offsets.push(r.speed_offset.expect("non-Turing fan table has speed_offset"));
    }

    let mut layout = Vec::with_capacity(most - least + 1);
    for count in least..=most {
        let mut chunks: Vec<Vec<u8>> = Vec::with_capacity(n + 5 * n);
        for i in 0..n {
            chunks.push(vec![if i < count { i as u8 } else { 0xFF }]);
        }
        let pick = |r: &FanRow, val: u8, first_val: u8| -> Vec<u8> {
            vec![if r.index < count {
                if r.active {
                    val
                } else {
                    first_val
                }
            } else {
                0
            }]
        };
        for r in &table.rows {
            chunks.push(pick(r, r.enable, first.enable));
        }
        for r in &table.rows {
            chunks.push(pick(r, r.policy_enable, first.policy_enable));
        }
        for r in &table.rows {
            chunks.push(pick(r, r.mapping_enable, first.mapping_enable));
        }
        for r in &table.rows {
            chunks.push(pick(r, r.control_enable, first.control_enable));
        }
        for r in &table.rows {
            chunks.push(pick(r, r.speed_enable, first.speed_enable));
        }
        layout.push((count as i64, chunks));
    }
    (least, most, offsets, layout)
}

#[allow(clippy::too_many_arguments)]
fn fan_field(
    writable: bool,
    parser: &RomBackend,
    key: String,
    label: String,
    units: &str,
    current: i64,
    lo: i64,
    hi: i64,
    shaped: bool,
    places: &[usize],
    encoding: Encoding,
    scale: i64,
    ceiling: i64,
    noun: &str,
    evidence: Vec<Value>,
    reason: String,
    untested: bool,
    lower_only: bool,
    stored_units: &str,
    value_semantics: String,
    opt_in: bool,
    extras: Vec<(String, Value)>,
) -> VbiosResult<FieldBinding> {
    let inside = (shaped && lo <= current && current <= hi) || lower_only;
    let editable = inside && writable;
    let show = |v: i64| -> Value {
        if scale != 1 {
            json_f64((v as f64) / (scale as f64))
        } else {
            json_i64(v)
        }
    };
    let (offsets, _) = chain_copies(parser, places, encoding.byte_size(), &[])?;
    let mut builder = field(&key, label, units)
        .current_value(Some(show(current)))
        .bounds_values(Some(show(lo)), Some(show(hi)))
        .editable(editable)
        .evidence(evidence)
        .offsets(if editable { offsets } else { Vec::new() })
        .encoding(if editable { encoding } else { Encoding::None })
        .scale_i64(scale)
        .experimental_opt(if untested {
            Some(true)
        } else {
            experimental_flag(parser, &key)
        })
        .writable_status_opt(if editable { None } else { Some("unsupported") })
        .reason(if inside { reason } else { FAN_SHAPE_REASON.to_string() })
        .stored_units(stored_units)
        .value_semantics(value_semantics);
    if editable {
        builder = builder.ordering_group(format!("fan-{noun}"), json!(0), show(ceiling));
    }
    builder = builder.extras(extras).opt_in(opt_in);
    Ok(builder.build())
}

fn fan_limits(
    writable: bool,
    parser: &RomBackend,
    table: &FanTable,
    evidence: &[Value],
) -> VbiosResult<Vec<FieldBinding>> {
    let firmware: Vec<Value> = if turing(parser) {
        Vec::new()
    } else {
        vec![fan_curve_firmware_evidence(), fan_control_firmware_evidence()]
    };
    let gb20x = is_blackwell(parser);
    let mut result = Vec::new();
    for r in &table.rows {
        if !r.active {
            continue;
        }
        let n = r.index + 1;
        let mut curves: Vec<FanEntryRef<'_>> = Vec::with_capacity(1 + table.extra_curves.len());
        curves.push(r.as_entry());
        for c in &table.extra_curves {
            curves.push(c.as_entry());
        }
        let shaped = curves.iter().all(|&c| fan_shaped(c));
        let open_loop = gb20x && fan_unit(parser, r.policy_offset) == 0;
        for spec in &FAN_LIMITS {
            let (low, high) = match spec.kind {
                FanUnitKind::Rpm => (i64::from(r.rpm_minimum), i64::from(r.rpm_maximum)),
                FanUnitKind::Pct => (i64::from(r.level_minimum), i64::from(r.level_maximum)),
                FanUnitKind::TempC => unreachable!(),
            };
            let points: Vec<[i64; 3]> = curves.iter().map(|&c| fan_points(c, spec.kind)).collect();
            let held: Option<i64> = if matches!(spec.kind, FanUnitKind::Rpm) && r.speed_enable != 0 {
                Some(i64::from(r.speed_rpm))
            } else {
                None
            };
            let floor = match held {
                Some(h) => points[0][0].min(h),
                None => points[0][0],
            };
            let mut top = points.iter().map(|p| p[2]).max().unwrap_or(0);
            if let Some(h) = held {
                top = top.max(h);
            }
            let value_text = if held.is_some() {
                " and the speed-table value"
            } else {
                ""
            };
            let below_text = if !table.extra_curves.is_empty() {
                ", while the extra curves may start below it"
            } else {
                ""
            };
            for (side, current, at, lo, hi) in [
                ("min", low, spec.low_at, 0i64, floor.min(high - 1)),
                ("max", high, spec.high_at, top.max(low + 1), spec.ceiling),
            ] {
                let word = if side == "min" { "minimum" } else { "maximum" };
                let speed_open = open_loop && matches!(spec.kind, FanUnitKind::Rpm);
                let lower_only = side == "min"
                    && matches!(spec.kind, FanUnitKind::Rpm)
                    && shaped
                    && held.is_some_and(|h| h < low && low <= points[0][0])
                    && low < high
                    && top <= high
                    && high <= spec.ceiling;
                let key = format!("fan_{n}_{side}_{}", spec.unit);
                let flagged = speed_open || !hardware_tested(parser, &key);
                let tested = if flagged {
                    None
                } else {
                    fan_hardware_tested_note(side, spec.unit)
                };
                let mut ending = if speed_open {
                    FAN_OPEN_LOOP_SPEED.to_string()
                } else if let Some(t) = tested {
                    t.to_string()
                } else {
                    fan_untested(parser, fan_limit_tested(side, spec.unit))
                };
                if open_loop && matches!(spec.kind, FanUnitKind::Pct) {
                    ending.push_str(FAN_OPEN_LOOP_LEVEL);
                }
                if gb20x && side == "max" && matches!(spec.kind, FanUnitKind::Pct) {
                    ending.push_str(FAN_LOW_LEVEL_NOTE);
                }
                let mut ev = vec![fan_limit_evidence(), fan_limit_nvml(), fan_limit_hardware()];
                ev.extend(firmware.iter().cloned());
                ev.extend(evidence.iter().cloned());
                let middle = if side == "min" {
                    let lower_clause = if lower_only {
                        "it is stored above the speed-table value, so it can only be lowered to that value; "
                    } else {
                        ""
                    };
                    format!(
                        "the minimum stays at or below the channel's own fan curve{value_text}{below_text}, so it moves past that curve only with its points in one edit; {lower_clause}"
                    )
                } else {
                    format!(
                        "the maximum stays at or above every stored fan curve{value_text}, so it moves past a curve only with its points in one edit; "
                    )
                };
                let prefix = if flagged { "experimental: " } else { "" };
                let reason = format!("{prefix}{word} fan {} of channel {n}; {middle}{ending}", spec.noun);
                result.push(fan_field(
                    writable,
                    parser,
                    key,
                    format!("Fan {n} {word} {}", spec.noun),
                    spec.units,
                    current,
                    lo,
                    hi,
                    shaped,
                    &[r.offset + at],
                    spec.encoding,
                    1,
                    spec.ceiling,
                    spec.noun,
                    ev,
                    reason,
                    speed_open,
                    lower_only,
                    spec.units,
                    format!("stored-fan-{word}-{}", spec.noun),
                    matches!(spec.kind, FanUnitKind::Pct),
                    vec![
                        ("fan_rows".to_string(), json!([r.index])),
                        ("fan_channel".to_string(), json!(r.index)),
                    ],
                )?);
            }
        }
    }
    Ok(result)
}

fn fan_curves(
    writable: bool,
    parser: &RomBackend,
    table: &FanTable,
    evidence: &[Value],
) -> VbiosResult<Vec<FieldBinding>> {
    let active: Vec<&FanRow> = table.rows.iter().filter(|r| r.active).collect();
    if active.is_empty() {
        return Ok(Vec::new());
    }
    let shared_rpm = (0i64, active.iter().map(|r| i64::from(r.rpm_maximum)).min().unwrap_or(0));
    let shared_pct = (
        0i64,
        active.iter().map(|r| i64::from(r.level_maximum)).min().unwrap_or(0),
    );
    let active_indices: Vec<usize> = active.iter().map(|r| r.index).collect();

    struct CurveTarget<'a> {
        prefix: String,
        name: String,
        owner: String,
        entry: FanEntryRef<'a>,
        rpm_limits: (i64, i64),
        pct_limits: (i64, i64),
        fan_channel: Option<usize>,
        fan_rows: Vec<usize>,
    }

    let mut targets = Vec::with_capacity(active.len() + table.extra_curves.len());
    for r in &active {
        targets.push(CurveTarget {
            prefix: format!("fan_{}", r.index + 1),
            name: format!("Fan {} curve", r.index + 1),
            owner: format!("channel {}", r.index + 1),
            entry: r.as_entry(),
            rpm_limits: (i64::from(r.rpm_minimum), i64::from(r.rpm_maximum)),
            pct_limits: (i64::from(r.level_minimum), i64::from(r.level_maximum)),
            fan_channel: Some(r.index),
            fan_rows: vec![r.index],
        });
    }
    for (i, c) in table.extra_curves.iter().enumerate() {
        let m = i + 1;
        targets.push(CurveTarget {
            prefix: format!("fan_extra_{m}"),
            name: format!("Extra fan curve {m}"),
            owner: format!("extra {m}"),
            entry: c.as_entry(),
            rpm_limits: shared_rpm,
            pct_limits: shared_pct,
            fan_channel: None,
            fan_rows: active_indices.clone(),
        });
    }

    let firmware: Vec<Value> = if turing(parser) {
        Vec::new()
    } else {
        vec![fan_curve_firmware_evidence()]
    };
    let gb20x = is_blackwell(parser);
    let mut result = Vec::new();
    for target in targets {
        let shaped = fan_shaped(target.entry)
            && target.rpm_limits.0 < target.rpm_limits.1
            && target.pct_limits.0 < target.pct_limits.1;
        let (copied, copies_attr) = policy_copy_note(table, &[target.entry]);
        for k in 0..3 {
            for spec in &FAN_CURVE {
                let values = fan_points(target.entry, spec.kind);
                let (floor, top) = match spec.kind {
                    FanUnitKind::TempC => (0i64, spec.ceiling),
                    FanUnitKind::Rpm => (target.rpm_limits.0, target.rpm_limits.1.min(spec.ceiling)),
                    FanUnitKind::Pct => (target.pct_limits.0, target.pct_limits.1.min(spec.ceiling)),
                };
                let gap = if matches!(spec.kind, FanUnitKind::TempC) { 1 } else { 0 };
                let lo = if k > 0 { (values[k - 1] + gap).max(floor) } else { floor };
                let hi = if k < 2 { (values[k + 1] - gap).min(top) } else { top };
                let key = format!("{}_curve_{}_{}", target.prefix, k + 1, spec.unit);
                let tested = hardware_tested(parser, &key);
                let places = policy_mirrors(target.entry, target.entry.policy_offset + spec.first + spec.step * k);
                let mut ev = vec![fan_limit_evidence()];
                ev.extend(firmware.iter().cloned());
                ev.extend(evidence.iter().cloned());
                let rule_text = if matches!(spec.kind, FanUnitKind::TempC) {
                    "the temperatures rise strictly from point to point, from 0 to 110 C"
                } else if target.fan_channel.is_some() {
                    "the points stay in order and inside the fan limits"
                } else {
                    "the points stay in order and at or below the lowest maximum of the active channels, and may sit below their minimums"
                };
                let tested_text = if tested {
                    FAN_CURVE_TESTED.to_string()
                } else {
                    fan_untested(parser, "not hardware-tested")
                };
                let tail = if gb20x && matches!(spec.kind, FanUnitKind::Pct) && k == 2 {
                    FAN_LOW_LEVEL_NOTE
                } else if gb20x
                    && matches!(spec.kind, FanUnitKind::Rpm)
                    && fan_unit(parser, target.entry.policy_offset) == 0
                {
                    FAN_OPEN_LOOP_CURVE_SPEED
                } else {
                    ""
                };
                let prefix_exp = if tested { "" } else { "experimental: " };
                let reason = format!(
                    "{prefix_exp}{} of point {} of the stored {} fan curve; {rule_text}; {tested_text}{copied}{tail}",
                    spec.noun,
                    k + 1,
                    target.owner
                );
                let mut extras = vec![("fan_policy".to_string(), json!(target.entry.index))];
                if let Some(ch) = target.fan_channel {
                    extras.push(("fan_channel".to_string(), json!(ch)));
                }
                extras.push(("fan_rows".to_string(), json!(target.fan_rows)));
                if let Some(ref copies) = copies_attr {
                    extras.push(("fan_policy_copies".to_string(), copies.clone()));
                }
                result.push(fan_field(
                    writable,
                    parser,
                    key,
                    format!("{} point {} {}", target.name, k + 1, spec.noun),
                    spec.units,
                    values[k],
                    lo,
                    hi,
                    shaped,
                    &places,
                    spec.encoding,
                    spec.scale,
                    spec.ceiling,
                    spec.noun,
                    ev,
                    reason,
                    false,
                    false,
                    spec.stored_units,
                    format!("stored-fan-curve-{}", spec.noun),
                    matches!(spec.kind, FanUnitKind::Pct),
                    extras,
                )?);
            }
        }
    }
    Ok(result)
}

/// Fan channel count, PWM frequency, per-channel limits, and active/extra curves.
pub fn fans(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let Some(table) = load_fan_table(parser)? else {
        return Ok(Vec::new());
    };
    let active: Vec<&FanRow> = table.rows.iter().filter(|r| r.active).collect();
    let frequencies: BTreeSet<u32> = active.iter().map(|r| r.pwm_frequency_hz).collect();
    let shared = frequencies.len() == 1 && active.iter().all(|r| parser.blob()[r.offset + 13] == 0);
    let current = if shared { Some(active[0].pwm_frequency_hz) } else { None };
    let in_band = current.is_some_and(|f| FAN_PWM_BAND_HZ.0 <= f && f <= FAN_PWM_BAND_HZ.1);

    let (least, most, raw_layout_offsets, raw_layout) = if shared && !turing(parser) {
        fan_layouts(parser, &table, true)
    } else {
        (active.len(), active.len(), Vec::new(), Vec::new())
    };
    let (layout_offsets, layout) = chain_copies(parser, &raw_layout_offsets, 1, &raw_layout)?;
    let pwm_rows = &table.rows[..most];
    let raw_pwm_offsets: Vec<usize> = pwm_rows.iter().map(|r| r.pwm_frequency_offset).collect();
    let (pwm_offsets, _) = chain_copies(parser, &raw_pwm_offsets, 2, &[])?;

    let evidence = if is_blackwell(parser) {
        fan_evidence_gb20x()
    } else if ada(parser) {
        ada_fan_evidence()
    } else if turing(parser) {
        turing_fan_evidence()
    } else {
        ampere_fan_evidence()
    };

    let writable = can_edit(image, parser);
    let channels_editable = shared && most > least && writable;
    let editable = in_band && writable;

    let channels_reason = if shared && most > least {
        "experimental: number of active fan channels, for using the image on a board with a different fan count; lowering clears the last channels, raising enables stored channels; every offered count can be undone byte for byte; not hardware-tested".to_string()
    } else if !shared {
        "active fan rows disagree or hold a value outside the reviewed shape".to_string()
    } else if turing(parser) {
        TURING_FAN_CHANNELS_REASON.to_string()
    } else if !policy_copy_rows(&table).is_empty() {
        FAN_POLICY_COPY_CHANNELS_REASON.to_string()
    } else if !low_extra_curves(&table).is_empty() {
        FAN_LOW_EXTRA_CHANNELS_REASON.to_string()
    } else {
        "no other fan channel layout is stored in this table, or a stored channel's maximums sit below the extra fan curves".to_string()
    };

    let pwm_reason = if in_band {
        format!(
            "experimental: PWM frequency of the fan channels; accepted range is the 4-wire PWM fan band (21-28 kHz); {}",
            fan_untested(parser, "not hardware-tested")
        )
    } else {
        "active fan rows disagree or hold a value outside the reviewed shape".to_string()
    };

    let fan_rows_most: Vec<usize> = table.rows[..most].iter().map(|r| r.index).collect();
    let pwm_row_indices: Vec<usize> = pwm_rows.iter().map(|r| r.index).collect();

    let mut result = vec![
        field("fan_channels", "Fan channels", "channels")
            .current_i64(table.channels.len() as i64)
            .bounds_opt_i64(
                channels_editable.then_some(least as i64),
                channels_editable.then_some(most as i64),
            )
            .editable(channels_editable)
            .evidence(evidence.clone())
            .offsets(if channels_editable { layout_offsets } else { Vec::new() })
            .encoding(if channels_editable {
                Encoding::U8
            } else {
                Encoding::None
            })
            .scale_i64(1)
            .layout(if channels_editable { layout } else { Vec::new() })
            .writable_status_opt(if channels_editable { None } else { Some("unsupported") })
            .experimental(true)
            .value_semantics("stored-fan-layout")
            .extra("fan_rows", json!(fan_rows_most))
            .reason(channels_reason)
            .build(),
        field("fan_pwm_frequency_hz", "Fan PWM frequency", "Hz")
            .current_opt_i64(current.map(i64::from))
            .bounds_opt_i64(
                in_band.then_some(i64::from(FAN_PWM_BAND_HZ.0)),
                in_band.then_some(i64::from(FAN_PWM_BAND_HZ.1)),
            )
            .editable(editable)
            .evidence(evidence.clone())
            .offsets(if editable { pwm_offsets } else { Vec::new() })
            .encoding(if editable { Encoding::U16 } else { Encoding::None })
            .scale_i64(1)
            .stored_units("Hz")
            .experimental(true)
            .value_semantics("stored-fan-pwm-frequency")
            .extra("fan_rows", json!(pwm_row_indices))
            .reason(pwm_reason)
            .build(),
    ];

    result.extend(fan_limits(writable, parser, &table, &evidence)?);
    result.extend(fan_curves(writable, parser, &table, &evidence)?);
    Ok(result)
}

// ---------------------------------------------------------------------------
// Zero-RPM switch, blower templates, temperatures, power, and closed-loop
// ---------------------------------------------------------------------------

struct FanStopTemplateSpec {
    donor: &'static str,
    entries: &'static [(usize, [u8; 2], [u8; 17])],
    evidence: fn() -> Value,
}

const WORKSTATION_FAN_STOP: [(usize, [u8; 2], [u8; 17]); 3] = [
    (
        0,
        [0x01, 0x01],
        [
            0x60, 0x05, 0x40, 0x06, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
    (
        4,
        [0x01, 0x00],
        [
            0xE0, 0x07, 0xC0, 0x08, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
    (
        5,
        [0x01, 0x02],
        [
            0x80, 0x07, 0xC0, 0x08, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
];

const ADA_PRO_FAN_STOP: [(usize, [u8; 2], [u8; 17]); 3] = [
    (
        0,
        [0x01, 0x00],
        [
            0x00, 0x05, 0x40, 0x06, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
    (
        2,
        [0x01, 0x01],
        [
            0x40, 0x06, 0x00, 0x09, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
    (
        3,
        [0x01, 0x07],
        [
            0x80, 0x07, 0xC0, 0x08, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
];

const AMPERE_FE_FAN_STOP: [(usize, [u8; 2], [u8; 17]); 3] = [
    (
        0,
        [0x01, 0x00],
        [
            0xDC, 0x04, 0x80, 0x07, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
    (
        2,
        [0x01, 0x01],
        [
            0x40, 0x06, 0x00, 0x09, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
    (
        3,
        [0x01, 0x09],
        [
            0x80, 0x07, 0xC0, 0x08, 0x30, 0x75, 0x00, 0x00, 0xA0, 0x86, 0x01, 0x00, 0x3D, 0x00, 0x88, 0x13, 0x00,
        ],
    ),
];

const FAN_STOP_INFERRED: &str = "bytes 34..46 most likely gate fan stop on a power reading (byte 46 an object index, 0xff none, which turns off the checks on dwords 34/38 and word 42; the dwords in mW; word 44 a hold time in ms); the comparison runs in the fan controller, outside GSP-RM, so their meaning was not traced and the block is copied unchanged";

fn fan_stop_template_evidence() -> Value {
    json!({
        "kind": "reference-image-template",
        "source": "RTX PRO 6000 Workstation image (0x2BB1, GB202) of the corpus",
        "observation": "every RTX PRO 6000 Max-Q and Q325W image (0x2BB4) stores zeros and 0xff in bytes 30..46 of its enabled fan policy entries 0, 4 and 5; the Workstation entries 0, 4 and 5 have the same bytes 0..1 and store 43/50, 63/70 and 60/70 C, dwords 30000 and 100000, words 61 and 5000 and byte 46 = 0, the blocks the RTX 5090 Founders Edition stores with bits 1 and 2 set; power channel 0 is the same on the Max-Q, the Workstation and the Founders Edition, and the Max-Q thermal channel table differs from the Workstation one only in bytes 6..9 of channel 1; GSP-RM 615.78.08 accepts bit 1 only with word 44 nonzero and, with byte 46 other than 0xff, dword 38 >= dword 34 and word 42 nonzero, so the flag bits alone would fail on the Max-Q",
        "inferred": FAN_STOP_INFERRED,
        "set_tested": false,
    })
}

fn ada_fan_stop_template_evidence() -> Value {
    json!({
        "kind": "reference-image-template",
        "source": "RTX 4000, 4000 SFF, 4500 and 2000 Ada images of the corpus",
        "observation": "the RTX 5000 and 6000 Ada store zeros and 0xff in bytes 30..46 of their enabled fan policy entries 0, 2 and 3; the RTX 4000, 4000 SFF, 4500 and 2000 Ada store the same three blocks on entries with the same bytes 0..1, with bits 1 and 2 clear: 40/50, 50/72 and 60/70 C, dwords 30000 and 100000, words 61 and 5000 and byte 46 = 0 (the RTX 4070 SUPER runs the blocks of entries 2 and 3 with the bits set); the thermal channel entries the roles name (0, 1 and 7) are the same on donor and target, and power channel 0 is the total board power channel (rail 0xf5) on every Ada image, with board-specific inputs; GSP-RM 615.78.08 accepts these blocks with bit 1 set",
        "inferred": FAN_STOP_INFERRED,
        "set_tested": false,
    })
}

fn ampere_fan_stop_template_evidence() -> Value {
    json!({
        "kind": "reference-image-template",
        "source": "RTX 3080 Ti Founders Edition image (PG133 SKU 18) of the corpus",
        "observation": "the RTX A1000, A4000, A4500, A5000, A5500 and A6000 store zeros and 0xff in bytes 30..46 of their enabled fan policy entries 0, 2 and 3; the RTX 3080 Ti Founders Edition runs entries with the same bytes 0..1 with bits 1 and 2 set, storing 38.875/60, 50/72 and 60/70 C, dwords 30000 and 100000, words 61 and 5000 and byte 46 = 0, the dwords and words the RTX 4000, 4000 SFF, 4500 and 2000 Ada, RTX 4070 SUPER, RTX PRO 6000 Workstation and RTX 5090 Founders Edition images also store; the thermal channel entries the roles name (0, 1 and 9) are the same on donor and target, and power channel 0 is the total board power channel (rail 0xf5) on every Ampere image, with board-specific inputs; the RTX A6000 is a PG133 board like the donor, the A4500, A5000 and A5500 share its GA102 chip, the A4000 (GA104) and A1000 (GA107) neither; GSP-RM 615.78.08 accepts these blocks with bit 1 set",
        "inferred": FAN_STOP_INFERRED,
        "set_tested": false,
    })
}

fn fan_stop_template_spec(device: u16) -> Option<FanStopTemplateSpec> {
    match device {
        0x2BB4 => Some(FanStopTemplateSpec {
            donor: "RTX PRO 6000 Workstation",
            entries: &WORKSTATION_FAN_STOP,
            evidence: fan_stop_template_evidence,
        }),
        0x26B1 | 0x26B2 => Some(FanStopTemplateSpec {
            donor: "RTX 4000, 4000 SFF, 4500 and 2000 Ada",
            entries: &ADA_PRO_FAN_STOP,
            evidence: ada_fan_stop_template_evidence,
        }),
        0x2230..=0x2233 | 0x24B0 | 0x25B0 => Some(FanStopTemplateSpec {
            donor: "RTX 3080 Ti Founders Edition",
            entries: &AMPERE_FE_FAN_STOP,
            evidence: ampere_fan_stop_template_evidence,
        }),
        _ => None,
    }
}

fn fan_zero_rpm_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), fan policy entry parser",
        "observation": "GSP-RM carries its own parser for this entry: it unpacks every 51-byte policy entry with schema 2b12d1b (2 bytes, 12 dwords, 1 byte), decodes only entries whose byte 0 is 1 and reads the last byte (+0x32) bit by bit; bits 1 and 2 become two separate booleans, kept with the temperature pair of bytes 30..33 and byte 46 of the same entry",
        "set_tested": false,
    })
}

fn fan_zero_rpm_driver_evidence() -> Value {
    json!({
        "kind": "static-driver-analysis",
        "source": "Windows driver nvlddmkm.sys 617.42, GB20x fan policy entry parser (contributed with the field)",
        "observation": "every 51-byte fan policy entry is read with schema 2b12d1b; the last byte (+0x32) is decoded bit by bit and bits 1 and 2 become two separate booleans at driver structure offsets +0x80 and +0x81, not an enum value",
    })
}

fn fan_zero_rpm_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "observation": "every GeForce GB20x image of the corpus sets both bits on every enabled policy entry (0x17 on the channel entries and 0x07 on the extra curves; 0x16/0x06 on the ASUS XOC and MSI Lightning images) and every RTX PRO image clears both (0x11/0x01 or 0x01); no image sets one alone; the HP Omen RTX 5090 image (outside the corpus) clears both; bytes 30..33 hold two rising temperatures (43/50, 50/55 or 50/60 C on the channel entries) and byte 46 holds 0, except on the RTX PRO 6000 Max-Q: zeros and 0xff",
    })
}

fn fan_zero_rpm_owner_evidence() -> Value {
    json!({
        "kind": "idle-fan-behavior-correlation",
        "source": "owner reports contributed with the field; these images are not in the reviewed corpus",
        "observation": "the fans stand still at idle on the Palit GameRock RTX 5090, the ASUS TUF RTX 5090 and the ASUS TUF RTX 5070 Ti, whose images store 0x17/0x07, and keep turning at about 1100 RPM on the HP Omen RTX 5090, whose image stores 0x11/0x01",
        "set_tested": false,
    })
}

fn fan_zero_rpm_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "source": "edited image loaded as an override (Windows loader)",
        "set_tested": true,
        "scope": "one HP Omen RTX 5090, three fan channels; its image is outside the reviewed corpus",
        "observed": "the copy with the field set to 1 (0x11/0x01 -> 0x17/0x07 on the five enabled entries, written by the editor build contributed with the field, which writes the same bytes) loaded; all three fans stood still at idle, started under load and stopped again after cooling down",
    })
}

const FAN_ZERO_RPM_BIT4_NOTE: &str = "; the channel entries of this image keep bit 4 of their flag byte clear, so with 1 they hold bits 1 and 2 with bit 4 clear: no shipped image runs zero RPM with that form, and whether the fans stop is untested";
const FAN_ZERO_RPM_OFF_NOTE: &str = "; this image stores zero RPM off: on a blower card a stopped fan most likely moves no air through the card, memory and power stages included, until it passes the upper value, a restart of a blower from 0 RPM is untested, and dense multi-GPU builds may see heat soak and stop/start cycling";
const FAN_ZERO_RPM_MANUAL_NOTE: &str = "; a fan tool that holds manual control keeps the fans running";
const FAN_ZERO_RPM_TESTED: &str = "tested on hardware on one HP Omen RTX 5090: with 1 the fans stood still at idle and started under load; setting 0 was not tried";

struct FanStopOwner<'a> {
    prefix: String,
    name: String,
    owner: String,
    entry: FanEntryRef<'a>,
    fan_channel: Option<usize>,
    fan_rows: Vec<usize>,
}

fn fan_stop_owners(table: &FanTable) -> Vec<FanStopOwner<'_>> {
    let active: Vec<&FanRow> = table.rows.iter().filter(|r| r.active).collect();
    let active_indices: Vec<usize> = active.iter().map(|r| r.index).collect();
    let mut owners = Vec::with_capacity(active.len() + table.extra_curves.len());
    for r in &active {
        owners.push(FanStopOwner {
            prefix: format!("fan_{}", r.index + 1),
            name: format!("Fan {}", r.index + 1),
            owner: format!("channel {}", r.index + 1),
            entry: r.as_entry(),
            fan_channel: Some(r.index),
            fan_rows: vec![r.index],
        });
    }
    for (i, c) in table.extra_curves.iter().enumerate() {
        let m = i + 1;
        owners.push(FanStopOwner {
            prefix: format!("fan_extra_{m}"),
            name: format!("Extra fan curve {m}"),
            owner: format!("extra curve {m}"),
            entry: c.as_entry(),
            fan_channel: None,
            fan_rows: active_indices.clone(),
        });
    }
    owners
}

fn fan_zero_rpm_notes(
    parser: &RomBackend,
    table: &FanTable,
    rows: &[&FanRow],
    state: Option<i64>,
    template_note: &str,
) -> (String, BTreeMap<String, Value>) {
    let b = parser.blob();
    let bit4 = rows
        .iter()
        .any(|r| (b[r.policy_offset + FAN_POLICY_FLAG_OFFSET] & 0x10) == 0);
    let mut flat = Vec::new();
    for item in fan_stop_owners(table) {
        let pol = item.entry.policy_offset;
        let low = u16::from_le_bytes([b[pol + 30], b[pol + 31]]);
        let high = u16::from_le_bytes([b[pol + 32], b[pol + 33]]);
        if low == high && fan_stop_parameters(b, pol) {
            flat.push((item.owner, format!("{}_zero_rpm_low_temp_c", item.prefix), low));
        }
    }
    let mut notes = String::new();
    if bit4 {
        notes.push_str(FAN_ZERO_RPM_BIT4_NOTE);
    }
    notes.push_str(template_note);
    if state == Some(0) && template_note.is_empty() {
        notes.push_str(FAN_ZERO_RPM_OFF_NOTE);
    }
    for (owner, key, low) in &flat {
        notes.push_str(&format!(
            "; the {owner} fan policy entry stores the same lower and upper temperature ({} C): with zero RPM on there is no hysteresis, so the fans may stop and start often around it; set {key} a few degrees below",
            celsius_text(*low)
        ));
    }
    let mut extra = BTreeMap::new();
    if bit4 {
        extra.insert("channel_bit4_clear".to_string(), json!(true));
    }
    if !flat.is_empty() {
        let pairs: Vec<Value> = flat
            .iter()
            .map(|(_, key, low)| {
                json!({
                    "field": key,
                    "temp_c": f64::from(*low) / 32.0,
                })
            })
            .collect();
        extra.insert("zero_rpm_flat_pairs".to_string(), json!(pairs));
    }
    (notes, extra)
}

fn fan_stop_template(
    parser: &RomBackend,
    entries: &[FanEntryRef<'_>],
    state: Option<i64>,
) -> FormatResult<Option<Vec<CompanionEntry>>> {
    let Some(spec) = fan_stop_template_spec(legacy_device(parser)) else {
        return Ok(None);
    };
    let b = parser.blob();
    if entries
        .iter()
        .any(|e| !e.policy_copy_offsets.is_empty() || e.policy_copy_of.is_some())
    {
        return Ok(None);
    }
    let mut entry_indices: Vec<usize> = entries.iter().map(|e| e.index).collect();
    entry_indices.sort_unstable();
    let mut template_indices: Vec<usize> = spec.entries.iter().map(|&(idx, _, _)| idx).collect();
    template_indices.sort_unstable();
    if entry_indices != template_indices {
        return Ok(None);
    }
    let by_index: BTreeMap<usize, ([u8; 2], [u8; 17])> = spec
        .entries
        .iter()
        .map(|&(idx, prefix, block)| (idx, (prefix, block)))
        .collect();
    for e in entries {
        let (prefix, _) = by_index[&e.index];
        if b[e.policy_offset..e.policy_offset + 2] != prefix
            || b[e.policy_offset + 47..e.policy_offset + 50] != [0, 0, 0]
        {
            return Ok(None);
        }
    }

    let make_writes = |block_for: &dyn Fn(usize) -> [u8; 17]| -> FormatResult<Vec<CompanionWrite>> {
        let mut writes = Vec::new();
        for e in entries {
            let (copies, _) = chain_copies(
                parser,
                &[e.policy_offset + FAN_STOP_BLOCK_START],
                FAN_STOP_BLOCK_SIZE,
                &[],
            )?;
            let data = block_for(e.index).to_vec();
            for at in copies {
                writes.push((at, data.clone()));
            }
        }
        Ok(writes)
    };

    if state == Some(0)
        && entries.iter().all(|e| {
            b[e.policy_offset + FAN_STOP_BLOCK_START..e.policy_offset + FAN_STOP_BLOCK_START + FAN_STOP_BLOCK_SIZE]
                == FAN_STOP_UNSET
        })
    {
        let writes = make_writes(&|idx| by_index[&idx].1)?;
        return Ok(Some(vec![(Some(1), writes)]));
    }
    if state == Some(1)
        && entries.iter().all(|e| {
            let blk = &b
                [e.policy_offset + FAN_STOP_BLOCK_START..e.policy_offset + FAN_STOP_BLOCK_START + FAN_STOP_BLOCK_SIZE];
            blk[4..] == by_index[&e.index].1[4..] && fan_stop_parameters(b, e.policy_offset)
        })
    {
        let writes = make_writes(&|_| FAN_STOP_UNSET)?;
        return Ok(Some(vec![(Some(0), writes)]));
    }
    Ok(None)
}

fn fan_stop_template_info(parser: &RomBackend, companion: Option<&[CompanionEntry]>) -> (String, Option<Value>) {
    let Some(companion) = companion.filter(|c| !c.is_empty()) else {
        return (String::new(), None);
    };
    let spec =
        fan_stop_template_spec(legacy_device(parser)).expect("template companion exists only for listed devices");
    let mut sorted_entries: Vec<(usize, [u8; 17])> = spec.entries.iter().map(|&(i, _, blk)| (i, blk)).collect();
    sorted_entries.sort_by_key(|&(i, _)| i);
    let pairs: Vec<(usize, u16, u16)> = sorted_entries
        .iter()
        .map(|&(i, blk)| {
            let low = u16::from_le_bytes([blk[0], blk[1]]);
            let high = u16::from_le_bytes([blk[2], blk[3]]);
            (i, low, high)
        })
        .collect();
    let shown: Vec<String> = pairs
        .iter()
        .map(|&(_, low, high)| format!("{}/{}", celsius_text(low), celsius_text(high)))
        .collect();
    let where_str = if matches!(parser, RomBackend::Table(_)) {
        "every enabled entry in every image chain"
    } else {
        "every enabled entry"
    };
    let pairs_text = format!("{} and {}", shown[..shown.len() - 1].join(", "), shown.last().unwrap());
    let note = format!(
        "; this blower board stores no fan-stop block, so 1 also writes to {where_str} the blocks NVIDIA stores on the {}: zero RPM temperatures {pairs_text} C, dwords 30000/100000, words 61/5000, byte 46 = 0, and 0 writes the stock zeros and 0xff back; no blower ships with fan stop on: a stopped blower most likely moves no air through the card, memory and power stages included, until the card passes the upper value, a restart of a blower from 0 RPM is untested, and dense multi-GPU builds may see heat soak and stop/start cycling; not hardware-tested on this board",
        spec.donor
    );
    let entries_json: Vec<Value> = pairs
        .iter()
        .map(|&(i, low, high)| {
            json!({
                "entry": i,
                "low_c": f64::from(low) / 32.0,
                "high_c": f64::from(high) / 32.0,
            })
        })
        .collect();
    let info = json!({
        "donor": spec.donor,
        "state": if companion[0].0 == Some(1) { "stock" } else { "copy" },
        "entries": entries_json,
    });
    (note, Some(info))
}

fn legacy_fan_zero_rpm_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin): fan policy table dispatch 0x1b0ab80, v0x20 entry parser 0x11cb000, policy validator 0x1b20c44, policy control GET/SET and the per-chip initializers of the fan capability byte",
        "observation": "the version byte of the policy table selects the parser, with no chip check above it, so Ada and Ampere v0x20 tables take the GB20x parser: bits 1 and 2 of byte 0x32 become two booleans next to the block at bytes 30..46; the validator accepts bit 1 only with the chip capability byte set (the GA102-GA107 and AD102-AD107 initializers set it, as the GB202-GB207 one does), upper >= lower, word 44 nonzero and, unless byte 46 is 0xff, dword 38 >= dword 34 and word 42 nonzero, and it refuses bit 2 without bit 1; the policy control reads and writes bit 2 only, so bit 1 most likely marks the entry as supporting fan stop and bit 2 sets whether it is on by default",
        "set_tested": false,
    })
}

fn ada_fan_zero_rpm_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ada VBIOS corpus",
        "observation": "every GeForce image sets both bits on every enabled policy entry (0x17 on the channel entries, 0x07 on the extra curves), the same in both image chains; the RTX 4000, 4000 SFF, 4500 and 2000 Ada store blocks GSP-RM accepts with both bits clear (0x11/0x01); the RTX 5000 and 6000 Ada store zeros and 0xff with both bits clear (0x01); no image sets bit 2 alone",
    })
}

fn ampere_fan_zero_rpm_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ampere VBIOS corpus",
        "observation": "most GeForce images set both bits on every enabled policy entry (0x17/0x07), the same in every image chain (0x17 on both entries of the RTX 3050 6GB and 8GB, whose extra curve, entry 1, is the only Ada or Ampere extra curve that sets bit 4 as the channel entries do, while every other one clears it; the 6GB stores 52/55 C with byte 46 = 0xff on both, a block GSP-RM accepts with bit 1 set); an RTX 3080, an RTX 3060 Ti and the GA106 RTX 3050 store blocks GSP-RM accepts with both bits clear (0x11/0x01); an RTX 3090, an RTX 3070 and the RTX 3060 8GB set bit 1 alone (0x13/0x03), so GSP-RM checks their blocks at every boot; one RTX 3060 (0x13 on its channel entry, 0x07 on its extra curve) and a stock RTX 3090 blower image (0x13 on both channel entries, 0x07 on both extra curves) mix the two forms; the RTX A2000 stores no usable block on its third entry (zeros, word 44 = 0); the RTX A1000, A4000, A4500, A5000, A5500 and A6000 store zeros and 0xff with both bits clear (0x01)",
    })
}

const FAN_ZERO_RPM_MIXED_REASON: &str = "read-only: every enabled fan policy entry sets bit 1 of its flag byte (0x32) but only some set bit 2, so zero RPM is on for some entries and off for others (one RTX 3060 and a stock RTX 3090 blower image store 0x13 on their channel entries and 0x07 on their extra curves); neither 0 nor 1 describes that, and the editor changes neither";
const FAN_ZERO_RPM_NO_BLOCK_REASON: &str = "read-only: a fan policy entry stores no fan-stop block GSP-RM accepts (a nonzero pair at bytes 30..33 with the upper at least the lower, word 44 nonzero and, with byte 46 other than 0xff, dword 38 >= dword 34 and word 42 nonzero; the third entry of the RTX A2000 stores zeros there) and no reviewed template applies, so 1 is not offered";

struct LegacyFanStop {
    table: FanTable,
    most: usize,
    entry_indices: Vec<usize>,
    entry_policy_offsets: Vec<usize>,
    flags: Vec<u8>,
    state: Option<i64>,
    mixed: bool,
    reason: Option<String>,
    companion: Option<Vec<CompanionEntry>>,
}

fn legacy_fan_stop(parser: &RomBackend) -> FormatResult<Option<LegacyFanStop>> {
    let RomBackend::Table(tbl) = parser else {
        return Ok(None);
    };
    let Some(table) = load_fan_table(parser)? else {
        return Ok(None);
    };
    let active: Vec<&FanRow> = table.rows.iter().filter(|r| r.active).collect();
    if active.is_empty() && table.extra_curves.is_empty() {
        return Ok(None);
    }
    let b = parser.blob();
    let shared = active.iter().map(|r| r.pwm_frequency_hz).collect::<BTreeSet<_>>().len() == 1
        && active.iter().all(|r| b[r.offset + 13] == 0);
    let most = if shared {
        fan_layouts(parser, &table, true).1
    } else {
        active.len()
    };
    let later = &table.rows[active.len()..most];

    let mut enabled: Vec<FanEntryRef<'_>> = active.iter().map(|r| r.as_entry()).collect();
    enabled.extend(table.extra_curves.iter().map(|c| c.as_entry()));

    let mut entries: Vec<FanEntryRef<'_>> = table.rows[..most].iter().map(|r| r.as_entry()).collect();
    entries.extend(policy_copy_rows(&table).into_iter().map(|r| r.as_entry()));
    entries.extend(table.extra_curves.iter().map(|c| c.as_entry()));

    let flag = |e: FanEntryRef<'_>| b[e.policy_offset + FAN_POLICY_FLAG_OFFSET];
    let forms: BTreeSet<u8> = enabled.iter().map(|&e| flag(e) & FAN_ZERO_RPM_BITS).collect();
    let state = if forms.len() == 1 && forms.contains(&6) {
        Some(1)
    } else if forms.len() == 1 && (forms.contains(&0) || forms.contains(&2)) {
        Some(0)
    } else {
        None
    };

    let mut chains_disagree = false;
    for &e in &entries {
        for at in tbl.copy_offsets(e.policy_offset + FAN_POLICY_FLAG_OFFSET, 1)? {
            if b[at] != flag(e) {
                chains_disagree = true;
                break;
            }
        }
        if chains_disagree {
            break;
        }
    }

    let mixed = forms.len() == 2 && forms.contains(&2) && forms.contains(&6);
    let mut reason = if chains_disagree {
        Some("read-only: the image chains disagree about the fan policy flag bytes (0x32)".to_string())
    } else if forms.contains(&4) {
        Some(
            "read-only: an enabled fan policy entry sets bit 2 of its flag byte (0x32) without bit 1, which GSP-RM refuses"
                .to_string(),
        )
    } else if mixed {
        Some(FAN_ZERO_RPM_MIXED_REASON.to_string())
    } else if state.is_none() {
        Some("read-only: the enabled fan policy entries disagree about bit 1 of their flag byte (0x32)".to_string())
    } else if later
        .iter()
        .any(|r| !forms.contains(&(flag(r.as_entry()) & FAN_ZERO_RPM_BITS)))
    {
        Some(
            "read-only: a stored fan channel entry that a larger channel count enables differs from the enabled entries in bits 1 and 2 of its flag byte (0x32)"
                .to_string(),
        )
    } else {
        None
    };

    let companion = if reason.is_none() && later.is_empty() {
        fan_stop_template(parser, &entries, state)?
    } else {
        None
    };
    let usable = |at: usize| u16::from_le_bytes([b[at + 30], b[at + 31]]) > 0 && fan_stop_accepted(b, at);
    if reason.is_none()
        && state == Some(0)
        && companion.is_none()
        && !entries.iter().all(|&e| (flag(e) & 2) != 0 || usable(e.policy_offset))
    {
        reason = Some(FAN_ZERO_RPM_NO_BLOCK_REASON.to_string());
    }

    let entry_indices = entries.iter().map(|e| e.index).collect();
    let entry_policy_offsets = entries.iter().map(|e| e.policy_offset).collect();
    let flags = entries.iter().map(|&e| flag(e)).collect();

    Ok(Some(LegacyFanStop {
        table,
        most,
        entry_indices,
        entry_policy_offsets,
        flags,
        state,
        mixed,
        reason,
        companion,
    }))
}

fn legacy_fan_zero_rpm(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let Some(info) = legacy_fan_stop(parser)? else {
        return Ok(Vec::new());
    };
    let editable = info.reason.is_none() && can_edit(image, parser);
    let clear = 0xFFu8 ^ (if info.state == Some(1) { FAN_ZERO_RPM_BITS } else { 4 });
    let raw_layout: Vec<LayoutEntry> = vec![
        (0, info.flags.iter().map(|&f| vec![f & clear]).collect()),
        (1, info.flags.iter().map(|&f| vec![f | FAN_ZERO_RPM_BITS]).collect()),
    ];
    let raw_offsets: Vec<usize> = info
        .entry_policy_offsets
        .iter()
        .map(|&pol| pol + FAN_POLICY_FLAG_OFFSET)
        .collect();
    let (offsets, layout) = chain_copies(parser, &raw_offsets, 1, &raw_layout)?;
    let (note, template) = fan_stop_template_info(parser, if editable { info.companion.as_deref() } else { None });
    let rows_slice: Vec<&FanRow> = info.table.rows[..info.most].iter().collect();
    let (notes, extra) = if info.reason.is_none() {
        fan_zero_rpm_notes(parser, &info.table, &rows_slice, info.state, &note)
    } else {
        (String::new(), BTreeMap::new())
    };

    let mut entries_for_copy: Vec<FanEntryRef<'_>> =
        info.table.rows[..info.most].iter().map(|r| r.as_entry()).collect();
    entries_for_copy.extend(policy_copy_rows(&info.table).into_iter().map(|r| r.as_entry()));
    entries_for_copy.extend(info.table.extra_curves.iter().map(|c| c.as_entry()));
    let (copied, copies_attr) = policy_copy_note(&info.table, &entries_for_copy);

    let mut evidence = vec![
        legacy_fan_zero_rpm_firmware_evidence(),
        if ada(parser) {
            ada_fan_zero_rpm_corpus_evidence()
        } else {
            ampere_fan_zero_rpm_corpus_evidence()
        },
    ];
    if template.is_some() {
        let spec = fan_stop_template_spec(legacy_device(parser)).expect("template implies listed device");
        evidence.push((spec.evidence)());
    }

    let reason = info.reason.unwrap_or_else(|| {
        format!(
            "experimental, opt-in: bits 1 and 2 of the flag byte (0x32) of every enabled fan policy entry (the channel entries and the enabled curves past them), in every image chain; GSP-RM reads bit 1 as fan stop supported and bit 2 as on by default (inferred); 1 sets both, 0 clears bit 2, and bit 1 too on an image where both are set, so a stock image comes back byte for byte (a copy saved at 1 of a board that stores bit 1 alone comes back with both clear); each entry keeps its other flag bits; not hardware-tested on Ada or Ampere{copied}{notes}{FAN_ZERO_RPM_MANUAL_NOTE}"
        )
    });

    let mut builder = field(
        "fan_zero_rpm",
        "Fan zero RPM (fans may stand still at low temperature)",
        "flag",
    )
    .current_opt_i64(info.state)
    .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
    .editable(editable)
    .evidence(evidence)
    .offsets(if editable { offsets } else { Vec::new() })
    .encoding(if editable { Encoding::U8 } else { Encoding::None })
    .scale_i64(1)
    .layout(if editable { layout } else { Vec::new() })
    .companion(if editable {
        info.companion.unwrap_or_default()
    } else {
        Vec::new()
    })
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .experimental(true)
    .opt_in(true)
    .value_semantics("stored-fan-zero-rpm")
    .extra("fan_entries", json!(info.entry_indices))
    .reason(reason);
    if info.mixed {
        builder = builder.extra("flag_state", json!("mixed"));
    }
    if let Some(copies) = copies_attr {
        builder = builder.extra("fan_policy_copies", copies);
    }
    if let Some(tmpl) = template {
        builder = builder.extra("fan_stop_template", tmpl);
    }
    if editable {
        builder = builder.extras(extra);
    }
    Ok(vec![builder.build()])
}

/// Fan zero-RPM stop enable switch (`fan_zero_rpm`).
pub fn fan_zero_rpm(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if matches!(parser, RomBackend::Table(_)) && !turing(parser) {
        return legacy_fan_zero_rpm(image, parser);
    }
    if !is_blackwell(parser) {
        return Ok(Vec::new());
    }
    let Some(table) = load_fan_table(parser)? else {
        return Ok(Vec::new());
    };
    let active: Vec<&FanRow> = table.rows.iter().filter(|r| r.active).collect();
    if active.is_empty() && table.extra_curves.is_empty() {
        return Ok(Vec::new());
    }
    let b = parser.blob();
    let shared = active.iter().map(|r| r.pwm_frequency_hz).collect::<BTreeSet<_>>().len() == 1
        && active.iter().all(|r| b[r.offset + 13] == 0);
    let most = if shared {
        fan_layouts(parser, &table, true).1
    } else {
        active.len()
    };
    let later = &table.rows[active.len()..most];

    let mut enabled: Vec<FanEntryRef<'_>> = active.iter().map(|r| r.as_entry()).collect();
    enabled.extend(table.extra_curves.iter().map(|c| c.as_entry()));

    let mut entries: Vec<FanEntryRef<'_>> = table.rows[..most].iter().map(|r| r.as_entry()).collect();
    entries.extend(table.extra_curves.iter().map(|c| c.as_entry()));

    let bits: BTreeSet<u8> = enabled.iter().map(|e| e.flag_byte & FAN_ZERO_RPM_BITS).collect();
    let state = if bits.len() == 1 && bits.contains(&FAN_ZERO_RPM_BITS) {
        Some(1i64)
    } else if bits.len() == 1 && bits.contains(&0) {
        Some(0i64)
    } else {
        None
    };

    let has_single_bit = bits.iter().any(|&v| v != 0 && v != FAN_ZERO_RPM_BITS);
    let mut reason = if has_single_bit {
        Some(
            "read-only: an enabled fan policy entry sets only one of bits 1 and 2 of its flag byte (0x32); GSP-RM reads them as two separate booleans"
                .to_string(),
        )
    } else if state.is_none() {
        Some(
            "read-only: the enabled fan policy entries disagree about bits 1 and 2 of their flag byte (0x32)"
                .to_string(),
        )
    } else if later
        .iter()
        .any(|r| (r.flag_byte & FAN_ZERO_RPM_BITS) != FAN_ZERO_RPM_BITS * (state.unwrap() as u8))
    {
        Some(
            "read-only: a stored fan channel entry that a larger channel count enables differs from the enabled entries in bits 1 and 2 of its flag byte (0x32)"
                .to_string(),
        )
    } else {
        None
    };

    let companion = if reason.is_none() && later.is_empty() {
        fan_stop_template(parser, &entries, state)?
    } else {
        None
    };
    if reason.is_none()
        && companion.is_none()
        && state == Some(0)
        && !entries
            .iter()
            .all(|e| fan_stop_parameters(b, e.policy_offset) && fan_stop_accepted(b, e.policy_offset))
    {
        reason = Some(
            "read-only: a fan policy entry stores no fan-stop parameters (two nonzero temperatures at bytes 30..33, the upper at least the lower, and byte 46 other than 0xff) in a block GSP-RM accepts with bit 1 set (word 44 nonzero, dword 38 >= dword 34 and word 42 nonzero), and no reviewed template applies (the one for the RTX PRO 6000 Max-Q needs its stock entries), so 1 is not offered"
                .to_string(),
        );
    }

    let editable = reason.is_none() && can_edit(image, parser);
    let flags: Vec<u8> = entries.iter().map(|e| e.flag_byte).collect();
    let layout: Vec<LayoutEntry> = vec![
        (0, flags.iter().map(|&f| vec![f & !FAN_ZERO_RPM_BITS]).collect()),
        (1, flags.iter().map(|&f| vec![f | FAN_ZERO_RPM_BITS]).collect()),
    ];
    let (note, template) = fan_stop_template_info(parser, if editable { companion.as_deref() } else { None });
    let rows_slice: Vec<&FanRow> = table.rows[..most].iter().collect();
    let (notes, extra) = if reason.is_none() {
        fan_zero_rpm_notes(parser, &table, &rows_slice, state, &note)
    } else {
        (String::new(), BTreeMap::new())
    };
    let exp_flag = if companion.is_some() || extra.contains_key("channel_bit4_clear") {
        Some(true)
    } else {
        experimental_flag(parser, "fan_zero_rpm")
    };

    let common = "bits 1 and 2 of the flag byte (0x32) of every enabled fan policy entry (the channel entries and the enabled curves past them), both set (1) or both clear (0); GSP-RM decodes them as two separate booleans; in the corpus every GeForce GB20x image sets both and every RTX PRO image clears both; each entry keeps its other flag bits, and the stored channel entries a larger channel count enables take the same bits; ";
    let final_reason = reason.unwrap_or_else(|| {
        if exp_flag.is_some() {
            format!(
                "experimental, opt-in: {common}hardware-tested on one HP Omen RTX 5090: with 1 the fans stood still at idle and started under load; other boards and setting 0 not hardware-tested{notes}{FAN_ZERO_RPM_MANUAL_NOTE}"
            )
        } else {
            format!("opt-in: {common}{FAN_ZERO_RPM_TESTED}{notes}{FAN_ZERO_RPM_MANUAL_NOTE}")
        }
    });

    let mut evidence = vec![
        fan_zero_rpm_firmware_evidence(),
        fan_zero_rpm_corpus_evidence(),
        fan_zero_rpm_driver_evidence(),
        fan_zero_rpm_owner_evidence(),
        fan_zero_rpm_hardware(),
    ];
    if template.is_some() {
        evidence.push(fan_stop_template_evidence());
    }

    let offsets: Vec<usize> = entries.iter().map(|e| e.flag_offset).collect();
    let fan_entries: Vec<usize> = entries.iter().map(|e| e.index).collect();
    let mut builder = field(
        "fan_zero_rpm",
        "Fan zero RPM (fans may stand still at low temperature)",
        "flag",
    )
    .current_opt_i64(state)
    .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
    .editable(editable)
    .evidence(evidence)
    .offsets(if editable { offsets } else { Vec::new() })
    .encoding(if editable { Encoding::U8 } else { Encoding::None })
    .scale_i64(1)
    .layout(if editable { layout } else { Vec::new() })
    .companion(if editable {
        companion.unwrap_or_default()
    } else {
        Vec::new()
    })
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .experimental_opt(exp_flag)
    .opt_in(true)
    .value_semantics("stored-fan-zero-rpm")
    .extra("fan_entries", json!(fan_entries))
    .reason(final_reason);
    if let Some(tmpl) = template {
        builder = builder.extra("fan_stop_template", tmpl);
    }
    if editable {
        builder = builder.extras(extra);
    }
    Ok(vec![builder.build()])
}

fn fan_closed_loop_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin): v0x20 fan policy entry parser 0x11cb000 and fan control entry validator 0x12f9130, read with the GA102-GA107 chip settings",
        "observation": "the parser decodes bit 0 of the flag byte (0x32) inverted into a boolean of its own (0x11cb3d4), apart from bits 1|2, 3 and 4; the validator compares the control unit of each policy in the first policy mask of a control entry with the unit the control entry holds (0x12f923e/0x12f9242) and on a mismatch logs, asserts and returns 0x40 (NV_ERR_INVALID_STATE); every stored GB20x control entry names its own channel entry and the extra curves 4 and 5 in that mask (byte 5 = 0x30 | 1 << i), so every channel shares the unit with the extra curves and so with every other channel; whether a mismatch stops the GPU or only fan control was not traced",
        "set_tested": false,
    })
}

fn fan_closed_loop_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x, Ada and Ampere VBIOS corpus",
        "observation": "every enabled fan policy entry sets bit 0 (GeForce 0x17/0x07, RTX PRO 0x11/0x01 or 0x01) except on the two ASUS RTX 5090 XOC images and the MSI RTX 5090 Lightning image (0x16 on the channel entries, 0x06 on the extra curves), which are also the only images whose active cooler rows store byte 0 = 1 (2 on every other GB20x, Ada and Ampere image); no image mixes bit 0 across its enabled entries; the XOC images keep their stored, disabled third channel entry at 0x17, the Lightning at 0x16; every Ada and Ampere image sets bit 0 on every entry; no shipped image stores bit 0 clear with cooler byte 0 = 2",
    })
}

fn fan_closed_loop_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "set_tested": true,
        "source": "owner report with a contributed patch (issue #33): an edited image loaded as an override (Windows loader, driver 621.01)",
        "scope": "one ASUS ROG RTX 5090 (VBIOS 98.02.2E.40.E0, outside the reviewed corpus) whose fan channel 2 reads 0 RPM (one fan disconnected, its header damaged); only 0 was tried",
        "observed": "with the stock image the centre fan of channel 2 ran at full speed whenever the fans started; with bit 0 cleared on entries 0, 1 and 2 (0x17 -> 0x16) and on the extra curves (0x07 -> 0x06) both channels followed the stock curve by percent, channel 2 reported the same percent as channel 1 instead of 0 % and its centre fan no longer ran flat out; at idle both channels read 0 % with the fans stopped (zero RPM kept working); the side fans ran faster per percent than with the stock image (about 722 RPM at 33 % against about 555 RPM at 31 %); the driver fan duty range stayed 30-100 %",
    })
}

const FAN_CLOSED_LOOP_COOLER_REASON: &str = "read-only: an active fan cooler row of this image stores byte 0 other than 2, the value of every ROM that ships bit 0 of its fan policy flag bytes (0x32) set; the ASUS XOC and MSI Lightning RTX 5090 images store 1 there with bit 0 clear, and no shipped ROM sets bit 0 with that value, so the editor leaves the control unit as stored; with bit 0 clear a manual percent sets the PWM as a share of the level maximum, and on the one card tested that way the fans followed the level points of the curves, not the speed points (the fan controller code is encrypted, so this is not verified)";
const FAN_CLOSED_LOOP_REASON: &str = "experimental, opt-in: bit 0 of the flag byte (0x32) of every fan policy entry (the channel entries, the stored channel entries a larger channel count enables and the enabled curves past them); 1, the form of every shipped ROM but the ASUS XOC and MSI Lightning ones, makes a percent an RPM target the fan controller holds on the tachometer, 0 makes it set the PWM as a share of the level maximum; GSP-RM requires the policies of a control entry to share the bit and every channel's control entry combines its own entry with the extra curves, so all channels change together; with 0 the same percent can give another speed and 100 % PWM may run a fan past the speed maximum of its row; each entry keeps its other flag bits; the form 0 gives here (bit 0 clear with cooler row byte 0 = 2) is in no shipped ROM (the XOC and Lightning ones store byte 0 = 1) and rests on one hardware result: on an ASUS ROG RTX 5090 whose channel 2 tachometer read 0 RPM, both channels followed the curve by percent, the fans followed the level points of the curves, not the speed points (the fan controller code is encrypted, so this is not verified), and zero RPM kept working (issue #33); not hardware-tested on a card whose tachometers work";

/// Fan closed-loop RPM vs open-loop percent control switch (`fan_closed_loop`).
pub fn fan_closed_loop(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    let RomBackend::Blackwell(bw) = parser else {
        return Ok(Vec::new());
    };
    let Some(table) = load_fan_table(parser)? else {
        return Ok(Vec::new());
    };
    let notebook = bw.notebook_power_layout().unwrap_or(true);
    let active: Vec<&FanRow> = table.rows.iter().filter(|r| r.active).collect();
    if notebook || (active.is_empty() && table.extra_curves.is_empty()) {
        return Ok(Vec::new());
    }
    let b = parser.blob();
    let shared = active.iter().map(|r| r.pwm_frequency_hz).collect::<BTreeSet<_>>().len() == 1
        && active.iter().all(|r| b[r.offset + 13] == 0);
    let most = if shared {
        fan_layouts(parser, &table, false).1
    } else {
        active.len()
    };
    let later = &table.rows[active.len()..most];

    let mut enabled: Vec<FanEntryRef<'_>> = active.iter().map(|r| r.as_entry()).collect();
    enabled.extend(table.extra_curves.iter().map(|c| c.as_entry()));

    let mut entries: Vec<FanEntryRef<'_>> = table.rows[..most].iter().map(|r| r.as_entry()).collect();
    entries.extend(table.extra_curves.iter().map(|c| c.as_entry()));

    let bits: BTreeSet<u8> = enabled.iter().map(|e| fan_unit(parser, e.policy_offset)).collect();
    let state = if bits.len() == 1 {
        Some(i64::from(*bits.iter().next().unwrap()))
    } else {
        None
    };

    let reason = if state.is_none() {
        Some(
            "read-only: the enabled fan policy entries disagree about bit 0 of their flag byte (0x32), the control unit that the policies of one control entry must share"
                .to_string(),
        )
    } else if active.iter().any(|r| r.enable != FAN_CLOSED_LOOP_COOLER) {
        Some(FAN_CLOSED_LOOP_COOLER_REASON.to_string())
    } else if later
        .iter()
        .any(|r| i64::from(fan_unit(parser, r.policy_offset)) != state.unwrap())
    {
        Some(
            "read-only: a stored fan channel entry that a larger channel count would enable differs from the enabled entries in bit 0 of its flag byte (0x32), so the channel count stops below it, and the editor leaves the control unit as stored"
                .to_string(),
        )
    } else {
        None
    };

    let editable = reason.is_none() && can_edit(image, parser);
    let flags: Vec<u8> = entries.iter().map(|e| b[e.flag_offset]).collect();
    let layout: Vec<LayoutEntry> = vec![
        (0, flags.iter().map(|&f| vec![f & !FAN_CLOSED_LOOP_BIT]).collect()),
        (1, flags.iter().map(|&f| vec![f | FAN_CLOSED_LOOP_BIT]).collect()),
    ];
    let offsets: Vec<usize> = entries.iter().map(|e| e.flag_offset).collect();
    let fan_entries: Vec<usize> = entries.iter().map(|e| e.index).collect();

    Ok(vec![field(
        "fan_closed_loop",
        "Fan RPM-target control (0: a percent sets the PWM)",
        "flag",
    )
    .current_opt_i64(state)
    .bounds_opt_i64(editable.then_some(0), editable.then_some(1))
    .editable(editable)
    .evidence(vec![
        fan_closed_loop_firmware_evidence(),
        fan_control_firmware_evidence(),
        fan_closed_loop_corpus_evidence(),
        fan_closed_loop_hardware(),
    ])
    .offsets(if editable { offsets } else { Vec::new() })
    .encoding(if editable { Encoding::U8 } else { Encoding::None })
    .scale_i64(1)
    .layout(if editable { layout } else { Vec::new() })
    .writable_status_opt(if editable { None } else { Some("unsupported") })
    .experimental_opt(experimental_flag(parser, "fan_closed_loop"))
    .opt_in(true)
    .value_semantics("stored-fan-control-unit")
    .extra("fan_entries", json!(fan_entries))
    .reason(reason.unwrap_or_else(|| FAN_CLOSED_LOOP_REASON.to_string()))
    .build()])
}

fn fan_zero_rpm_temps_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), fan policy entry parser, policy constructor and configuration export",
        "observation": "every enabled policy entry, a channel entry or a curve past the cooler rows, is decoded the same way: bytes 30..33 become two temperatures (1/32 C words, kept in 1/256 C) next to the two booleans of flag bits 1 and 2 and byte 46; the policy constructor copies all of them into the policy configuration and its export passes them on together; no comparison against a measured temperature was traced, so which value stops and which starts the fans is not established",
        "set_tested": false,
    })
}

fn fan_zero_rpm_temps_v2_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin, built for GA10x, AD10x and GB20x) and the Windows driver 617.42 (nvlddmkm.sys), fan policy table dispatch and entry parsers",
        "observation": "the version byte of the policy table selects the parser: version 0x20 tables with 51-byte entries, which every Ada and Ampere image stores as GB20x does, take the same entry parser, which decodes bytes 30..33 and 46 with flag bits 1 and 2 as on GB20x; the Windows driver decodes the same bytes; no chip check was found above the dispatch, so that Ada and Ampere boards run this parser is inferred from the shared table version",
        "set_tested": false,
    })
}

fn fan_zero_rpm_temps_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x VBIOS corpus",
        "observation": "every GPU-driven image but the RTX PRO 6000 Max-Q stores a rising nonzero pair and byte 46 = 0 on each enabled entry: 43/50, 50/55 or 50/60 C on the channel entries, 60-80/70-90 C on the curves past them, also on RTX PRO images with zero RPM off; the Max-Q stores 0/0 and byte 46 = 0xff",
    })
}

fn ada_fan_zero_rpm_temps_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ada VBIOS corpus",
        "observation": "every GeForce image stores a rising nonzero pair and byte 46 = 0 on each enabled entry, the same in both image chains, with flag bits 1 and 2 set (0x17/0x07): 40/50 to 60/70 C on the channel entries, 50-80/63-90 C on the extra curves; the RTX 4000, 4000 SFF, 4500 and 2000 Ada store pairs with both bits clear (0x11/0x01); the RTX 5000 and 6000 Ada store 0/0 and byte 46 = 0xff",
    })
}

fn ampere_fan_zero_rpm_temps_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "Ampere VBIOS corpus",
        "observation": "most GeForce images store a rising nonzero pair and byte 46 = 0 on each enabled entry, the same in every image chain, with flag bits 1 and 2 set (0x17/0x07): 38.875-55/55-60 C on the channel entries, 50-67/67-75 C on the extra curves; others store pairs with both bits clear (0x11/0x01: an RTX 3080, an RTX 3060 Ti, the GA106 RTX 3050 and RTX A2000) or bit 1 alone (0x13/0x03: an RTX 3090, an RTX 3070, the RTX 3060 8GB), and one RTX 3060 mixes 0x13 and 0x07; the RTX 3050 6GB stores 52/55 C with byte 46 = 0xff on both enabled entries (0x17), so no pair is offered there; the RTX A1000, A4000, A4500, A5000, A5500 and A6000 store 0/0 and byte 46 = 0xff",
    })
}

fn fan_zero_rpm_temps_hardware() -> Value {
    json!({
        "kind": "hardware-test",
        "set_tested": true,
        "source": "owner report: an edited image loaded as an override (Windows loader)",
        "scope": "one Zotac RTX 5080; its image is outside the reviewed corpus",
        "observed": "with the stored 43/50 C the idle fans started at about 52 C; with the upper temperature set to 60 C the fans stayed at 0 RPM at 59 C during video playback; which entries were edited and whether the lower temperature changed were not reported, and a start at 60 C was not observed",
    })
}

const FAN_ZERO_RPM_HIGH_TESTED: &str = "tested on hardware on one Zotac RTX 5080: with the upper raised to 60 C the fans stayed stopped at 59 C (issue #12)";
const FAN_ZERO_RPM_TEMPS_OFF_REASON: &str = "read-only: fan_zero_rpm is read-only on this image (see its reason), so the editor leaves the zero RPM temperatures as stored";

/// Per-policy zero-RPM lower/upper temperature thresholds (`fan_*_zero_rpm_{low,high}_temp_c`).
pub fn fan_zero_rpm_temperatures(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if turing(parser) {
        return Ok(Vec::new());
    }
    let Some(table) = load_fan_table(parser)? else {
        return Ok(Vec::new());
    };
    let (evidence, tested, offered) = if is_blackwell(parser) {
        (
            vec![
                fan_zero_rpm_temps_firmware_evidence(),
                fan_zero_rpm_temps_corpus_evidence(),
                fan_zero_rpm_temps_hardware(),
            ],
            "hardware-tested on one RTX 5080: with the upper raised to 60 C the fans stayed stopped at 59 C; the lower value and other boards not hardware-tested",
            true,
        )
    } else {
        let switch = legacy_fan_stop(parser)?;
        let offered = switch.is_some_and(|s| s.reason.is_none());
        (
            vec![
                fan_zero_rpm_temps_v2_evidence(),
                fan_zero_rpm_temps_firmware_evidence(),
                if ada(parser) {
                    ada_fan_zero_rpm_temps_corpus_evidence()
                } else {
                    ampere_fan_zero_rpm_temps_corpus_evidence()
                },
            ],
            "not hardware-tested on Ada or Ampere",
            offered,
        )
    };

    let writable = can_edit(image, parser);
    let b = parser.blob();
    let ceiling = i64::from(FAN_ZERO_RPM_TEMP_CEILING);
    let floor = i64::from(FAN_ZERO_RPM_TEMP_FLOOR);
    let mut result = Vec::new();
    for item in fan_stop_owners(&table) {
        let pol = item.entry.policy_offset;
        if !fan_stop_parameters(b, pol) {
            continue;
        }
        let at = pol + 30;
        let low = i64::from(u16::from_le_bytes([b[at], b[at + 1]]));
        let high = i64::from(u16::from_le_bytes([b[at + 2], b[at + 3]]));
        let first = i64::from(u16::from_le_bytes([b[pol + 18], b[pol + 19]]));
        let accepted = fan_stop_accepted(b, pol);
        let (copied, copies_attr) = policy_copy_note(&table, &[item.entry]);
        let inside = high <= ceiling && offered && accepted;
        let editable = inside && writable;
        let top = first.min(ceiling);
        let stuck = low >= top;
        let low_note = if low == high {
            "; stored equal to the upper, which leaves no hysteresis: with zero RPM on the fans may stop and start often around it, so set it a few degrees below"
        } else {
            ""
        };
        let high_note = if stuck {
            "; the stored lower is at or above point 1, so the upper comes down to point 1 only with the lower set below it in the same edit"
        } else {
            ""
        };

        for (side, word, current, lo, hi, offset, note_side) in [
            ("low", "lower", low, floor, high - 1, at, low_note),
            (
                "high",
                "upper",
                high,
                if stuck { floor + 1 } else { low + 1 },
                top,
                at + 2,
                high_note,
            ),
        ] {
            let places = policy_mirrors(item.entry, offset);
            let (offsets, _) = chain_copies(parser, &places, 2, &[])?;
            let key = format!("{}_zero_rpm_{side}_temp_c", item.prefix);
            let exp_flag = experimental_flag(parser, &key);
            let reason = if inside {
                let prefix_exp = if exp_flag.is_some() { "experimental, " } else { "" };
                let test_str = if exp_flag.is_some() {
                    tested
                } else {
                    FAN_ZERO_RPM_HIGH_TESTED
                };
                format!(
                    "{prefix_exp}opt-in: the {word} of the two temperatures (bytes 30..33) of the {} fan policy entry, which the driver reads with the zero RPM flag bits; idle fans most likely stop below the lower and start again above the upper one, and other fan policies and sensors may still decide what the fans do; the lower stays above 0 C and below the upper, the upper at most point 1 of the same entry's fan curve and 110 C (an editor limit), and with zero RPM on an edit that leaves the upper above point 1 is refused; {test_str}{copied}{note_side}",
                    item.owner
                )
            } else if !offered {
                FAN_ZERO_RPM_TEMPS_OFF_REASON.to_string()
            } else if !accepted {
                format!(
                    "read-only: the {} fan policy entry stores a fan-stop block GSP-RM would refuse with bit 1 set (word 44 or word 42 zero, or dword 38 below dword 34)",
                    item.owner
                )
            } else {
                format!(
                    "read-only: the upper temperature of the {} fan policy entry is above 110 C, outside the reviewed shape",
                    item.owner
                )
            };

            let mut builder = field(&key, format!("{} zero RPM {word} temperature", item.name), "C")
                .current_f64((current as f64) / 32.0)
                .bounds_f64((lo as f64) / 32.0, (hi as f64) / 32.0)
                .editable(editable)
                .evidence(evidence.clone())
                .offsets(if editable { offsets } else { Vec::new() })
                .encoding(if editable { Encoding::U16 } else { Encoding::None })
                .scale_i64(32)
                .stored_units("1/32 C")
                .experimental_opt(exp_flag)
                .opt_in(true)
                .writable_status_opt(if editable { None } else { Some("unsupported") })
                .value_semantics(format!("stored-fan-zero-rpm-{word}-temperature"))
                .extra("fan_policy", json!(item.entry.index))
                .reason(reason);
            if editable {
                builder = builder.ordering_group("fan-temperature", json!(0), json_f64((ceiling as f64) / 32.0));
            }
            if let Some(ch) = item.fan_channel {
                builder = builder.extra("fan_channel", json!(ch));
            }
            builder = builder.extra("fan_rows", json!(item.fan_rows));
            if let Some(ref copies) = copies_attr {
                builder = builder.extra("fan_policy_copies", copies.clone());
            }
            result.push(builder.build());
        }
    }
    Ok(result)
}

fn fan_zero_rpm_power_firmware_evidence() -> Value {
    json!({
        "kind": "static-firmware-analysis",
        "source": "GSP-RM firmware 615.78.08 (gsp_ga10x.bin), fan policy entry parser and validator (0x1b20c44)",
        "observation": "bytes 34..41 are two u32 values the parser keeps with the zero RPM temperatures, words 42 and 44 and byte 46; with flag bit 1 set and byte 46 other than 0xff the validator requires dword 38 >= dword 34 and word 42 nonzero; the comparison against a measured power runs in the fan controller, outside GSP-RM, so the units (mW), the power reading (byte 46 most likely names power channel 0) and which value stops and which starts the fans are inferred",
    })
}

fn fan_zero_rpm_power_corpus_evidence() -> Value {
    json!({
        "kind": "structural-table",
        "source": "GB20x, Ada and Ampere VBIOS corpus and two RTX 5090 D owner images",
        "observation": "every entry with a fan-stop block stores two rising u32 values at bytes 34..41, with word 42 61 or 184, word 44 5000 and byte 46 0: 50000/100000 on most GeForce GB202 images, 50000/60000 on an RTX 5090 D Vanguard, 30000/100000 on the RTX 5090 FE and the RTX PRO boards, 90000/100000 on the RTX 5080 and 5070 Ti; Ada and Ampere store lowers of 20000 to 350000 and uppers of 50000 to 1300000; the RTX PRO 6000 Max-Q stores zeros and 0xff (no power gate)",
    })
}

fn fan_zero_rpm_power_owner_evidence() -> Value {
    json!({
        "kind": "owner-report",
        "set_tested": false,
        "source": "GitHub issue 46: RTX 5090 D V2 and RTX 5090 D Vanguard owners (Windows)",
        "observation": "the Vanguard image stores an upper of 60000 and its fans start as soon as the board draws 60 W, also at 30 C; the RTX 5090 D V2 image stores a lower of 50000 and its fans kept turning after a game while NVIDIA Instant Replay held the idle draw above about 50 W; its owner reports that a copy with a raised value (made with a third-party build) let them stop there",
    })
}

const FAN_ZERO_RPM_POWER_OFF_REASON: &str = "read-only: fan_zero_rpm is read-only on this image (see its reason), so the editor leaves the zero RPM power thresholds as stored";

/// Per-policy zero-RPM lower/upper power thresholds (`fan_*_zero_rpm_{low,high}_power_w`).
pub fn fan_zero_rpm_power(image: &BiosImage, parser: &RomBackend) -> VbiosResult<Vec<FieldBinding>> {
    if turing(parser) {
        return Ok(Vec::new());
    }
    let Some(table) = load_fan_table(parser)? else {
        return Ok(Vec::new());
    };
    let offered = if is_blackwell(parser) {
        true
    } else {
        legacy_fan_stop(parser)?.is_some_and(|s| s.reason.is_none())
    };
    let writable = can_edit(image, parser);
    let evidence = vec![
        fan_zero_rpm_power_firmware_evidence(),
        fan_zero_rpm_power_corpus_evidence(),
        fan_zero_rpm_power_owner_evidence(),
    ];
    let b = parser.blob();
    let floor = i64::from(FAN_ZERO_RPM_POWER_FLOOR);
    let factor = FAN_ZERO_RPM_POWER_FACTOR as i64;
    let mut result = Vec::new();
    for item in fan_stop_owners(&table) {
        let base = item.entry.policy_offset;
        if !fan_stop_parameters(b, base) {
            continue;
        }
        let at = base + 34;
        let low = i64::from(u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]));
        let high = i64::from(u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]));
        let accepted = fan_stop_accepted(b, base);
        let (copied, copies_attr) = policy_copy_note(&table, &[item.entry]);
        let rising = 0 < low && low <= high;
        let low_range = (floor, (high - 1).min(factor * low));
        let high_range = (low + 1, factor * high);
        let inside = offered && accepted && rising && low_range.0 <= low_range.1 && high_range.0 <= high_range.1;
        let editable = inside && writable;

        for (side, word, current, offset, (lo, hi), sem_idx) in [
            ("low", "lower", low, at, low_range, 0usize),
            ("high", "upper", high, at + 4, high_range, 1usize),
        ] {
            let places = policy_mirrors(item.entry, offset);
            let (offsets, _) = chain_copies(parser, &places, 4, &[])?;
            let key = format!("{}_zero_rpm_{side}_power_w", item.prefix);
            let reason = if inside {
                format!(
                    "experimental, opt-in: the {word} of the two power values (bytes 34..41, most likely mW) of the {} fan policy entry, next to its zero RPM temperatures; idle fans most likely stop only below the lower value and the lower temperature, and start again above the upper value or the upper temperature, so the temperatures still start them; the lower stays at 1 W or more and below the upper, and each value at most 200 % of the value this ROM stores (the stock value on an unedited ROM, the edited one on a copy); which power reading the fan controller compares is not known; not hardware-tested{copied}",
                    item.owner
                )
            } else if !offered {
                FAN_ZERO_RPM_POWER_OFF_REASON.to_string()
            } else if !accepted {
                format!(
                    "read-only: the {} fan policy entry stores a fan-stop block GSP-RM would refuse with bit 1 set (word 44 or word 42 zero, or dword 38 below dword 34)",
                    item.owner
                )
            } else {
                format!(
                    "read-only: the {} fan policy entry stores no rising power pair above 1 W",
                    item.owner
                )
            };

            let mut builder = field(&key, format!("{} zero RPM {word} power", item.name), "W")
                .current_f64((current as f64) / 1000.0)
                .bounds_opt_f64(
                    editable.then_some((lo as f64) / 1000.0),
                    editable.then_some((hi as f64) / 1000.0),
                )
                .editable(editable)
                .evidence(evidence.clone())
                .offsets(if editable { offsets } else { Vec::new() })
                .encoding(if editable { Encoding::U32 } else { Encoding::None })
                .scale_i64(1000)
                .stored_units("mW")
                .experimental(true)
                .opt_in(true)
                .writable_status_opt(if editable { None } else { Some("unsupported") })
                .value_semantics(FAN_ZERO_RPM_POWER_SEMANTICS[sem_idx])
                .extra("fan_policy", json!(item.entry.index))
                .reason(reason);
            if editable {
                builder = builder.ordering_group(
                    format!("fan-stop-power-{}", item.entry.index),
                    json_f64((floor as f64) / 1000.0),
                    json_f64(((factor * current) as f64) / 1000.0),
                );
            }
            if let Some(ch) = item.fan_channel {
                builder = builder.extra("fan_channel", json!(ch));
            }
            builder = builder.extra("fan_rows", json!(item.fan_rows));
            if let Some(ref copies) = copies_attr {
                builder = builder.extra("fan_policy_copies", copies.clone());
            }
            result.push(builder.build());
        }
    }
    Ok(result)
}
