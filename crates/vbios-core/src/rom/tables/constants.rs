//! Structural constants and layout descriptors for Ada, Ampere (GA10x), and Turing VBIOS tables.

use crate::families::Family;
use std::ops::Range;

/// Reference header documenting nvgpu 3x power, 1x rail, and clock table prefixes.
pub const SOURCE: &str =
    "https://github.com/OE4T/linux-nvgpu/blob/patches-rel-36/drivers/gpu/nvgpu/include/nvgpu/bios.h";

/// Ada 3x power policy variants: `(version, header_size, entry_size)`.
pub const ADA_POWER_VARIANTS: [(u8, u8, u8); 3] = [(0x30, 0x32, 0x53), (0x30, 0x34, 0x5B), (0x30, 0x2C, 0x4B)];

/// Canonical Ada power policy entry prefix length hashed for shape matching.
pub const ADA_POWER_ENTRY: usize = 0x53;

/// PCIe slot input power channel entry (rail `0xff`, 26 bytes).
pub const SLOT_CHANNEL: [u8; 26] = [
    0x05, 0xFF, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// 12 V board input current channel entry (rail `0xe0`, 26 bytes).
pub const INPUT_12V_CHANNEL: [u8; 26] = [
    0x05, 0xE0, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0E, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// NVVDD output power sensor channel entry (class 1, rail 1, sensor byte 14 = 5, 26 bytes).
pub const NVVDD_POWER_CHANNEL: [u8; 26] = [
    0x01, 0x01, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// NVVDD output current sensor channel entry (class 1, rail 1, sensor byte 14 = 6, 26 bytes).
pub const NVVDD_CURRENT_CHANNEL: [u8; 26] = [
    0x01, 0x01, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Immutable Ada power policy role specification.
#[derive(Debug, Clone, Copy)]
pub struct AdaPolicySpec {
    pub role: &'static str,
    pub templates: &'static [&'static str],
    pub channel: &'static [u8; 26],
    pub units: &'static str,
}

/// Reviewed Ada power policy rows matched by immutable-shape SHA-256 and exact channel bytes.
pub const ADA_POLICIES: [AdaPolicySpec; 6] = [
    AdaPolicySpec {
        role: "slot_power",
        templates: &["830b68bb520fd6faeba192d232c4e7ad7348f678b381205b51e8ee6ec2677d2e"],
        channel: &SLOT_CHANNEL,
        units: "mW",
    },
    AdaPolicySpec {
        role: "slot_current",
        templates: &["85465d66d4ecc2254ab7289a60fb0850f70a98d87894c8e04cad62411685e66f"],
        channel: &SLOT_CHANNEL,
        units: "mA",
    },
    AdaPolicySpec {
        role: "input_current_0",
        templates: &["619656b5bd542e74f9ee95037ea1a783c9259a9b893ddbbea6f75cee0b65cc2b"],
        channel: &INPUT_12V_CHANNEL,
        units: "mA",
    },
    AdaPolicySpec {
        role: "input_current_1",
        templates: &["6951b88da34cafedf535fd5a1156bbf1113b025c30c7c781d44471c479bd9d85"],
        channel: &INPUT_12V_CHANNEL,
        units: "mA",
    },
    AdaPolicySpec {
        role: "nvvdd_power",
        templates: &[
            "9d19198c80cdab80086e534f5798abfbd94b2a63bebec446f4f95e16b15a0e90",
            "f9720229d16ba7765dee7d475d514604fa6fabb72a99de272c2a1e30c371768c",
        ],
        channel: &NVVDD_POWER_CHANNEL,
        units: "mW",
    },
    AdaPolicySpec {
        role: "nvvdd_current",
        templates: &[
            "066b0f41c3bce11684cee4c8b2682d738a02e12e9d991e1f18444becebea3465",
            "93d3c5c1448196872068413a3c76d5d6a981e70d1f8383b02b75dea5970daaba",
        ],
        channel: &NVVDD_CURRENT_CHANNEL,
        units: "mA",
    },
];

/// Looks up an [`AdaPolicySpec`] by role name.
pub fn ada_policy_spec(role: &str) -> Option<&'static AdaPolicySpec> {
    ADA_POLICIES.iter().find(|spec| spec.role == role)
}

/// SHA-256 of Ada auxiliary power connector row bytes 0 and 14..`0x53` (channel byte excluded).
pub const ADA_CONNECTOR_SHAPE: &str = "e48af26eb4a825082b0d78339ae3ec74adfc17de9718493db5dbe39435fbe085";

/// Auxiliary power connector rail IDs recognized on Ada boards.
pub const ADA_CONNECTOR_RAILS: [u8; 7] = [0xDA, 0xDB, 0xDC, 0xFA, 0xFB, 0xFC, 0xE4];

/// Channel bytes 8..15 observed on 16-pin Ada auxiliary connector channels (`curr_corr_offset = 200`).
pub const CONNECTOR_16PIN_PARAMETERS: [u8; 7] = [0x00, 0x00, 0xC8, 0x00, 0x00, 0x00, 0x00];

/// Power override profile table (`P+0xF4`, v0x10) header bytes.
pub const PROFILE_HEADER: [u8; 10] = [0x10, 0x0A, 0x05, 0x04, 0x07, 0x08, 0x01, 0x10, 0x09, 0x08];

/// Total byte size of the v0x10 power override profile table (`0xFE + 16 * 0x49`).
pub const PROFILE_BYTES: usize = 0xFE + 16 * 0x49;

/// Supported Ada power override profile selector fields (`0 => "maximum"`, `1 => "default"`).
pub const ADA_PROFILE_FIELDS: [(u32, &str); 2] = [(0, "maximum"), (1, "default")];

/// Looks up the profile field name for selector high bits (`selector >> 8`).
pub fn ada_profile_field_name(field: u32) -> Option<&'static str> {
    ADA_PROFILE_FIELDS
        .iter()
        .find_map(|&(code, name)| (code == field).then_some(name))
}

/// Reviewed Ada profile selection row headers (row 0 sense voter, row 1 threshold selector).
pub const ADA_SELECTION_HEADERS: [[u8; 5]; 2] = [[0x01, 0x08, 0x00, 0x00, 0x00], [0x02, 0x00, 0x00, 0x00, 0x00]];

/// Unused 7-byte entry inside an Ada profile selection row.
pub const SELECTION_UNUSED: [u8; 7] = [0x00, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00];

/// Sense code with both sense pins asserted (top cable power level).
pub const TOP_SENSE_CODE: u8 = 3;

/// Ada single-rail V20 voltage rail table header (`P+0x68`).
pub const ADA_RAIL_HEADER: [u8; 5] = [0x20, 0x05, 0x1F, 0x01, 0x00];

/// Ada VFE v30 table header prefix (`P+0x20`): 50 variables of 25 bytes, 25-byte equations.
pub const ADA_VFE_PREFIX: [u8; 5] = [0x30, 0x0B, 0x19, 0x32, 0x19];

/// V20 rail row selector roles and byte offsets (`REL`, `ALT`, `OV`, `VMIN`).
pub const ADA_ROLE_OFFSETS: [(&str, usize); 4] = [("REL", 4), ("ALT", 5), ("OV", 6), ("VMIN", 11)];

/// V20 rail row byte selecting the evaluated VMIN equation.
pub const ADA_VMIN_OFFSET: usize = 7;

/// V20 rail row byte range that may hold VFE equation selectors (`4..0x1F`).
pub const ADA_ROW_SELECTOR_BYTES: Range<usize> = 4..0x1F;

/// VFE variable type for a fused input (`SINGLE_SENSED_FUSE`).
pub const VFE_FUSE_VARIABLE: u8 = 4;

/// External tables outside VFE and rail tables that name VFE equations, in review order.
pub const EQUATION_INDEX_POINTERS: [(&str, (char, usize)); 3] = [
    ("clock programming", ('C', 0x0C)),
    ("FLL", ('C', 0x10)),
    ("voltage policy", ('P', 0x70)),
];

/// Reviewed layout of a table scanned by [`crate::rom::tables::TableRom::equation_index_names`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EquationIndexLayout {
    pub version: u8,
    pub headers: &'static [usize],
    pub entry_size: usize,
}

