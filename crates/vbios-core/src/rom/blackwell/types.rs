//! Public data types returned by [`super::BlackwellRom`] decoders and integrity checks.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Parsed v3 object directory header and digest location (main or legacy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectDirectory {
    pub header: usize,
    pub header_size: usize,
    pub count: usize,
    pub data_base: usize,
    pub digest_offset: usize,
}

/// One 60-byte v3 object directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectEntry {
    pub index: usize,
    pub id: u32,
    pub header: usize,
    pub data: usize,
    pub size: usize,
    pub hash_offset: usize,
}

/// Integrity result of the legacy image's v3 object directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyDirectoryIntegrity {
    pub object_count: usize,
    pub bad_object_ids: Vec<u32>,
    pub directory_sha384_valid: bool,
}

/// Additive 8-bit checksum of one PCI image entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PciImageChecksum {
    pub start: usize,
    pub checksum: u8,
}

/// Full format-level integrity report of a [`super::BlackwellRom`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub object_count: usize,
    pub bad_object_ids: Vec<u32>,
    pub directory_sha384_valid: bool,
    pub image_checksums: Vec<u8>,
    pub pci_image_checksums: Vec<PciImageChecksum>,
    pub legacy_directory: Option<LegacyDirectoryIntegrity>,
    pub valid: bool,
    pub cryptographic_signature: String,
}

/// One decoded clock offset range row from the clock table (C+0x08, object 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockRangeRow {
    pub row: usize,
    pub domain: String,
    pub minimum_mhz: i16,
    pub maximum_mhz: i16,
    pub minimum_offset: usize,
    pub maximum_offset: usize,
}

/// One decoded 48-byte entry from the thermal policy table (P+0x50, object 0x1B).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalPolicyEntry {
    pub index: usize,
    pub offset: usize,
    pub policy_class: u8,
    pub byte1: u8,
    pub temperature_offset: usize,
    pub temperatures_raw: [i16; 3],
}

/// Decoded thermal policy table (P+0x50, object 0x1B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalPolicies {
    pub offset: usize,
    pub header_size: usize,
    pub entries: Vec<ThermalPolicyEntry>,
}

/// One signed frequency delta entry in factory clock array A.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryClockOffsetEntry {
    pub index: usize,
    pub offset: usize,
    pub flag: u8,
    pub value_offset: usize,
    pub khz: i32,
}

/// One unsigned clock target entry in factory clock array B.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryClockEntry {
    pub index: usize,
    pub offset: usize,
    pub flag: u8,
    pub value_offset: usize,
    pub khz: u32,
}

/// Decoded factory clock record (P+0x98, object 0x26).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryClocks {
    pub offset: usize,
    pub size: Option<usize>,
    pub reviewed: bool,
    pub header: [u8; 7],
    pub offsets: Vec<FactoryClockOffsetEntry>,
    pub clocks: Vec<FactoryClockEntry>,
}

/// One 57-byte entry from the PERF_CF controller table (P+0xA8, object 0x60).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfControllerEntry {
    pub index: usize,
    pub offset: usize,
    #[serde(rename = "type")]
    pub controller_type: u8,
    pub target_raw: u32,
    pub jump_raw: u32,
    pub domain: u8,
    pub hysteresis_up: u8,
    pub hysteresis_down: u8,
    pub target_offset: usize,
    pub jump_offset: usize,
    pub hysteresis_up_offset: usize,
    pub hysteresis_down_offset: usize,
}

/// Decoded PERF_CF controller table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfControllerTable {
    pub offset: usize,
    pub header_size: usize,
    pub entries: Vec<PerfCfControllerEntry>,
}

/// One 10-byte entry from the PERF_CF policy table (P+0xAC, object 0x61).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfPolicyEntry {
    pub index: usize,
    pub offset: usize,
    pub flags: u8,
    pub kind: u8,
    pub active: bool,
    pub conflicts: u32,
    pub controllers: u32,
}

/// Decoded PERF_CF policy table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfPolicyTable {
    pub offset: usize,
    pub header_size: usize,
    pub entries: Vec<PerfCfPolicyEntry>,
}

/// Combined PERF_CF controller and policy tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfTables {
    pub controllers: PerfCfControllerTable,
    pub policies: PerfCfPolicyTable,
}

/// One entry in an LPWR feature table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LpwrEntry {
    pub index: usize,
    pub offset: usize,
    pub value: u32,
}

/// Decoded LPWR feature table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LpwrTable {
    pub name: String,
    pub offset: usize,
    pub header_size: usize,
    pub entry_size: usize,
    pub format: String,
    pub object_id: u32,
    pub entries: Vec<LpwrEntry>,
}

/// One row from the 20-row power policy table (P+0x2C, object 0x13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerRow {
    pub row: usize,
    #[serde(rename = "type")]
    pub row_type: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
}

