//! Fan cooler, policy, mapping, control, and speed tables for Ada, Ampere, and Turing.

use crate::errors::{FormatError, FormatResult};
use crate::families::Family;
use crate::rom::structure::{fan_curve, read_u16, read_u32};
use crate::rom::tables::constants::{
    ADA_FAN_CHANNELS, ADA_FAN_TABLES, TURING_CURVE_SHIFT, TURING_FAN_TABLES, TURING_POLICY_BYTES,
};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};

/// One per-channel fan row across cooler, policy, mapping, control, and speed tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanCoolerRow {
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
    pub control_offset: Option<usize>,
    pub control_enable: u8,
    pub speed_offset: Option<usize>,
    pub speed_enable: u8,
    pub speed_rpm: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_copy_of: Option<usize>,
    pub policy_copy_offsets: Vec<usize>,
    pub stored: bool,
}

/// Enabled fan policy entry outside the active cooler channels (low extra curve or entries `2..count`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtraFanCurve {
    pub index: usize,
    pub policy_offset: usize,
    pub curve_levels: [u8; 3],
    pub curve_points: [(u16, u16); 3],
}

/// Parsed fan cooler tables and channel descriptors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanCoolers {
    pub offset: usize,
    pub policy_offset: usize,
    pub mapping_offset: usize,
    pub control_offset: Option<usize>,
    pub speed_offset: Option<usize>,
    pub channels: Vec<usize>,
    pub rows: Vec<FanCoolerRow>,
    pub extra_curves: Vec<ExtraFanCurve>,
}

impl TableRom {
    /// Returns `(start, size)` of every Ada/Ampere/Turing fan table in every image chain.
    pub fn fan_regions(&self) -> Vec<(usize, usize)> {
        let mut regions = Vec::new();
        let tables = if self.family == Family::Turing {
            TURING_FAN_TABLES.as_slice()
        } else {
            ADA_FAN_TABLES.as_slice()
        };
        for spec in tables {
            let Ok(at) = self.pointer('P', spec.pointer) else {
                continue;
            };
            let relative = at - self.data.legacy.start;
            let total = spec.header_size + spec.entry_size * spec.entries;
            for chain in &self.data.chains {
                let start = chain[0].start + relative;
                regions.push((start, total.min(self.blob.len().saturating_sub(start))));
            }
        }
        regions
    }

