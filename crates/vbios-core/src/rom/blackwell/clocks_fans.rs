//! Clock, thermal, factory clock, PERF_CF, LPWR, and fan decoders for [`super::BlackwellRom`].

use crate::errors::{FormatError, FormatResult};
use crate::rom::blackwell::constants::{
    lpwr_table_spec, FACTORY_CLOCK_HEADER, FAN_POLICY_FLAG_OFFSET, FAN_TABLES, LPWR_TABLES, PERF_CF_CONTROLLERS,
    PERF_CF_POLICIES, THERMAL_POLICY_ENTRY_SIZE, THERMAL_POLICY_HEADER_SIZES, THERMAL_POLICY_VERSION,
};
use crate::rom::blackwell::types::{
    ClockRangeRow, ExtraFanCurve, FactoryClockEntry, FactoryClockOffsetEntry, FactoryClocks, FanChannelRow, FanCoolers,
    LpwrEntry, LpwrTable, PerfCfControllerEntry, PerfCfControllerTable, PerfCfPolicyEntry, PerfCfPolicyTable,
    PerfCfTables, ThermalPolicies, ThermalPolicyEntry,
};
use crate::rom::blackwell::{unpack_i16, unpack_i32, unpack_u16, unpack_u32, BlackwellRom};
use crate::rom::structure::{self, DramPoints, GpcCurveSlot};

impl BlackwellRom {
    /// Decodes the 9-row clock offset range table (C+0x08, version 0x50, object 3).
    pub fn clock_ranges(&self) -> FormatResult<Vec<ClockRangeRow>> {
        let at = self.pointer('C', 8)?;
        if self.object_for(at, 1)?.id != 3 || self.blob[at] != 0x50 {
            return Err(FormatError::new("unsupported clock offset table"));
        }
        let hs = self.blob[at + 1] as usize;
        let entry_size = self.blob[at + 2] as usize;
        let count = self.blob[at + 3] as usize;
        let subcount = self.blob[at + 4] as usize;
        let subsize = self.blob[at + 5] as usize;
        let stride = entry_size + subcount * subsize;
        if (hs, entry_size, count, subcount) != (13, 15, 9, 3) || !matches!(subsize, 1 | 2) {
            return Err(FormatError::new("unsupported clock offset rows"));
        }
        self.object_for(at, hs + stride * count)?;

        let mut ranges = [(0u8, 0u8); 9];
        for (i, slot) in ranges.iter_mut().enumerate() {
            let off = at + hs + stride * i;
            *slot = (self.blob[off + 1], self.blob[off + 2]);
        }
        const LAYOUT_A: [(u8, u8); 9] = [
            (13, 13),
            (17, 17),
            (8, 12),
            (15, 15),
            (14, 14),
            (16, 16),
            (22, 26),
            (0, 7),
            (18, 21),
        ];
        const LAYOUT_B: [(u8, u8); 9] = [
            (12, 12),
            (16, 16),
            (8, 11),
            (14, 14),
            (13, 13),
            (15, 15),
            (21, 25),
            (0, 7),
            (17, 20),
        ];
        if ranges != LAYOUT_A && ranges != LAYOUT_B {
            return Err(FormatError::new("unsupported clock domain index layout"));
        }

        const DESCRIPTORS: [u16; 9] = [0x43, 0x84, 0x182, 0xC5, 0x106, 0x147, 0x8, 0x200, 0x1C1];
        const NAMES: [&str; 5] = ["GPC", "XBAR", "DRAM", "SYS", "VID"];
        let mut rows = Vec::with_capacity(count);
        for i in 0..count {
            let row = at + hs + stride * i;
            let first = self.blob[row + 1];
            let last = self.blob[row + 2];
            let descriptor = unpack_u16(&self.blob, row + 9)?;
            let flagged = if i == 2 { Some(0x1182u16) } else { None };
            if self.blob[row] != 2 || (descriptor != DESCRIPTORS[i] && flagged != Some(descriptor)) {
                return Err(FormatError::new("unsupported clock domain identity descriptor"));
            }
            let lo = unpack_i16(&self.blob, row + 3)?;
            let hi = unpack_i16(&self.blob, row + 5)?;
            let domain = if i < NAMES.len() {
                NAMES[i].to_string()
            } else {
                format!("{first:#x}..{last:#x}")
            };
            rows.push(ClockRangeRow {
                row: i,
                domain,
                minimum_mhz: lo,
                maximum_mhz: hi,
                minimum_offset: row + 3,
                maximum_offset: row + 5,
            });
        }
        Ok(rows)
    }