/// Returns the reviewed `(version, headers, entry_size)` layout for an external VFE-naming table.
pub fn equation_index_layout(family: Family, table: &str) -> Option<EquationIndexLayout> {
    match (family, table) {
        (Family::Ada, "clock programming") => Some(EquationIndexLayout {
            version: 0x40,
            headers: &[8],
            entry_size: 15,
        }),
        (Family::Ada, "FLL") => Some(EquationIndexLayout {
            version: 0x10,
            headers: &[8],
            entry_size: 16,
        }),
        (Family::Ada, "voltage policy") => Some(EquationIndexLayout {
            version: 0x10,
            headers: &[5],
            entry_size: 19,
        }),
        (Family::Ampere, "clock programming") => Some(EquationIndexLayout {
            version: 0x40,
            headers: &[8],
            entry_size: 13,
        }),
        (Family::Ampere, "FLL") => Some(EquationIndexLayout {
            version: 0x10,
            headers: &[7],
            entry_size: 15,
        }),
        (Family::Ampere, "voltage policy") => Some(EquationIndexLayout {
            version: 0x10,
            headers: &[5],
            entry_size: 17,
        }),
        (Family::Turing, "clock programming") => Some(EquationIndexLayout {
            version: 0x35,
            headers: &[10],
            entry_size: 13,
        }),
        (Family::Turing, "FLL") => Some(EquationIndexLayout {
            version: 0x10,
            headers: &[6, 7],
            entry_size: 15,
        }),
        (Family::Turing, "voltage policy") => Some(EquationIndexLayout {
            version: 0x10,
            headers: &[5],
            entry_size: 17,
        }),
        _ => None,
    }
}