    /// Parses fan channels across the per-channel fan tables, or `None` when no GPU-driven fan exists.
    pub fn fan_coolers(&self) -> FormatResult<Option<FanCoolers>> {
        if self.family == Family::Turing {
            return self.turing_fan_coolers();
        }
        let b = &self.blob;
        let Ok(at) = self.pointer('P', 0x58) else {
            return Ok(None);
        };
        let mut starts = [0usize; 5];
        for (idx, spec) in ADA_FAN_TABLES.iter().enumerate() {
            let start = if spec.name == "cooler" {
                at
            } else {
                self.pointer('P', spec.pointer)?
            };
            if b[start..start + 4] != spec.header {
                return Err(FormatError::new(format!("unsupported fan {} table", spec.name)));
            }
            self.owner(start, spec.header_size + spec.entry_size * spec.entries)?;
            starts[idx] = start;
        }

        let entry_at = |table_idx: usize, i: usize| -> usize {
            let spec = &ADA_FAN_TABLES[table_idx];
            starts[table_idx] + spec.header_size + spec.entry_size * i
        };

        let n = ADA_FAN_CHANNELS;
        let header = [b[at + 4], b[at + 5]];
        let all_disabled = (0..5).all(|t| (0..n).all(|i| b[entry_at(t, i)] == 0));
        if header == [0xFF, 0xFF] && all_disabled {
            return Ok(None);
        }
        let end = header.iter().position(|&x| x == 0xFF).unwrap_or(n);
        let listed: Vec<usize> = header[..end].iter().map(|&x| x as usize).collect();
        let expected_listed: Vec<usize> = (0..listed.len()).collect();
        if header[end..].iter().any(|&x| x != 0xFF) || listed != expected_listed || listed.is_empty() {
            return Err(FormatError::new("unrecognized fan channel list"));
        }

        let first_policy = entry_at(1, 0);
        let first_control = entry_at(3, 0);
        let speed_used = self.family != Family::Ampere || (0..n).any(|i| b[entry_at(4, i)] != 0);

        let mut masks = Vec::new();
        for k in 0..n {
            let ctrl = entry_at(3, k);
            if b[ctrl] != 0 {
                masks.push(read_u32(b, ctrl + 5)?);
                masks.push(read_u32(b, ctrl + 9)?);
            }
        }
        let low: Vec<usize> = (0..n)
            .filter(|&k| {
                !listed.contains(&k)
                    && b[entry_at(1, k)] != 0
                    && !masks.is_empty()
                    && masks.iter().step_by(2).all(|&m| ((m >> k) & 1) != 0)
                    && b[entry_at(0, k)] == 0
                    && b[entry_at(2, k)] == 0
                    && b[entry_at(3, k)] == 0
                    && b[entry_at(4, k)] == 0
            })
            .collect();
        let low_bits: u8 = low.iter().map(|&k| 1u8 << k).sum();

        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let row = entry_at(0, i);
            let pol = entry_at(1, i);
            let mapped = entry_at(2, i);
            let control = entry_at(3, i);
            let speed = entry_at(4, i);
            let curve = fan_curve(b, pol)?;
            let pwm_frequency_hz = u32::from_le_bytes([b[row + 11], b[row + 12], b[row + 13], 0]);
            let stored = b[pol + 1] == b[first_policy + 1]
                && b[mapped + 1] == i as u8
                && b[control + 2] == i as u8
                && b[control + 5] == ((b[first_control + 5] & 0xFC) | (1u8 << i) | low_bits)
                && (b[speed + 1] == i as u8 || !speed_used);
            rows.push(FanCoolerRow {
                index: i,
                offset: row,
                enable: b[row],
                active: listed.contains(&i),
                pwm_frequency_hz,
                pwm_frequency_offset: row + 11,
                level_minimum: b[row + 2],
                level_maximum: b[row + 3],
                rpm_minimum: read_u16(b, row + 14)?,
                rpm_maximum: read_u16(b, row + 16)?,
                curve_levels: curve.curve_levels,
                curve_points: curve.curve_points,
                policy_offset: pol,
                policy_enable: b[pol],
                mapping_offset: mapped,
                mapping_enable: b[mapped],
                mapping_row: b[mapped + 1],
                control_offset: Some(control),
                control_enable: b[control],
                speed_offset: Some(speed),
                speed_enable: b[speed],
                speed_rpm: read_u16(b, speed + 2)?,
                policy_copy_of: None,
                policy_copy_offsets: Vec::new(),
                stored,
            });
        }

        let enabled_rows: Vec<usize> = rows.iter().filter(|r| r.enable != 0).map(|r| r.index).collect();
        if enabled_rows != listed {
            return Err(FormatError::new("fan channel list disagrees with the enabled rows"));
        }

        let pol_size = ADA_FAN_TABLES[1].entry_size;
        for idx in 0..rows.len() {
            if low.contains(&idx) {
                continue;
            }
            let active = rows[idx].active;
            let pol_en = rows[idx].policy_enable != 0;
            let map_en = rows[idx].mapping_enable != 0;
            let ctrl_en = rows[idx].control_enable != 0;
            let spd_en = rows[idx].speed_enable != 0;
            let disagrees =
                pol_en != active || map_en != active || ctrl_en != active || (speed_used && spd_en != active);
            if disagrees {
                let row_pol = &b[rows[idx].policy_offset..rows[idx].policy_offset + pol_size];
                let source_idx = rows
                    .iter()
                    .position(|s| s.active && &b[s.policy_offset..s.policy_offset + pol_size] == row_pol);
                let other_enables = map_en || ctrl_en || (speed_used && spd_en);
                if active || source_idx.is_none() || other_enables || masks.iter().any(|&m| ((m >> idx) & 1) != 0) {
                    return Err(FormatError::new("fan channel enables disagree across the fan tables"));
                }
                let src = source_idx.unwrap();
                let copy_off = rows[idx].policy_offset;
                rows[idx].policy_copy_of = Some(rows[src].index);
                rows[src].policy_copy_offsets.push(copy_off);
            }
            if rows[idx].active && !rows[idx].stored {
                return Err(FormatError::new(
                    "an active fan channel is not stored in every fan table",
                ));
            }
        }

        let policies = b[first_policy - 1] as usize;
        let mut extra_curves = Vec::new();
        for k in low.into_iter().chain(n..policies) {
            let pol = entry_at(1, k);
            if b[pol] != 0 {
                let curve = fan_curve(b, pol)?;
                extra_curves.push(ExtraFanCurve {
                    index: k,
                    policy_offset: pol,
                    curve_levels: curve.curve_levels,
                    curve_points: curve.curve_points,
                });
            }
        }