    /// Decodes the DRAM entries of the clock programming table (C+0x0C, version 0x50, object 4).
    pub fn dram_points(&self) -> FormatResult<DramPoints> {
        let dram_rows: Vec<ClockRangeRow> = self
            .clock_ranges()?
            .into_iter()
            .filter(|r| r.domain == "DRAM")
            .collect();
        if dram_rows.len() != 1 {
            return Err(FormatError::new("no single DRAM clock row"));
        }
        let row = dram_rows[0].minimum_offset - 3;
        let at = self.pointer('C', 0x0C)?;
        if self.object_for(at, 1)?.id != 4 {
            return Err(FormatError::new("clock programming pointer does not address object 4"));
        }
        let result = structure::dram_points(
            &self.blob,
            at,
            self.blob[row + 1] as usize,
            self.blob[row + 2] as usize,
            0x50,
        )?;
        self.object_for(at, result.size)?;
        Ok(result)
    }

    /// Locates the default GPC curve offset slot in the VFE table.
    pub fn gpc_curve(&self) -> FormatResult<GpcCurveSlot> {
        let gpc_rows: Vec<ClockRangeRow> = self.clock_ranges()?.into_iter().filter(|r| r.domain == "GPC").collect();
        if gpc_rows.len() != 1 {
            return Err(FormatError::new("no single GPC clock row"));
        }
        let row = gpc_rows[0].minimum_offset - 3;
        let first = self.blob[row + 1] as usize;
        let last = self.blob[row + 2] as usize;
        let b = &self.blob;
        let at = self.pointer('C', 0x0C)?;
        if self.object_for(at, 1)?.id != 4 {
            return Err(FormatError::new("clock programming pointer does not address object 4"));
        }
        let hs = b[at + 1] as usize;
        let size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        let c1 = b[at + 4] as usize;
        let s1 = b[at + 5] as usize;
        let c2 = b[at + 6] as usize;
        let s2 = b[at + 7] as usize;
        let stride = size + c1 * s1 + c2 * s2;
        if b[at] != 0x50 || hs != 8 || size < 5 || first != last || first >= count {
            return Err(FormatError::new("unreviewed GPC clock programming entry"));
        }
        self.object_for(at, hs + stride * count)?;
        let root = unpack_u16(b, at + hs + stride * first + 3)? as usize;
        for i in 0..count {
            if i != first
                && (b[at + hs + stride * i] & 0x0F) == 1
                && unpack_u16(b, at + hs + stride * i + 3)? as usize == root
            {
                return Err(FormatError::new("another clock programming entry names the GPC root"));
            }
        }
        let vfe = self.pointer('P', 0x20)?;
        if b[vfe..vfe + 5] != [0x30, 14, 29, 255, 25] || self.object_for(vfe, 1)?.id != 0x14 {
            return Err(FormatError::new("unvalidated Blackwell VFE output layout"));
        }
        let base = vfe + b[vfe + 1] as usize + b[vfe + 2] as usize * b[vfe + 3] as usize;
        let vcount = (b[vfe + 5] as usize) | ((b[vfe + 10] as usize) << 8);
        self.object_for(vfe, base + 25 * vcount - vfe)?;
        structure::gpc_curve_slot(b, base, 25, 2, vcount, root)
    }

    /// Decodes the thermal policy table (P+0x50, object 0x1B), or `None` when not referenced.
    pub fn thermal_policies(&self) -> FormatResult<Option<ThermalPolicies>> {
        let Ok(at) = self.pointer('P', 0x50) else {
            return Ok(None);
        };
        let b = &self.blob;
        let version = b[at];
        let header_size = b[at + 1] as usize;
        let entry_size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        if version != THERMAL_POLICY_VERSION
            || !THERMAL_POLICY_HEADER_SIZES.contains(&header_size)
            || entry_size != THERMAL_POLICY_ENTRY_SIZE
            || count == 0
        {
            return Err(FormatError::new("unsupported thermal policy table"));
        }
        if self.object_for(at, header_size + entry_size * count)?.id != 0x1B {
            return Err(FormatError::new("thermal policy table does not address object 0x1b"));
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let entry = at + header_size + entry_size * i;
            let t0 = unpack_i16(b, entry + 2)?;
            let t1 = unpack_i16(b, entry + 4)?;
            let t2 = unpack_i16(b, entry + 6)?;
            entries.push(ThermalPolicyEntry {
                index: i,
                offset: entry,
                policy_class: b[entry],
                byte1: b[entry + 1],
                temperature_offset: entry + 2,
                temperatures_raw: [t0, t1, t2],
            });
        }
        Ok(Some(ThermalPolicies {
            offset: at,
            header_size,
            entries,
        }))
    }