/// Ada clocks table (`C+8`, v0x40, GV HAL) header prefix.
pub const ADA_CLOCK_HEADER: [u8; 9] = [0x40, 0x0D, 0x0F, 0x0A, 0x03, 0x01, 0x03, 0xE8, 0x03];

/// GV HAL clock rows for Ada and Ampere: `(domain, usage, ordering_low_byte, rail_sub_type)`.
pub const ADA_CLOCK_ROWS: [(&str, u8, u8, u8); 10] = [
    ("GPC", 1, 0x13, 1),
    ("XBAR", 1, 0x24, 1),
    ("DRAM", 1, 0x62, 1),
    ("SYS", 1, 0x35, 2),
    ("HUB", 1, 0x71, 2),
    ("VID", 1, 0x46, 1),
    ("PWR", 0, 0xFF, 0),
    ("DISP", 1, 0x80, 1),
    ("PCIEGEN", 1, 0x08, 2),
    ("HOST", 1, 0x57, 2),
];

/// Descriptor for one per-channel fan table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanTableSpec {
    pub name: &'static str,
    pub pointer: usize,
    pub header: [u8; 4],
    pub header_size: usize,
    pub entry_size: usize,
    pub entries: usize,
}

/// Ada and Ampere fan tables (`cooler`, `policy`, `mapping`, `control`, `speed`).
pub const ADA_FAN_TABLES: [FanTableSpec; 5] = [
    FanTableSpec {
        name: "cooler",
        pointer: 0x58,
        header: [0x10, 6, 0x1A, 2],
        header_size: 6,
        entry_size: 0x1A,
        entries: 2,
    },
    FanTableSpec {
        name: "policy",
        pointer: 0x5C,
        header: [0x20, 4, 0x33, 8],
        header_size: 4,
        entry_size: 0x33,
        entries: 8,
    },
    FanTableSpec {
        name: "mapping",
        pointer: 0x64,
        header: [0x10, 4, 5, 2],
        header_size: 4,
        entry_size: 5,
        entries: 2,
    },
    FanTableSpec {
        name: "control",
        pointer: 0xDC,
        header: [0x10, 4, 0x0D, 2],
        header_size: 4,
        entry_size: 0x0D,
        entries: 2,
    },
    FanTableSpec {
        name: "speed",
        pointer: 0xE0,
        header: [0x10, 4, 6, 2],
        header_size: 4,
        entry_size: 6,
        entries: 2,
    },
];

