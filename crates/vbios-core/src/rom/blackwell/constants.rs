//! Constants and static layout descriptors for reviewed GB20x object-directory v3 VBIOS images.

/// Single-rail images (NVVDD only) accepted by static comparison.
/// 0x2BB1 RTX PRO 6000 Workstation, 0x2D04 RTX 5060 Ti, 0x2F04 RTX 5070.
pub const SINGLE_RAIL_IDS: [u16; 3] = [0x2BB1, 0x2D04, 0x2F04];

/// Split-rail desktop images accepted by static comparison with GET-reviewed desktop rows.
/// 0x2C31 RTX PRO 4500 Blackwell (GB203).
pub const STRUCTURAL_DESKTOP_IDS: [u16; 1] = [0x2C31];

/// Fingerprint of the NVVDD output OCP row 13 of single-rail images (SHA-256 of row bytes 0..13 and 25..102).
pub const SINGLE_RAIL_OCP_ROW: &str = "ad14cb826607972a1efca1069c575afaf906ddae4142a4fa01c5c7c3a6f9e688";

/// Reviewed NVVDD output monitor power channel (26 bytes).
pub const NVVDD_CHANNEL: [u8; 26] = [
    0x01, 0x01, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Reviewed NVVDD output monitor power device (25 bytes).
pub const NVVDD_POWER_DEVICE: [u8; 25] = [
    0x02, 0x00, 0x00, 0x00, 0x00, 0x14, 0x02, 0x00, 0x09, 0x00, 0x00, 0xFF, 0x60, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Reviewed MSVDD output monitor power channel (26 bytes).
pub const MSVDD_CHANNEL: [u8; 26] = [
    0x01, 0x10, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Reviewed MSVDD output monitor power device (25 bytes).
pub const MSVDD_POWER_DEVICE: [u8; 25] = [
    0x02, 0x20, 0x00, 0x00, 0x00, 0x14, 0x02, 0xFF, 0x00, 0x00, 0x00, 0x01, 0x6D, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Lookup for reviewed `(channel, power_device)` output chains by logical rail name (`"NVVDD"` or `"MSVDD"`).
pub fn output_chain(rail: &str) -> Option<(&'static [u8; 26], &'static [u8; 25])> {
    match rail {
        "NVVDD" => Some((&NVVDD_CHANNEL, &NVVDD_POWER_DEVICE)),
        "MSVDD" => Some((&MSVDD_CHANNEL, &MSVDD_POWER_DEVICE)),
        _ => None,
    }
}

/// Reviewed auxiliary power connector input channel (26 bytes): class-5 single input at 12 V on rail 0xDA.
pub const CONNECTOR_INPUT_CHANNEL: [u8; 26] = [
    0x05, 0xDA, 0x00, 0x1B, 0xB7, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// GET-reviewed slot policy row shape with monitor byte and range bytes excluded (bytes 0..5, 6..13, 25..102).
pub const SLOT_ROW_SHAPE: &str = "a0e2f8f8065365e2f1ddd5abe4185fc302f91fd4dff11106c1a263fc3fb153b9";

/// Policy indices that an override profile entry may name.
pub const PROFILE_POLICIES: [usize; 4] = [2, 7, 8, 9];

/// Row 2 bytes 0..13 of reviewed notebook TGP power layouts.
pub const NOTEBOOK_TGP_ROW_PREFIX: [u8; 13] = [
    0x01, 0x02, 0x00, 0x00, 0x00, 0x00, 0x01, 0x2B, 0x07, 0x00, 0x0C, 0xCC, 0x10,
];

/// Byte offset inside row 2 of the notebook base TGP field (u32 mW).
pub const NOTEBOOK_BASE_TGP_OFFSET: usize = 73;

/// u16 word offsets within a 65-byte rail row that may select a VFE equation.
pub const RAIL_SELECTORS: [usize; 22] = [
    0x0D, 0x0F, 0x11, 0x13, 0x15, 0x17, 0x1D, 0x1F, 0x21, 0x23, 0x29, 0x2B, 0x2D, 0x2F, 0x31, 0x33, 0x35, 0x37, 0x39,
    0x3B, 0x3D, 0x3F,
];

/// Rail row offset of the evaluated VMIN equation selector.
pub const VMIN_SELECTOR: usize = 0x13;

/// Rail row roles and byte offsets taken by runtime voltage-offset hooks.
pub const HOOK_ROLES: [(&str, usize); 4] = [("REL", 0x0D), ("ALT", 0x0F), ("OV", 0x11), ("VMIN", VMIN_SELECTOR)];

/// Expected VFE header slices `(bytes[0..6], bytes[7..14])` accepted by runtime hook tools.
pub const HOOK_VFE_HEADER: ([u8; 6], [u8; 7]) = (
    [0x30, 0x0E, 0x1D, 0xFF, 0x19, 0x00],
    [0x00, 0x00, 0x01, 0x08, 0x05, 0x00, 0x20],
);

/// Minimum BIT P token byte size accepted by runtime hook tools.
pub const HOOK_BIT_P_SIZE: usize = 0xF8;

/// Diagnostic when a rail selector names a hook-shaped equation outside a complete set.
pub const HOOK_PARTIAL_DIAGNOSTIC: &str =
    "selects a runtime voltage-offset hook outside a complete set of hooks, so the equation it adds to is not followed (runtime_voltage_offsets)";

/// Prefix of the `blocked` reason when hooks are in a partial or foreign state.
pub const HOOK_PARTIAL_BLOCKED: &str = "the selectors hold an incomplete or foreign set of hooks: ";

/// `blocked` reason when removing installed hooks would leave unused entries before used ones.
pub const HOOK_REMOVE_WAITS: &str =
    "removing the hooks would leave unused VFE entries before used ones: an edit after them (the GPC curve offset or the flat follow-OV copy) took the next unused entries; set it back first";

/// Reviewed entry type bytes of the P+0x104 table (object 0xA7).
pub const P104_ENTRY_TYPES: [u8; 3] = [0, 1, 3];

/// Static layout descriptor for one of the five per-channel GB20x fan tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanTableSpec {
    pub name: &'static str,
    pub pointer: usize,
    pub header: [u8; 4],
    pub header_size: usize,
    pub entry_size: usize,
    pub entries: usize,
    pub owner: u32,
}

/// The five per-channel fan tables in canonical order.
pub const FAN_TABLES: [FanTableSpec; 5] = [
    FanTableSpec {
        name: "cooler",
        pointer: 0x58,
        header: [0x10, 9, 0x1A, 4],
        header_size: 9,
        entry_size: 0x1A,
        entries: 4,
        owner: 0x1D,
    },
    FanTableSpec {
        name: "policy",
        pointer: 0x5C,
        header: [0x20, 4, 0x33, 0x0B],
        header_size: 4,
        entry_size: 0x33,
        entries: 0x0B,
        owner: 0x1E,
    },
    FanTableSpec {
        name: "mapping",
        pointer: 0x64,
        header: [0x10, 4, 5, 4],
        header_size: 4,
        entry_size: 5,
        entries: 4,
        owner: 0x20,
    },
    FanTableSpec {
        name: "control",
        pointer: 0xDC,
        header: [0x10, 4, 0x0D, 4],
        header_size: 4,
        entry_size: 0x0D,
        entries: 4,
        owner: 0x80,
    },
    FanTableSpec {
        name: "speed",
        pointer: 0xE0,
        header: [0x10, 4, 6, 4],
        header_size: 4,
        entry_size: 6,
        entries: 4,
        owner: 0x83,
    },
];

/// Byte offset of the flag byte inside each 51-byte fan policy entry.
pub const FAN_POLICY_FLAG_OFFSET: usize = 0x32;

/// Expected version byte of the thermal policy table (P+0x50, object 0x1B).
pub const THERMAL_POLICY_VERSION: u8 = 0x20;
/// Accepted header sizes of the thermal policy table.
pub const THERMAL_POLICY_HEADER_SIZES: [usize; 2] = [12, 22];
/// Entry size of the thermal policy table.
pub const THERMAL_POLICY_ENTRY_SIZE: usize = 48;

/// Expected 7-byte header of the factory clock record (P+0x98, object 0x26).
pub const FACTORY_CLOCK_HEADER: [u8; 7] = [0x10, 7, 5, 2, 5, 2, 0];

/// Static layout descriptor for the PERF_CF controller table (P+0xA8, object 0x60).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerfCfControllersSpec {
    pub version: u8,
    pub header_sizes: [usize; 2],
    pub entry_size: usize,
    pub owner: u32,
}

/// Reviewed PERF_CF controller table specification.
pub const PERF_CF_CONTROLLERS: PerfCfControllersSpec = PerfCfControllersSpec {
    version: 0x10,
    header_sizes: [6, 14],
    entry_size: 57,
    owner: 0x60,
};

/// Static layout descriptor for the PERF_CF policy table (P+0xAC, object 0x61).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerfCfPoliciesSpec {
    pub version: u8,
    pub header_size: usize,
    pub entry_size: usize,
    pub owner: u32,
}

/// Reviewed PERF_CF policy table specification.
pub const PERF_CF_POLICIES: PerfCfPoliciesSpec = PerfCfPoliciesSpec {
    version: 0x10,
    header_size: 5,
    entry_size: 10,
    owner: 0x61,
};

/// Static layout descriptor for one LPWR feature table (version 0x10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpwrTableSpec {
    pub name: &'static str,
    pub pointer: usize,
    pub owner: u32,
    pub header_size: usize,
    pub entry_size: usize,
    pub format: &'static str,
}

/// Reviewed LPWR feature tables in canonical order.
pub const LPWR_TABLES: [LpwrTableSpec; 8] = [
    LpwrTableSpec {
        name: "gr_pg",
        pointer: 0x80,
        owner: 0x39,
        header_size: 10,
        entry_size: 5,
        format: "<I",
    },
    LpwrTableSpec {
        name: "ms",
        pointer: 0x84,
        owner: 0x3A,
        header_size: 7,
        entry_size: 16,
        format: "<I",
    },
    LpwrTableSpec {
        name: "gr_rg",
        pointer: 0xD4,
        owner: 0x7E,
        header_size: 12,
        entry_size: 1,
        format: "<B",
    },
    LpwrTableSpec {
        name: "difr",
        pointer: 0xE8,
        owner: 0x8E,
        header_size: 11,
        entry_size: 18,
        format: "<I",
    },
    LpwrTableSpec {
        name: "nvdec",
        pointer: 0x11C,
        owner: 0xB4,
        header_size: 10,
        entry_size: 2,
        format: "<H",
    },
    LpwrTableSpec {
        name: "nvenc",
        pointer: 0x120,
        owner: 0xB5,
        header_size: 10,
        entry_size: 2,
        format: "<H",
    },
    LpwrTableSpec {
        name: "ofa",
        pointer: 0x124,
        owner: 0xB6,
        header_size: 10,
        entry_size: 2,
        format: "<H",
    },
    LpwrTableSpec {
        name: "nvjpg",
        pointer: 0x128,
        owner: 0xB7,
        header_size: 10,
        entry_size: 2,
        format: "<H",
    },
];

/// Looks up one LPWR feature table specification by name.
pub fn lpwr_table_spec(name: &str) -> Option<&'static LpwrTableSpec> {
    LPWR_TABLES.iter().find(|spec| spec.name == name)
}
