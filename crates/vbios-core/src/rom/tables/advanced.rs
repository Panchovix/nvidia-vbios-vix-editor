//! Thermal policy (`P+0x50`), factory clocks (`P+0x98`), PERF_CF (`P+0xA8`/`0xAC`), and LPWR tables.

use crate::errors::{FormatError, FormatResult};
use crate::rom::structure::{read_i16, read_i32, read_u32, read_u8};
use crate::rom::tables::constants::{
    factory_clock_headers, lpwr_table_spec, thermal_policy_layout, FACTORY_CLOCK_ENTRY,
    LEGACY_PERF_CF_CONTROLLERS_ENTRY_SIZES, LEGACY_PERF_CF_CONTROLLERS_HEADER, LEGACY_PERF_CF_CONTROLLERS_VERSION,
    LEGACY_PERF_CF_POLICIES, THERMAL_MAX_TEMP_BYTE, THERMAL_ROLE_BYTES,
};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};

/// One entry of the thermal policy table (`P+0x50`, v0x10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalPolicyEntry {
    pub index: usize,
    pub offset: usize,
    pub policy_class: u8,
    pub byte1: u8,
    pub temperature_offset: usize,
    pub temperatures_raw: [i16; 3],
}

/// Parsed thermal policy table (`P+0x50`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThermalPolicies {
    pub offset: usize,
    pub header_size: usize,
    pub size: usize,
    pub entries: Vec<ThermalPolicyEntry>,
    pub max_temp_index: u8,
    pub role_indices: [u8; 4],
}

/// Signed kHz offset entry from array A of the factory clock record (`P+0x98`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryClockOffset {
    pub index: usize,
    pub offset: usize,
    pub flag: u8,
    pub value_offset: usize,
    pub khz: i32,
}

/// Unsigned kHz clock entry from array B of the factory clock record (`P+0x98`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryClockValue {
    pub index: usize,
    pub offset: usize,
    pub flag: u8,
    pub value_offset: usize,
    pub khz: u32,
}

/// Parsed factory clock record (`P+0x98`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryClocks {
    pub offset: usize,
    pub size: Option<usize>,
    pub reviewed: bool,
    pub header: Vec<u8>,
    pub offsets: Vec<FactoryClockOffset>,
    pub clocks: Vec<FactoryClockValue>,
}

/// One PERF_CF controller entry (`P+0xA8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfController {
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

/// Parsed PERF_CF controller table (`P+0xA8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfControllersTable {
    pub offset: usize,
    pub header_size: usize,
    pub entry_size: usize,
    pub entries: Vec<PerfCfController>,
}

/// One PERF_CF policy entry (`P+0xAC`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfPolicy {
    pub index: usize,
    pub offset: usize,
    pub flags: u8,
    pub kind: u8,
    pub active: bool,
    pub conflicts: u32,
    pub controllers: u32,
}

/// Parsed PERF_CF policy table (`P+0xAC`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCfPoliciesTable {
    pub offset: usize,
    pub header_size: usize,
    pub entries: Vec<PerfCfPolicy>,
}

/// Combined PERF_CF controller and policy tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfCf {
    pub controllers: PerfCfControllersTable,
    pub policies: PerfCfPoliciesTable,
}

/// One entry of an LPWR feature table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LpwrEntry {
    pub index: usize,
    pub offset: usize,
    pub value: u32,
}

/// Parsed LPWR feature table (`gr_pg`, `ms`, `gr_rg`, or `difr`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LpwrTable {
    pub name: String,
    pub offset: usize,
    pub header_size: usize,
    pub entry_size: usize,
    pub format: String,
    pub object_id: Option<u8>,
    pub entries: Vec<LpwrEntry>,
}