/// Number of per-channel fan entries in legacy table layouts.
pub const ADA_FAN_CHANNELS: usize = 2;

/// Thermal policy header role index byte positions (`4, 5, 6, 9`).
pub const THERMAL_ROLE_BYTES: [usize; 4] = [4, 5, 6, 9];

/// Thermal policy header byte naming the maximum operating temperature policy entry.
pub const THERMAL_MAX_TEMP_BYTE: usize = 9;

/// Returns `(header_size, entry_size)` for the thermal policy table (`P+0x50`) of `family`.
pub const fn thermal_policy_layout(family: Family) -> Option<(usize, usize)> {
    match family {
        Family::Turing | Family::Ampere => Some((0x0A, 0x28)),
        Family::Ada => Some((0x0B, 0x28)),
        _ => None,
    }
}

/// Byte size of one factory clock record entry (`{u8 flag, i32/u32 kHz}`).
pub const FACTORY_CLOCK_ENTRY: usize = 5;

/// Reviewed factory clock record headers (`P+0x98`) for `family`.
pub const fn factory_clock_headers(family: Family) -> &'static [&'static [u8]] {
    const TURING: &[&[u8]] = &[&[0x10, 0x06, 0x05, 0x02, 0x05, 0x02]];
    const AMPERE: &[&[u8]] = &[&[0x10, 0x07, 0x05, 0x02, 0x05, 0x02, 0x00]];
    const ADA: &[&[u8]] = &[
        &[0x10, 0x07, 0x05, 0x02, 0x05, 0x02, 0x00],
        &[0x10, 0x07, 0x05, 0x02, 0x05, 0x02, 0x01],
    ];
    match family {
        Family::Turing => TURING,
        Family::Ampere => AMPERE,
        Family::Ada => ADA,
        _ => &[],
    }
}

/// Reviewed PERF_CF controller table version (`P+0xA8`).
pub const LEGACY_PERF_CF_CONTROLLERS_VERSION: u8 = 0x10;
/// Reviewed PERF_CF controller table header size.
pub const LEGACY_PERF_CF_CONTROLLERS_HEADER: usize = 6;
/// Reviewed PERF_CF controller table entry sizes across Turing, Ampere, and Ada.
pub const LEGACY_PERF_CF_CONTROLLERS_ENTRY_SIZES: [usize; 4] = [24, 28, 32, 49];

/// Reviewed PERF_CF policy table `(version, header_size, entry_size)` (`P+0xAC`).
pub const LEGACY_PERF_CF_POLICIES: (u8, usize, usize) = (0x10, 5, 10);

/// Descriptor for one legacy LPWR feature table (`v0x10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpwrTableSpec {
    pub name: &'static str,
    pub pointer: usize,
    pub header_size: usize,
    pub entry_size: usize,
    pub format: &'static str,
}

/// Reviewed LPWR feature tables (`gr_pg`, `ms`, `gr_rg`, `difr`).
pub const LEGACY_LPWR_TABLES: [LpwrTableSpec; 4] = [
    LpwrTableSpec {
        name: "gr_pg",
        pointer: 0x80,
        header_size: 10,
        entry_size: 5,
        format: "<I",
    },
    LpwrTableSpec {
        name: "ms",
        pointer: 0x84,
        header_size: 7,
        entry_size: 15,
        format: "<I",
    },
    LpwrTableSpec {
        name: "gr_rg",
        pointer: 0xD4,
        header_size: 9,
        entry_size: 1,
        format: "<B",
    },
    LpwrTableSpec {
        name: "difr",
        pointer: 0xE8,
        header_size: 11,
        entry_size: 17,
        format: "<I",
    },
];