/// Decoded output OCP policy (rows 13 NVVDD and 14 MSVDD).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputOcpPolicy {
    pub row: usize,
    #[serde(rename = "type")]
    pub row_type: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub logical_rail_id: String,
    pub vbios_row_index: usize,
    pub monitor_index: u8,
    pub unit_discriminator_raw: u32,
    pub immutable_row_sha256: String,
    pub association_recognized: bool,
    pub association_basis: Option<String>,
    pub rail_absent: bool,
    pub rm_policy_type: Option<u32>,
    pub api_policy_type: Option<u32>,
    pub monitor_class: Option<u32>,
    pub power_monitor_rail_id: Option<u32>,
    pub units: String,
    pub maximum_offset: usize,
}

/// Runtime power limit slot byte (policy header byte 22) on notebook power layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeLimitSlot {
    pub offset: usize,
    pub row: u8,
    pub state: u8,
}

/// Notebook base TGP candidate at row 2 +73 (u32 mW).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotebookBaseTgp {
    pub row: usize,
    pub offset: usize,
    pub value_raw: u32,
    pub rated_raw: u32,
    pub maximum_raw: u32,
}

/// Decoded row 9 board input-current policy and row 7 linked limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputCurrentPolicy {
    pub row: usize,
    #[serde(rename = "type")]
    pub row_type: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub vbios_row_index: usize,
    pub monitor_index: u8,
    pub unit_discriminator_raw: u8,
    pub immutable_row_sha256: String,
    pub association_recognized: bool,
    pub rm_policy_type: Option<u32>,
    pub api_policy_type: Option<u32>,
    pub monitor_class: Option<u32>,
    pub units: String,
    pub default_offset: usize,
    pub maximum_offset: usize,
    pub linked_limit_recognized: bool,
    pub linked_limit_row_sha256: String,
    pub linked_limit_offset: usize,
    pub linked_limit_raw: Option<u32>,
}

/// Decoded PCIe-slot power policy (row 19 on SFF, row 18 on 5060 Ti).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotPowerPolicy {
    pub row: usize,
    #[serde(rename = "type")]
    pub row_type: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub vbios_row_index: usize,
    pub monitor_index: u8,
    pub immutable_row_sha256: String,
    pub association_recognized: bool,
    pub units: String,
    pub default_offset: usize,
    pub maximum_offset: usize,
}

/// Decoded auxiliary power connector input row (type 2, mW).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorPowerPolicy {
    pub row: usize,
    #[serde(rename = "type")]
    pub row_type: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub vbios_row_index: usize,
    pub monitor_index: u8,
    pub channel_rail: u8,
    pub immutable_row_sha256: String,
    pub units: String,
    pub default_offset: usize,
    pub maximum_offset: usize,
}

/// Target field selector within a power override profile entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PowerProfileField {
    Maximum,
    Default,
}

impl PowerProfileField {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Maximum => "maximum",
            Self::Default => "default",
        }
    }
}

impl fmt::Display for PowerProfileField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One entry of a power override profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerProfileEntry {
    pub policy: usize,
    pub field: PowerProfileField,
    pub value_raw: u32,
    pub value_offset: usize,
}

/// One enabled override profile from P+0xF4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerProfile {
    pub index: usize,
    pub offset: usize,
    pub entries: Vec<PowerProfileEntry>,
}

/// Override profile reached by the top selection level when no profile matches the base table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedTopProfile {
    pub index: usize,
    pub offset: usize,
    pub entries: Vec<PowerProfileEntry>,
    pub values: BTreeMap<(usize, PowerProfileField), u32>,
    pub selection_power_raw: u32,
    pub selection_code: u8,
}

/// One per-channel fan row combining the five fan tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanChannelRow {
    pub index: usize,
    pub offset: usize,
    pub enable: u8,
    pub active: bool,
    pub pwm_frequency_hz: u32,
    pub pwm_frequency_offset: usize,
    pub level_minimum: u8,
    pub level_maximum: u8,
    pub rpm_minimum: u16,
    pub rpm_maximum: u16,
    pub curve_levels: [u8; 3],
    pub curve_points: [(u16, u16); 3],
    pub policy_offset: usize,
    pub policy_enable: u8,
    pub mapping_offset: usize,
    pub mapping_enable: u8,
    pub mapping_row: u8,
    pub control_offset: usize,
    pub control_enable: u8,
    pub speed_offset: usize,
    pub speed_enable: u8,
    pub speed_rpm: u16,
    pub flag_offset: usize,
    pub flag_byte: u8,
    pub stored: bool,
}

/// Enabled extra fan policy curve past the four channel rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraFanCurve {
    pub index: usize,
    pub policy_offset: usize,
    pub flag_offset: usize,
    pub flag_byte: u8,
    pub curve_levels: [u8; 3],
    pub curve_points: [(u16, u16); 3],
}