    /// Decodes the factory clock record (P+0x98, object 0x26), or `None` when not referenced.
    pub fn factory_clocks(&self) -> FormatResult<Option<FactoryClocks>> {
        let Ok(at) = self.pointer('P', 0x98) else {
            return Ok(None);
        };
        let b = &self.blob;
        let mut header = [0u8; 7];
        header.copy_from_slice(&b[at..at + 7]);
        let check_len = if header == FACTORY_CLOCK_HEADER { 27 } else { 7 };
        if self.object_for(at, check_len)?.id != 0x26 {
            return Err(FormatError::new("factory clock record does not address object 0x26"));
        }
        if header != FACTORY_CLOCK_HEADER {
            return Ok(Some(FactoryClocks {
                offset: at,
                size: None,
                reviewed: false,
                header,
                offsets: Vec::new(),
                clocks: Vec::new(),
            }));
        }
        let mut offsets = Vec::with_capacity(2);
        for i in 0..2 {
            let entry_off = at + 7 + 5 * i;
            offsets.push(FactoryClockOffsetEntry {
                index: i,
                offset: entry_off,
                flag: b[entry_off],
                value_offset: entry_off + 1,
                khz: unpack_i32(b, entry_off + 1)?,
            });
        }
        let mut clocks = Vec::with_capacity(2);
        for i in 0..2 {
            let entry_off = at + 17 + 5 * i;
            clocks.push(FactoryClockEntry {
                index: i,
                offset: entry_off,
                flag: b[entry_off],
                value_offset: entry_off + 1,
                khz: unpack_u32(b, entry_off + 1)?,
            });
        }
        let reviewed =
            offsets.iter().all(|e| matches!(e.flag, 0 | 1)) && clocks.iter().all(|e| matches!(e.flag, 0 | 1));
        Ok(Some(FactoryClocks {
            offset: at,
            size: Some(27),
            reviewed,
            header,
            offsets,
            clocks,
        }))
    }