impl TableRom {
    /// Parses the thermal policy table (`P+0x50`, v0x10), or `None` when not referenced.
    pub fn thermal_policies(&self) -> FormatResult<Option<ThermalPolicies>> {
        let Ok(at) = self.pointer('P', 0x50) else {
            return Ok(None);
        };
        let b = &self.blob;
        let version = b[at];
        let header_size = b[at + 1] as usize;
        let entry_size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        let Some((expected_hs, expected_es)) = thermal_policy_layout(self.family) else {
            return Err(FormatError::new("unsupported thermal policy table"));
        };
        if version != 0x10 || header_size != expected_hs || entry_size != expected_es || count == 0 || count > 16 {
            return Err(FormatError::new("unsupported thermal policy table"));
        }
        let size = header_size + entry_size * count;
        self.owner(at, size)?;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let entry = at + header_size + entry_size * i;
            let temperatures_raw = [
                read_i16(b, entry + 2)?,
                read_i16(b, entry + 4)?,
                read_i16(b, entry + 6)?,
            ];
            entries.push(ThermalPolicyEntry {
                index: i,
                offset: entry,
                policy_class: b[entry],
                byte1: b[entry + 1],
                temperature_offset: entry + 2,
                temperatures_raw,
            });
        }
        let role_indices = [
            b[at + THERMAL_ROLE_BYTES[0]],
            b[at + THERMAL_ROLE_BYTES[1]],
            b[at + THERMAL_ROLE_BYTES[2]],
            b[at + THERMAL_ROLE_BYTES[3]],
        ];
        Ok(Some(ThermalPolicies {
            offset: at,
            header_size,
            size,
            entries,
            max_temp_index: b[at + THERMAL_MAX_TEMP_BYTE],
            role_indices,
        }))
    }

    /// Parses the factory clock record (`P+0x98`), or `None` when not referenced.
    pub fn factory_clocks(&self) -> FormatResult<Option<FactoryClocks>> {
        let Ok(at) = self.pointer('P', 0x98) else {
            return Ok(None);
        };
        let b = &self.blob;
        let header_size = b[at + 1] as usize;
        let header = b[at..at + header_size.min(16)].to_vec();
        if !factory_clock_headers(self.family).contains(&header.as_slice()) {
            return Ok(Some(FactoryClocks {
                offset: at,
                size: None,
                reviewed: false,
                header,
                offsets: Vec::new(),
                clocks: Vec::new(),
            }));
        }
        let size = header_size + 4 * FACTORY_CLOCK_ENTRY;
        self.owner(at, size)?;
        let mut offsets = Vec::with_capacity(2);
        for i in 0..2 {
            let entry = at + header_size + FACTORY_CLOCK_ENTRY * i;
            offsets.push(FactoryClockOffset {
                index: i,
                offset: entry,
                flag: b[entry],
                value_offset: entry + 1,
                khz: read_i32(b, entry + 1)?,
            });
        }
        let mut clocks = Vec::with_capacity(2);
        for i in 0..2 {
            let entry = at + header_size + 2 * FACTORY_CLOCK_ENTRY + FACTORY_CLOCK_ENTRY * i;
            clocks.push(FactoryClockValue {
                index: i,
                offset: entry,
                flag: b[entry],
                value_offset: entry + 1,
                khz: read_u32(b, entry + 1)?,
            });
        }
        let reviewed = offsets.iter().all(|e| e.flag <= 1) && clocks.iter().all(|e| e.flag <= 1);
        Ok(Some(FactoryClocks {
            offset: at,
            size: Some(size),
            reviewed,
            header,
            offsets,
            clocks,
        }))
    }

    /// Parses PERF_CF controller (`P+0xA8`) and policy (`P+0xAC`) tables, or `None` when either is absent.
    pub fn perf_cf(&self) -> FormatResult<Option<PerfCf>> {
        let (Ok(controllers_at), Ok(policies_at)) = (self.pointer('P', 0xA8), self.pointer('P', 0xAC)) else {
            return Ok(None);
        };
        let b = &self.blob;
        let version = b[controllers_at];
        let c_hs = b[controllers_at + 1] as usize;
        let c_es = b[controllers_at + 2] as usize;
        let count = b[controllers_at + 3] as usize;
        if version != LEGACY_PERF_CF_CONTROLLERS_VERSION
            || c_hs != LEGACY_PERF_CF_CONTROLLERS_HEADER
            || !LEGACY_PERF_CF_CONTROLLERS_ENTRY_SIZES.contains(&c_es)
            || count < 3
        {
            return Err(FormatError::new("unsupported PERF_CF controller table"));
        }
        self.owner(controllers_at, c_hs + c_es * count)?;
        let mut controllers = Vec::with_capacity(count);
        for i in 0..count {
            let e = controllers_at + c_hs + c_es * i;
            let target = read_u32(b, e + 3)?;
            let jump = read_u32(b, e + 7)?;
            controllers.push(PerfCfController {
                index: i,
                offset: e,
                controller_type: b[e] & 0x0F,
                target_raw: target,
                jump_raw: jump,
                domain: b[e + 19],
                hysteresis_up: b[e + 20],
                hysteresis_down: b[e + 21],
                target_offset: e + 3,
                jump_offset: e + 7,
                hysteresis_up_offset: e + 20,
                hysteresis_down_offset: e + 21,
            });
        }

        let p_version = b[policies_at];
        let p_hs = b[policies_at + 1] as usize;
        let p_es = b[policies_at + 2] as usize;
        let p_count = b[policies_at + 3] as usize;
        if (p_version, p_hs, p_es) != LEGACY_PERF_CF_POLICIES || p_count == 0 || b[policies_at + 4] != 0 {
            return Err(FormatError::new("unsupported PERF_CF policy table"));
        }
        self.owner(policies_at, p_hs + p_es * p_count)?;
        let mut policies = Vec::with_capacity(p_count);
        for i in 0..p_count {
            let e = policies_at + p_hs + p_es * i;
            let conflicts = read_u32(b, e + 2)?;
            let members = read_u32(b, e + 6)?;
            policies.push(PerfCfPolicy {
                index: i,
                offset: e,
                flags: b[e],
                kind: b[e] & 0x0F,
                active: (b[e] & 0x80) != 0,
                conflicts,
                controllers: members,
            });
        }

        Ok(Some(PerfCf {
            controllers: PerfCfControllersTable {
                offset: controllers_at,
                header_size: c_hs,
                entry_size: c_es,
                entries: controllers,
            },
            policies: PerfCfPoliciesTable {
                offset: policies_at,
                header_size: p_hs,
                entries: policies,
            },
        }))
    }

    /// Parses one LPWR feature table (`gr_pg`, `ms`, `gr_rg`, `difr`), or `None` when absent.
    pub fn lpwr_table(&self, name: &str) -> FormatResult<Option<LpwrTable>> {
        let Some(spec) = lpwr_table_spec(name) else {
            return Ok(None);
        };
        let Ok(at) = self.pointer('P', spec.pointer) else {
            return Ok(None);
        };
        let b = &self.blob;
        let version = b[at];
        let hs = b[at + 1] as usize;
        let es = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        if version != 0x10 || hs != spec.header_size || es != spec.entry_size || count == 0 || count > 5 {
            return Err(FormatError::new(format!("unsupported LPWR {name} table")));
        }
        self.owner(at, hs + es * count)?;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let off = at + hs + es * i;
            let value = match spec.format {
                "<I" => read_u32(b, off)?,
                "<B" => read_u8(b, off)? as u32,
                _ => unreachable!(),
            };
            entries.push(LpwrEntry {
                index: i,
                offset: off,
                value,
            });
        }
        Ok(Some(LpwrTable {
            name: name.to_string(),
            offset: at,
            header_size: hs,
            entry_size: es,
            format: spec.format.to_string(),
            object_id: None,
            entries,
        }))
    }
}