/// Looks up an [`LpwrTableSpec`] by feature table name.
pub fn lpwr_table_spec(name: &str) -> Option<&'static LpwrTableSpec> {
    LEGACY_LPWR_TABLES.iter().find(|spec| spec.name == name)
}

/// BIT pointers for PERF_CF and LPWR advanced tables.
pub const ADVANCED_TABLES: [(char, usize); 6] = [
    ('P', 0xA8),
    ('P', 0xAC),
    ('P', 0x80),
    ('P', 0x84),
    ('P', 0xD4),
    ('P', 0xE8),
];

/// BIT pointers of tables edited by Ada and Ampere fields (for checksum padding validation).
pub const ADA_EDITED_TABLES: [(char, usize); 16] = [
    ('P', 0x2C),
    ('P', 0x20),
    ('C', 8),
    ('P', 0x58),
    ('P', 0x5C),
    ('P', 0x64),
    ('P', 0xDC),
    ('P', 0xE0),
    ('P', 0x50),
    ('P', 0x98),
    ('P', 0xA8),
    ('P', 0xAC),
    ('P', 0x80),
    ('P', 0x84),
    ('P', 0xD4),
    ('P', 0xE8),
];

/// Standard 15-byte `0xff` checksum padding preceding an image checksum byte.
pub const CHECKSUM_PADDING: [u8; 15] = [0xFF; 15];

/// Empty closing table header accepted before `0..14` `0xff` fill bytes on Ampere and Ada images.
pub const EMPTY_TABLE_TAIL: [u8; 8] = [0x10, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];

/// Ampere 3x power policy variants: `(version, header_size, entry_size)`.
pub const AMPERE_POWER_VARIANTS: [(u8, u8, u8); 3] = [(0x30, 0x2C, 0x47), (0x30, 0x2C, 0x43), (0x30, 0x32, 0x47)];

/// Ampere 1-rail and 2-rail V20 voltage rail headers mapped to rail count.
pub const AMPERE_RAIL_HEADERS: [([u8; 5], usize); 2] =
    [([0x20, 0x05, 0x11, 0x01, 0x00], 1), ([0x20, 0x05, 0x11, 0x02, 0x01], 2)];

/// Inferred logical names of Ampere rails (`0 => NVVDD`, `1 => MSVDD`).
pub const AMPERE_RAIL_NAMES: [&str; 2] = ["NVVDD", "MSVDD"];

/// Ampere VFE v30 table header prefix (`P+0x20`): 50 variables of 25 bytes, 24-byte equations.
pub const AMPERE_VFE_PREFIX: [u8; 5] = [0x30, 0x09, 0x19, 0x32, 0x18];

/// Ampere clock rail sub-entry type override (`VID` uses rail sub-type 2).
pub const AMPERE_CLOCK_RAIL_TYPES: [(&str, u8); 1] = [("VID", 2)];

/// Power channel entry bytes 2..8 of a single 12 V input channel (`12_000_000 uV` and `0x1000`).
pub const CHANNEL_12V: [u8; 6] = [0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10];

/// Rail IDs of external 12 V connector sense channels on Ampere and Turing.
pub const AMPERE_CONNECTOR_RAILS: [u8; 4] = [0xFA, 0xFB, 0xFC, 0xE4];

/// Power channel relationship entry weight 1.0 (`0x00001000` in FXP20.12).
pub const UNIT_WEIGHT: [u8; 4] = [0x00, 0x10, 0x00, 0x00];