/// Combined per-channel fan cooler tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanCoolers {
    pub offset: usize,
    pub policy_offset: usize,
    pub mapping_offset: usize,
    pub control_offset: usize,
    pub speed_offset: usize,
    pub channels: Vec<usize>,
    pub rows: Vec<FanChannelRow>,
    pub extra_curves: Vec<ExtraFanCurve>,
}

/// Summary of an installed runtime voltage-offset hook attached to a rail selector word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledHook {
    pub word: usize,
    pub hook: usize,
    pub variable: u8,
    pub target: usize,
    pub hook_offset: usize,
    pub variable_offset: usize,
}

/// Decoded rail voltage equation descriptor from `rail_equations()`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailEquation {
    pub logical_rail_id: String,
    pub rail_index: usize,
    pub rail_entry: usize,
    pub role: String,
    pub selector_offset: usize,
    pub selector_width_bits: u8,
    pub selector_raw: usize,
    pub absent: bool,
    pub boot_voltage_uv: u32,
    pub equation_offset: Option<usize>,
    pub maximum_offset: Option<usize>,
    pub equation_size: usize,
    pub output_minimum_uv: Option<f64>,
    pub output_maximum_uv: Option<f64>,
    pub layout_recognized: bool,
    pub runtime_hook: Option<InstalledHook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub equation_type: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_unit_code: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_flags: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editable_ceiling: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

/// Clamp state of a VMIN min/max or compare tree root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VminTreeState {
    Stock,
    Pinned,
}

impl VminTreeState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stock => "stock",
            Self::Pinned => "pinned",
        }
    }
}

/// Root equation kind of a VMIN tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VminTreeKind {
    MinMax,
    Compare,
}

impl VminTreeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MinMax => "min-max",
            Self::Compare => "compare",
        }
    }
}

/// Decoded clamp state and metadata of a VMIN tree root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VminTree {
    pub state: VminTreeState,
    pub kind: VminTreeKind,
    pub pinned_uv: Option<f64>,
    pub nodes: usize,
    pub stock_clamp: [u8; 8],
}

/// Evaluated VMIN equation record per rail (row +0x13).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailVmin {
    pub logical_rail_id: String,
    pub rail_index: usize,
    pub rail_entry: usize,
    pub selector_offset: usize,
    pub selector_raw: usize,
    pub equation_offset: Option<usize>,
    pub equation_size: usize,
    pub equation_type: Option<u8>,
    pub value_uv: Option<f64>,
    pub pinned: bool,
    pub rel_lowest_uv: Option<f64>,
    pub added_uv: (f64, f64),
    pub runtime_hook: Option<InstalledHook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree: Option<VminTree>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

/// Location where a flat follow-OV NVVDD value lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowOvEquation {
    pub index: usize,
    pub offset: usize,
    pub value_uv: f64,
    pub dedicated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot_offset: Option<usize>,
}

/// Overall state of runtime voltage-offset hooks in a GB20x image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeHooksState {
    Off,
    On,
    Partial,
}

impl RuntimeHooksState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Partial => "partial",
        }
    }
}

impl fmt::Display for RuntimeHooksState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Per-selector slot descriptor inside [`RuntimeHooksReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeHookSlot {
    pub rail: String,
    pub role: String,
    pub selector_offset: usize,
    pub word: usize,
    pub hooked: bool,
    pub hook: Option<usize>,
    pub variable: Option<u8>,
    pub target: usize,
    pub hook_offset: Option<usize>,
    pub variable_offset: Option<usize>,
}

/// Newly allocated variable and equation indices when installing hooks from `"off"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeHooksNew {
    pub variables: Vec<usize>,
    pub equations: Vec<usize>,
}

/// Full runtime voltage-offset hooks inspection and transition report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeHooksReport {
    pub state: RuntimeHooksState,
    pub slots: Vec<RuntimeHookSlot>,
    pub reference: Option<usize>,
    pub diagnostic: Option<String>,
    pub blocked: Option<String>,
    pub words: BTreeMap<u8, Vec<usize>>,
    pub writes: BTreeMap<u8, Vec<(usize, Vec<u8>)>>,
    pub dirty: Vec<String>,
    pub layout: bool,
    pub unused_tail: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<RuntimeHooksNew>,
}

/// Decoded REL voltage equation limit per rail from `rail_limits()`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailLimit {
    pub rail_index: usize,
    pub rail_name_inferred: String,
    pub rail_entry: usize,
    pub rel_index_offset: usize,
    pub rel_equation_index_inferred: usize,
    pub equation_offset: usize,
    pub equation_type: u8,
    pub output_minimum_uv: f64,
    pub output_maximum_uv: f64,
    pub maximum_offset: usize,
}