        Ok(Some(FanCoolers {
            offset: at,
            policy_offset: starts[1],
            mapping_offset: starts[2],
            control_offset: Some(starts[3]),
            speed_offset: Some(starts[4]),
            channels: listed,
            rows,
            extra_curves,
        }))
    }

    fn turing_fan_coolers(&self) -> FormatResult<Option<FanCoolers>> {
        let b = &self.blob;
        let Ok(at) = self.pointer('P', 0x58) else {
            return Ok(None);
        };
        let mut starts = [0usize; 3];
        for (idx, spec) in TURING_FAN_TABLES.iter().enumerate() {
            let start = if spec.name == "cooler" {
                at
            } else {
                self.pointer('P', spec.pointer)?
            };
            if b[start..start + 4] != spec.header {
                return Err(FormatError::new(format!("unsupported fan {} table", spec.name)));
            }
            self.owner(start, spec.header_size + spec.entry_size * spec.entries)?;
            starts[idx] = start;
        }

        let entry_at = |table_idx: usize, i: usize| -> usize {
            let spec = &TURING_FAN_TABLES[table_idx];
            starts[table_idx] + spec.header_size + spec.entry_size * i
        };

        let n = ADA_FAN_CHANNELS;
        let header = [b[at + 4], b[at + 5]];
        let policy_list = [b[starts[1] + 4], b[starts[1] + 5]];
        let all_disabled = (0..3).all(|t| (0..n).all(|i| b[entry_at(t, i)] == 0));
        if header == [0xFF, 0xFF] && policy_list == [0xFF, 0xFF] && all_disabled {
            return Ok(None);
        }
        if policy_list != header {
            return Err(FormatError::new(
                "fan policy channel list disagrees with the cooler list",
            ));
        }
        let end = header.iter().position(|&x| x == 0xFF).unwrap_or(n);
        let listed: Vec<usize> = header[..end].iter().map(|&x| x as usize).collect();
        let expected_listed: Vec<usize> = (0..listed.len()).collect();
        if header[end..].iter().any(|&x| x != 0xFF) || listed != expected_listed || listed.is_empty() {
            return Err(FormatError::new("unrecognized fan channel list"));
        }

        let mut rows = Vec::with_capacity(n);
        for i in 0..n {
            let row = entry_at(0, i);
            let pol = entry_at(1, i);
            let mapped = entry_at(2, i);
            let curve_at = pol + TURING_CURVE_SHIFT;
            let curve = fan_curve(b, curve_at)?;
            let pwm_frequency_hz = u32::from_le_bytes([b[row + 11], b[row + 12], b[row + 13], 0]);
            rows.push(FanCoolerRow {
                index: i,
                offset: row,
                enable: b[row],
                active: listed.contains(&i),
                pwm_frequency_hz,
                pwm_frequency_offset: row + 11,
                level_minimum: b[row + 2],
                level_maximum: b[row + 3],
                rpm_minimum: read_u16(b, row + 14)?,
                rpm_maximum: read_u16(b, row + 16)?,
                curve_levels: curve.curve_levels,
                curve_points: curve.curve_points,
                policy_offset: curve_at,
                policy_enable: b[pol],
                mapping_offset: mapped,
                mapping_enable: b[mapped],
                mapping_row: b[mapped + 1],
                control_offset: None,
                control_enable: 0,
                speed_offset: None,
                speed_enable: 0,
                speed_rpm: 0,
                policy_copy_of: None,
                policy_copy_offsets: Vec::new(),
                stored: b[pol + 2] == i as u8 && b[mapped + 1] == i as u8,
            });
        }

        let enabled_rows: Vec<usize> = rows.iter().filter(|r| r.enable != 0).map(|r| r.index).collect();
        if enabled_rows != listed {
            return Err(FormatError::new("fan channel list disagrees with the enabled rows"));
        }

        for r in &rows {
            if (r.policy_enable != 0) != r.active || (r.mapping_enable != 0) != r.active {
                return Err(FormatError::new("fan channel enables disagree across the fan tables"));
            }
            if r.active && !r.stored {
                return Err(FormatError::new(
                    "an active fan channel is not stored in every fan table",
                ));
            }
            let entry = entry_at(1, r.index);
            if r.active && b[entry + 9..entry + 17] != TURING_POLICY_BYTES {
                return Err(FormatError::new("unrecognized Turing fan policy entry layout"));
            }
        }

        Ok(Some(FanCoolers {
            offset: at,
            policy_offset: starts[1],
            mapping_offset: starts[2],
            control_offset: None,
            speed_offset: None,
            channels: listed,
            rows,
            extra_curves: Vec::new(),
        }))
    }
}