/// Turing 3x power policy variants: `(version, header_size, entry_size)`.
pub const TURING_POWER_VARIANTS: [(u8, u8, u8); 2] = [(0x30, 0x2C, 0x42), (0x30, 0x27, 0x42)];

/// Turing single-rail 1x voltage rail header (`P+0x68`, 14-byte row).
pub const TURING_RAIL_HEADER: [u8; 5] = [0x10, 0x05, 0x0E, 0x01, 0x00];

/// Turing VFE v30 table header prefix (`P+0x20`): 20 variables of 25 bytes, 24-byte equations.
pub const TURING_VFE_PREFIX: [u8; 5] = [0x30, 0x09, 0x19, 0x14, 0x18];

/// Turing 1x rail row selector roles and byte offsets (`REL`, `ALT`, `OV`).
pub const TURING_ROLE_OFFSETS: [(&str, usize); 3] = [("REL", 4), ("ALT", 5), ("OV", 6)];

/// Turing 1x rail row byte selecting the boot voltage equation.
pub const TURING_BOOT_OFFSET: usize = 8;
/// Turing 1x rail row byte selecting the evaluated VMIN limit equation.
pub const TURING_VMIN_OFFSET: usize = 9;
/// Turing 1x rail row byte selecting the voltage margin limit equation (expected `0xff`).
pub const TURING_MARGIN_OFFSET: usize = 10;

/// Turing clocks table (`C+8`, v0x35) header bytes.
pub const TURING_CLOCK_HEADER: [u8; 9] = [0x35, 0x09, 0x0B, 0x0A, 0x03, 0xE8, 0x03, 0x00, 0x00];

/// Turing GV HAL clock rows: `(domain, usage, ordering_low_byte)`.
pub const TURING_CLOCK_ROWS: [(&str, u8, u8); 10] = [
    ("GPC", 1, 0x13),
    ("XBAR", 2, 0x24),
    ("DRAM", 1, 0x62),
    ("SYS", 2, 0x35),
    ("HUB", 2, 0x71),
    ("VID", 2, 0x46),
    ("PWR", 0, 0xFF),
    ("DISP", 1, 0x80),
    ("PCIEGEN", 2, 0x08),
    ("HOST", 2, 0x57),
];

/// Turing fan tables (`cooler`, `policy`, `mapping`).
pub const TURING_FAN_TABLES: [FanTableSpec; 3] = [
    ADA_FAN_TABLES[0],
    FanTableSpec {
        name: "policy",
        pointer: 0x5C,
        header: [0x10, 6, 0x36, 2],
        header_size: 6,
        entry_size: 0x36,
        entries: 2,
    },
    ADA_FAN_TABLES[2],
];

/// Offset shift of Turing v0x10 fan policy curve fields relative to Ada v0x20 layout.
pub const TURING_CURVE_SHIFT: usize = 3;

/// Fixed bytes 9..17 expected in every active Turing fan policy entry.
pub const TURING_POLICY_BYTES: [u8; 8] = [0x23, 0x2B, 0x0A, 0x01, 0x00, 0x02, 0x80, 0x00];

/// BIT pointers of tables edited by Turing fields in the second data image.
pub const TURING_EDITED_TABLES: [(char, usize); 13] = [
    ('P', 0x2C),
    ('P', 0x20),
    ('P', 0x58),
    ('P', 0x5C),
    ('P', 0x64),
    ('P', 0x50),
    ('P', 0x98),
    ('P', 0xA8),
    ('P', 0xAC),
    ('P', 0x80),
    ('P', 0x84),
    ('P', 0xD4),
    ('P', 0xE8),
];

/// Relaxation factor applied to bounds from Ada override profiles that no cable sense code selects.
pub const UNREACHED_PROFILE_FACTOR: u32 = 2;

/// Families whose notebook power header exposes the runtime power limit switch (`runtime_limit_slot`).
pub const RUNTIME_LIMIT_FAMILIES: [Family; 2] = [Family::Turing, Family::Ampere];