    /// Decodes the PERF_CF controller (P+0xA8, object 0x60) and policy (P+0xAC, object 0x61) tables,
    /// or `None` when either table is not referenced.
    pub fn perf_cf(&self) -> FormatResult<Option<PerfCfTables>> {
        let (Ok(controllers_at), Ok(policies_at)) = (self.pointer('P', 0xA8), self.pointer('P', 0xAC)) else {
            return Ok(None);
        };
        let b = &self.blob;
        let version = b[controllers_at];
        let header_size = b[controllers_at + 1] as usize;
        let entry_size = b[controllers_at + 2] as usize;
        let count = b[controllers_at + 3] as usize;
        if version != PERF_CF_CONTROLLERS.version
            || !PERF_CF_CONTROLLERS.header_sizes.contains(&header_size)
            || entry_size != PERF_CF_CONTROLLERS.entry_size
            || count < 3
        {
            return Err(FormatError::new("unsupported PERF_CF controller table"));
        }
        if self.object_for(controllers_at, header_size + entry_size * count)?.id != PERF_CF_CONTROLLERS.owner {
            return Err(FormatError::new(
                "PERF_CF controller table does not address object 0x60",
            ));
        }
        let mut controllers = Vec::with_capacity(count);
        for i in 0..count {
            let e = controllers_at + header_size + entry_size * i;
            let target = unpack_u32(b, e + 3)?;
            let jump = unpack_u32(b, e + 7)?;
            controllers.push(PerfCfControllerEntry {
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
        let p_header = b[policies_at + 1] as usize;
        let p_entry = b[policies_at + 2] as usize;
        let p_count = b[policies_at + 3] as usize;
        if (p_version, p_header, p_entry)
            != (
                PERF_CF_POLICIES.version,
                PERF_CF_POLICIES.header_size,
                PERF_CF_POLICIES.entry_size,
            )
            || p_count == 0
            || b[policies_at + 4] != 0
        {
            return Err(FormatError::new("unsupported PERF_CF policy table"));
        }
        if self.object_for(policies_at, p_header + p_entry * p_count)?.id != PERF_CF_POLICIES.owner {
            return Err(FormatError::new("PERF_CF policy table does not address object 0x61"));
        }
        let mut policies = Vec::with_capacity(p_count);
        for i in 0..p_count {
            let e = policies_at + p_header + p_entry * i;
            let conflicts = unpack_u32(b, e + 2)?;
            let members = unpack_u32(b, e + 6)?;
            policies.push(PerfCfPolicyEntry {
                index: i,
                offset: e,
                flags: b[e],
                kind: b[e] & 0x0F,
                active: (b[e] & 0x80) != 0,
                conflicts,
                controllers: members,
            });
        }

        Ok(Some(PerfCfTables {
            controllers: PerfCfControllerTable {
                offset: controllers_at,
                header_size,
                entries: controllers,
            },
            policies: PerfCfPolicyTable {
                offset: policies_at,
                header_size: p_header,
                entries: policies,
            },
        }))
    }

    /// Decodes one LPWR feature table listed in [`LPWR_TABLES`], or `None` when not referenced.
    pub fn lpwr_table(&self, name: &str) -> FormatResult<Option<LpwrTable>> {
        let Some(spec) = lpwr_table_spec(name) else {
            return Err(FormatError::new(format!("unknown LPWR table {name:?}")));
        };
        let Ok(at) = self.pointer('P', spec.pointer) else {
            return Ok(None);
        };
        let b = &self.blob;
        let version = b[at];
        let hs = b[at + 1] as usize;
        let es = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        if (version, hs, es) != (0x10, spec.header_size, spec.entry_size) || count == 0 {
            return Err(FormatError::new(format!("unsupported LPWR {name} table")));
        }
        if self.object_for(at, hs + es * count)?.id != spec.owner {
            return Err(FormatError::new(format!(
                "LPWR {name} table does not address object {:#x}",
                spec.owner
            )));
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let entry_off = at + hs + es * i;
            let value = match spec.format {
                "<B" => b[entry_off] as u32,
                "<H" => unpack_u16(b, entry_off)? as u32,
                "<I" => unpack_u32(b, entry_off)?,
                other => return Err(FormatError::new(format!("unsupported LPWR format {other}"))),
            };
            entries.push(LpwrEntry {
                index: i,
                offset: entry_off,
                value,
            });
        }
        Ok(Some(LpwrTable {
            name: name.to_string(),
            offset: at,
            header_size: hs,
            entry_size: es,
            format: spec.format.to_string(),
            object_id: spec.owner,
            entries,
        }))
    }

    /// Returns `(start, size)` of every byte range addressed by the five fan table pointers.
    pub fn fan_regions(&self) -> Vec<(usize, usize)> {
        let mut regions = Vec::new();
        for spec in &FAN_TABLES {
            let Ok(at) = self.pointer('P', spec.pointer) else {
                continue;
            };
            let len = (spec.header_size + spec.entry_size * spec.entries).min(self.blob.len() - at);
            regions.push((at, len));
        }
        regions
    }

    /// Decodes fan channels across the five per-channel fan tables, or `None` when no GPU fan exists.
    pub fn fan_coolers(&self) -> FormatResult<Option<FanCoolers>> {
        let b = &self.blob;
        let Ok(at) = self.pointer('P', 0x58) else {
            return Ok(None);
        };
        let mut starts = [0usize; 5];
        for (idx, spec) in FAN_TABLES.iter().enumerate() {
            let start = if idx == 0 { at } else { self.pointer('P', spec.pointer)? };
            if b[start..start + 4] != spec.header {
                return Err(FormatError::new(format!("unsupported fan {} table", spec.name)));
            }
            if self
                .object_for(start, spec.header_size + spec.entry_size * spec.entries)?
                .id
                != spec.owner
            {
                return Err(FormatError::new(format!(
                    "fan {} table does not address object {:#x}",
                    spec.name, spec.owner
                )));
            }
            starts[idx] = start;
        }

        let entry_at = |table_idx: usize, i: usize| -> usize {
            let spec = &FAN_TABLES[table_idx];
            starts[table_idx] + spec.header_size + spec.entry_size * i
        };

        let header = [b[at + 4], b[at + 5], b[at + 6], b[at + 7]];
        if header == [0xFF; 4] && !(0..5).any(|t| (0..4).any(|i| b[entry_at(t, i)] != 0)) {
            return Ok(None);
        }
        let end = header.iter().position(|&x| x == 0xFF).unwrap_or(4);
        let listed: Vec<usize> = header[..end].iter().map(|&x| x as usize).collect();
        if header[end..].iter().any(|&x| x != 0xFF)
            || listed.is_empty()
            || listed.iter().enumerate().any(|(idx, &v)| v != idx)
        {
            return Err(FormatError::new("unrecognized fan channel list"));
        }

        let mut rows = Vec::with_capacity(4);
        for i in 0..4 {
            let row = entry_at(0, i);
            let pol = entry_at(1, i);
            let mapped = entry_at(2, i);
            let control = entry_at(3, i);
            let speed = entry_at(4, i);
            let curve = structure::fan_curve(b, pol)?;
            let pwm_frequency_hz = u32::from_le_bytes([b[row + 11], b[row + 12], b[row + 13], 0]);
            let stored = b[pol + 1] == 1
                && b[mapped + 1] as usize == i
                && b[control + 2] as usize == i
                && b[control + 5] == (0x30 | (1u8 << i))
                && b[speed + 1] as usize == i;
            rows.push(FanChannelRow {
                index: i,
                offset: row,
                enable: b[row],
                active: listed.contains(&i),
                pwm_frequency_hz,
                pwm_frequency_offset: row + 11,
                level_minimum: b[row + 2],
                level_maximum: b[row + 3],
                rpm_minimum: unpack_u16(b, row + 14)?,
                rpm_maximum: unpack_u16(b, row + 16)?,
                curve_levels: curve.curve_levels,
                curve_points: curve.curve_points,
                policy_offset: pol,
                policy_enable: b[pol],
                mapping_offset: mapped,
                mapping_enable: b[mapped],
                mapping_row: b[mapped + 1],
                control_offset: control,
                control_enable: b[control],
                speed_offset: speed,
                speed_enable: b[speed],
                speed_rpm: unpack_u16(b, speed + 2)?,
                flag_offset: pol + FAN_POLICY_FLAG_OFFSET,
                flag_byte: b[pol + FAN_POLICY_FLAG_OFFSET],
                stored,
            });
        }

        let enabled: Vec<usize> = rows.iter().filter(|r| r.enable != 0).map(|r| r.index).collect();
        if enabled != listed {
            return Err(FormatError::new("fan channel list disagrees with the enabled rows"));
        }
        for r in &rows {
            if (r.policy_enable != 0) != r.active
                || (r.mapping_enable != 0) != r.active
                || (r.control_enable != 0) != r.active
                || (r.speed_enable != 0) != r.active
            {
                return Err(FormatError::new("fan channel enables disagree across the fan tables"));
            }
            if r.active && !r.stored {
                return Err(FormatError::new(
                    "an active fan channel is not stored in every fan table",
                ));
            }
        }

        let policies = b[entry_at(1, 0) - 1] as usize;
        let mut extra_curves = Vec::new();
        for k in rows.len()..policies {
            let pol = entry_at(1, k);
            if b[pol] != 0 {
                let curve = structure::fan_curve(b, pol)?;
                extra_curves.push(ExtraFanCurve {
                    index: k,
                    policy_offset: pol,
                    flag_offset: pol + FAN_POLICY_FLAG_OFFSET,
                    flag_byte: b[pol + FAN_POLICY_FLAG_OFFSET],
                    curve_levels: curve.curve_levels,
                    curve_points: curve.curve_points,
                });
            }
        }

        Ok(Some(FanCoolers {
            offset: at,
            policy_offset: starts[1],
            mapping_offset: starts[2],
            control_offset: starts[3],
            speed_offset: starts[4],
            channels: listed,
            rows,
            extra_curves,
        }))
    }

    /// Reference to all reviewed LPWR table specs.
    pub fn lpwr_table_names() -> [&'static str; 8] {
        [
            LPWR_TABLES[0].name,
            LPWR_TABLES[1].name,
            LPWR_TABLES[2].name,
            LPWR_TABLES[3].name,
            LPWR_TABLES[4].name,
            LPWR_TABLES[5].name,
            LPWR_TABLES[6].name,
            LPWR_TABLES[7].name,
        ]
    }
}
