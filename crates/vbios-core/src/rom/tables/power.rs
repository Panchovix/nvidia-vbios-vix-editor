//! Power policy table, power channels, channel relationships, and Ada/Ampere/Turing power role parsers.

use crate::errors::{FormatError, FormatResult};
use crate::families::Family;
use crate::rom::image::sha256_hex;
use crate::rom::structure::read_u32;
use crate::rom::tables::constants::{
    ada_policy_spec, ADA_CONNECTOR_RAILS, ADA_CONNECTOR_SHAPE, ADA_POWER_ENTRY, ADA_POWER_VARIANTS,
    AMPERE_CONNECTOR_RAILS, AMPERE_POWER_VARIANTS, CHANNEL_12V, CONNECTOR_16PIN_PARAMETERS, NVVDD_CURRENT_CHANNEL,
    RUNTIME_LIMIT_FAMILIES, TURING_POWER_VARIANTS, UNIT_WEIGHT,
};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One row of the 3x power policy table (`P+0x2C`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerRow {
    pub row: usize,
    #[serde(rename = "type")]
    pub policy_type: u8,
    pub flags: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub maximum_offset: usize,
    pub limit_unit: String,
}

/// Parsed 3x power policy table with header-derived metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PowerTable {
    pub offset: usize,
    pub entry_size: usize,
    pub tgp_index: usize,
    pub notebook_power: bool,
    pub rows: Vec<PowerRow>,
}

/// Inferred Ada notebook base TGP candidate at row 2 `+87` (`u32` mW).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotebookBaseTgp {
    pub row: usize,
    pub offset: usize,
    pub value_raw: u32,
    pub rated_raw: u32,
    pub maximum_raw: u32,
}

/// Notebook header TGP index byte (`P+0x2C` `+10`) controlled by the runtime power limit switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeLimitSlot {
    pub offset: usize,
    pub row: usize,
    pub state: u8,
}

/// Another power row of matching class and unit sharing a byte-identical power channel entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SameChannelRow {
    pub row: usize,
    pub parameter_byte_0: u8,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub units: String,
}

/// Unrecognized Ada class-4 mW row on another connector input channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnrecognizedConnectorRow {
    pub row: usize,
    pub parameter_byte_0: u8,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub units: String,
    pub channel_index: usize,
    pub channel_rail: u8,
}

/// Power row on a class-2 sum channel that includes another channel in its relationship entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummedCapRow {
    pub row: usize,
    pub channel_index: usize,
    pub summed_channels: Vec<usize>,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub units: String,
}

/// Recognized Ada role power policy row (`slot_power`, `slot_current`, `input_current_0/1`, `nvvdd_*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdaPolicy {
    pub row: usize,
    #[serde(rename = "type")]
    pub policy_type: u8,
    pub flags: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub maximum_offset: usize,
    pub limit_unit: String,
    pub vbios_row_index: usize,
    pub immutable_row_sha256: String,
    pub units: String,
    pub channel_index: usize,
    pub minimum_offset: usize,
    pub default_offset: usize,
    pub same_channel_rows: Vec<SameChannelRow>,
}

/// Recognized Ada auxiliary power connector input row (class 4 mW).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdaConnectorPolicy {
    pub row: usize,
    #[serde(rename = "type")]
    pub policy_type: u8,
    pub flags: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub maximum_offset: usize,
    pub limit_unit: String,
    pub vbios_row_index: usize,
    pub units: String,
    pub channel_index: usize,
    pub channel_rail: u8,
    pub immutable_row_sha256: String,
    pub minimum_offset: usize,
    pub default_offset: usize,
    pub same_channel_rows: Vec<SameChannelRow>,
    pub threshold_rows: Vec<SameChannelRow>,
    pub current_limit_rows: Vec<SameChannelRow>,
    pub unrecognized_rows: Vec<UnrecognizedConnectorRow>,
}

/// Recognized Ampere or Turing role power policy row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmperePolicy {
    pub row: usize,
    #[serde(rename = "type")]
    pub policy_type: u8,
    pub flags: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub maximum_offset: usize,
    pub limit_unit: String,
    pub vbios_row_index: usize,
    pub units: String,
    pub channel_index: usize,
    pub channel_rail: u8,
    pub immutable_row_sha256: String,
    pub minimum_offset: usize,
    pub default_offset: usize,
    pub same_channel_rows: Vec<SameChannelRow>,
    pub summed_cap_rows: Vec<SummedCapRow>,
}

/// Ampere power policy row bound to an NVVDD channel (class 1, rail 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmpereNvvddRow {
    pub row: usize,
    #[serde(rename = "type")]
    pub policy_type: u8,
    pub flags: u8,
    pub offset: usize,
    pub minimum_raw: u32,
    pub default_raw: u32,
    pub maximum_raw: u32,
    pub maximum_offset: usize,
    pub limit_unit: String,
    pub channel_index: usize,
}

const ADA_NOTEBOOK_BASE_PARAMS: [u8; 8] = [0x02, 0x2B, 0x07, 0x85, 0x0F, 0x80, 0x10, 0x01];

fn ada_row_tail_padded(raw: &[u8]) -> Vec<u8> {
    let tail_end = raw.len().min(ADA_POWER_ENTRY);
    let mut tail = Vec::with_capacity(ADA_POWER_ENTRY - 14);
    if tail_end > 14 {
        tail.extend_from_slice(&raw[14..tail_end]);
    }
    tail.resize(ADA_POWER_ENTRY - 14, 0);
    tail
}

fn ada_extra_zero(raw: &[u8]) -> bool {
    raw.len() <= ADA_POWER_ENTRY || raw[ADA_POWER_ENTRY..].iter().all(|&b| b == 0)
}

impl TableRom {
    /// Parses the 3x power policy table (`P+0x2C`), returning rows and header-derived metadata.
    pub fn power_table(&self) -> FormatResult<PowerTable> {
        let at = self.pointer('P', 0x2C)?;
        let version = self.blob[at];
        let hs = self.blob[at + 1];
        let size = self.blob[at + 2];
        let count = self.blob[at + 3];
        let variants: &[(u8, u8, u8)] = match self.family {
            Family::Ampere => &AMPERE_POWER_VARIANTS,
            Family::Turing => &TURING_POWER_VARIANTS,
            _ => &ADA_POWER_VARIANTS,
        };
        if !variants.contains(&(version, hs, size)) || count == 0 {
            return Err(FormatError::new("unvalidated 3x power table variant"));
        }
        let hs_usize = hs as usize;
        let size_usize = size as usize;
        let count_usize = count as usize;
        self.owner(at, hs_usize + size_usize * count_usize)?;

        let mut index = self.blob[at + 10] as usize;
        let mut notebook_power = false;
        if self.blob[at + 11..at + 14] == [0xFF, 0xFF, 2] && matches!(index, 0xFF | 2) {
            index = self.blob[at + 13] as usize;
            notebook_power = true;
        }
        if index >= count_usize {
            return Err(FormatError::new("TGP policy index exceeds power rows"));
        }

        let mut rows = Vec::with_capacity(count_usize);
        for i in 0..count_usize {
            let row = at + hs_usize + i * size_usize;
            let lo = read_u32(&self.blob, row + 2)?;
            let default = read_u32(&self.blob, row + 6)?;
            let hi = read_u32(&self.blob, row + 10)?;
            let flags = self.blob[row];
            rows.push(PowerRow {
                row: i,
                policy_type: flags & 0x0F,
                flags,
                offset: row,
                minimum_raw: lo,
                default_raw: default,
                maximum_raw: hi,
                maximum_offset: row + 10,
                limit_unit: if (flags & 0x10) != 0 {
                    "mA".to_string()
                } else {
                    "mW".to_string()
                },
            });
        }

        let tgp = &rows[index];
        if tgp.policy_type != 1
            || tgp.limit_unit != "mW"
            || !(tgp.minimum_raw <= tgp.default_raw && tgp.default_raw <= tgp.maximum_raw)
        {
            return Err(FormatError::new(
                "TGP policy has unknown identity, units, or inconsistent bounds",
            ));
        }

        let channel = self.blob[tgp.offset + 1] as usize;
        let total = if self.family == Family::Turing {
            let ch_count = self.blob[self.pointer('P', 0x3C)? + 3] as usize;
            let mut sum_channels = Vec::new();
            for i in 0..ch_count {
                let ch = self.power_channel(i)?;
                if ch[0] == 0x02 && ch[1] == 0xF5 {
                    sum_channels.push(i);
                }
            }
            sum_channels == [channel]
        } else {
            channel == 0 && {
                let ch = self.power_channel(0)?;
                ch[0] == 0x02 && ch[1] == 0xF5
            }
        };
        if !total {
            return Err(FormatError::new(
                "TGP policy does not read the total board power channel (class 2, rail 0xf5)",
            ));
        }

        Ok(PowerTable {
            offset: at,
            entry_size: size_usize,
            tgp_index: index,
            notebook_power,
            rows,
        })
    }

    /// Parses and returns the 3x power policy rows (`P+0x2C`).
    pub fn power_rows(&self) -> FormatResult<Vec<PowerRow>> {
        Ok(self.power_table()?.rows)
    }

    /// TGP policy row index from the 3x power policy table header.
    pub fn tgp_index(&self) -> FormatResult<usize> {
        Ok(self.power_table()?.tgp_index)
    }

    /// Returns `true` when the 3x power table uses the notebook header (`D-notifier` row 2).
    pub fn notebook_power(&self) -> FormatResult<bool> {
        Ok(self.power_table()?.notebook_power)
    }

    /// Byte stride of each 3x power policy row.
    pub fn power_entry_size(&self) -> FormatResult<usize> {
        Ok(self.power_table()?.entry_size)
    }

    /// Ada notebook TGP base candidate at row 2 `+87` (`u32` mW) on the reviewed 91-byte layout.
    pub fn notebook_base_tgp(&self) -> FormatResult<Option<NotebookBaseTgp>> {
        if self.family != Family::Ada {
            return Ok(None);
        }
        let power = self.power_table()?;
        let table = self.pointer('P', 0x2C)?;
        if !power.notebook_power
            || power.tgp_index != 2
            || power.entry_size != 0x5B
            || self.blob[table + 38] != 2
            || !self.power_profiles()?.is_empty()
        {
            return Ok(None);
        }
        let row = &power.rows[2];
        let at = row.offset;
        if row.flags != 1
            || self.blob[at + 66] != 0
            || self.blob[at + 34..at + 42] != ADA_NOTEBOOK_BASE_PARAMS
            || self.blob[at + 83..at + 87].iter().any(|&b| b != 0)
        {
            return Ok(None);
        }
        let value = read_u32(&self.blob, at + 87)?;
        if value == 0 || !(row.default_raw <= value && value <= row.maximum_raw) {
            return Ok(None);
        }
        Ok(Some(NotebookBaseTgp {
            row: 2,
            offset: at + 87,
            value_raw: value,
            rated_raw: row.default_raw,
            maximum_raw: row.maximum_raw,
        }))
    }

    /// Notebook header byte 10 (`P+0x2C` `+10`) controlling the runtime power limit switch, or `None`.
    pub fn runtime_limit_slot(&self) -> FormatResult<Option<RuntimeLimitSlot>> {
        let power = self.power_table()?;
        if !RUNTIME_LIMIT_FAMILIES.contains(&self.family) || !power.notebook_power {
            return Ok(None);
        }
        let size = power.entry_size;
        let row = power.tgp_index;
        let classes: Vec<u8> = power
            .rows
            .iter()
            .map(|r| {
                (self.blob[r.offset] & 0x0F)
                    | if size > 66 {
                        (self.blob[r.offset + 66] & 0x0F) << 4
                    } else {
                        0
                    }
            })
            .collect();
        if classes.iter().position(|&c| c == 1) != Some(row) {
            return Ok(None);
        }
        let at = self.pointer('P', 0x2C)? + 10;
        Ok(Some(RuntimeLimitSlot {
            offset: at,
            row,
            state: if self.blob[at] == 0xFF { 0 } else { 1 },
        }))
    }

    /// Returns one entry of the power channel table (`P+0x3C`, v0x20).
    pub fn power_channel(&self, index: usize) -> FormatResult<&[u8]> {
        let at = self.pointer('P', 0x3C)?;
        let version = self.blob[at];
        let hs = self.blob[at + 1] as usize;
        let size = self.blob[at + 2] as usize;
        let count = self.blob[at + 3] as usize;
        let (sizes, entries): (&[usize], usize) = match self.family {
            Family::Ampere => (&[0x16, 0x1A], 0x20),
            Family::Turing => (&[0x16], 0x14),
            _ => (&[0x1A], 0x20),
        };
        if version != 0x20 || !matches!(hs, 6 | 0x0A) || !sizes.contains(&size) || count != entries {
            let label = if self.family == Family::Turing { "Turing" } else { "Ada" };
            return Err(FormatError::new(format!("unvalidated {label} power channel table")));
        }
        self.owner(at, hs + size * count)?;
        if index >= count {
            return Err(FormatError::new("power channel index is outside the table"));
        }
        let start = at + hs + size * index;
        Ok(&self.blob[start..start + size])
    }

    /// Unique Ada power row matching the reviewed immutable shape and channel of `role`, or `None`.
    pub fn ada_policy(&self, role: &str) -> FormatResult<Option<AdaPolicy>> {
        if self.family != Family::Ada {
            return Ok(None);
        }
        let spec =
            ada_policy_spec(role).ok_or_else(|| FormatError::new(format!("unknown Ada power policy role: {role}")))?;
        let power = self.power_table()?;
        let size = power.entry_size;
        let mut found: Vec<(&PowerRow, String)> = Vec::new();
        for row in &power.rows {
            let raw = &self.blob[row.offset..row.offset + size];
            let tail = ada_row_tail_padded(raw);
            let mut hashed = Vec::with_capacity(2 + tail.len());
            hashed.extend_from_slice(&raw[..2]);
            hashed.extend_from_slice(&tail);
            let digest = sha256_hex(&hashed);
            if spec.templates.contains(&digest.as_str()) && ada_extra_zero(raw) {
                found.push((row, digest));
            }
        }
        if found.len() != 1 {
            return Ok(None);
        }
        let (row, digest) = &found[0];
        let index = self.blob[row.offset + 1] as usize;
        if self.power_channel(index)? != spec.channel.as_slice()
            || !(row.minimum_raw <= row.default_raw && row.default_raw <= row.maximum_raw)
        {
            return Ok(None);
        }
        let mut same = Vec::new();
        for other in &power.rows {
            let at = other.offset;
            let other_ch = self.blob[at + 1] as usize;
            if other.row != row.row
                && other.policy_type == row.policy_type
                && other.limit_unit == row.limit_unit
                && other_ch < 0x20
                && self.power_channel(other_ch)? == spec.channel.as_slice()
            {
                same.push(SameChannelRow {
                    row: other.row,
                    parameter_byte_0: self.blob[at + 14],
                    minimum_raw: other.minimum_raw,
                    default_raw: other.default_raw,
                    maximum_raw: other.maximum_raw,
                    units: other.limit_unit.clone(),
                });
            }
        }
        Ok(Some(AdaPolicy {
            row: row.row,
            policy_type: row.policy_type,
            flags: row.flags,
            offset: row.offset,
            minimum_raw: row.minimum_raw,
            default_raw: row.default_raw,
            maximum_raw: row.maximum_raw,
            maximum_offset: row.maximum_offset,
            limit_unit: row.limit_unit.clone(),
            vbios_row_index: row.row,
            immutable_row_sha256: digest.clone(),
            units: spec.units.to_string(),
            channel_index: index,
            minimum_offset: row.offset + 2,
            default_offset: row.offset + 6,
            same_channel_rows: same,
        }))
    }

    /// Ada auxiliary power connector input rows (class 4 mW), in row order.
    pub fn ada_connector_policies(&self) -> FormatResult<Vec<AdaConnectorPolicy>> {
        if self.family != Family::Ada {
            return Ok(Vec::new());
        }
        let power = self.power_table()?;
        if power.notebook_power {
            return Ok(Vec::new());
        }
        let size = power.entry_size;
        let inputs: BTreeSet<usize> = self
            .relationships(0)?
            .into_iter()
            .filter(|r| r[0] == 1 && r.get(2..6) == Some(UNIT_WEIGHT.as_slice()))
            .map(|r| r[1] as usize)
            .collect();

        let connector_input = |index: usize| -> FormatResult<bool> {
            if !inputs.contains(&index) || index >= 0x20 {
                return Ok(false);
            }
            let channel = self.power_channel(index)?;
            let params = &channel[8..15];
            Ok(channel[0] == 5
                && ADA_CONNECTOR_RAILS.contains(&channel[1])
                && channel[2..8] == CHANNEL_12V
                && (params == [0u8; 7] || params == CONNECTOR_16PIN_PARAMETERS)
                && matches!(channel[15], 0..=2)
                && channel[16..].iter().all(|&b| b == 0))
        };

        let make_entry = |o: &PowerRow| SameChannelRow {
            row: o.row,
            parameter_byte_0: self.blob[o.offset + 14],
            minimum_raw: o.minimum_raw,
            default_raw: o.default_raw,
            maximum_raw: o.maximum_raw,
            units: o.limit_unit.clone(),
        };

        let on_channel = |channel: &[u8], o: &PowerRow| -> FormatResult<bool> {
            let idx = self.blob[o.offset + 1] as usize;
            Ok(idx < 0x20 && self.power_channel(idx)? == channel)
        };

        let mut accepted: Vec<(&PowerRow, &[u8], Vec<u8>)> = Vec::new();
        for row in &power.rows {
            let raw = &self.blob[row.offset..row.offset + size];
            let tail = ada_row_tail_padded(raw);
            let mut shape_bytes = Vec::with_capacity(1 + tail.len());
            shape_bytes.push(raw[0]);
            shape_bytes.extend_from_slice(&tail);
            if sha256_hex(&shape_bytes) == ADA_CONNECTOR_SHAPE
                && ada_extra_zero(raw)
                && connector_input(raw[1] as usize)?
                && row.minimum_raw <= row.default_raw
                && row.default_raw <= row.maximum_raw
            {
                accepted.push((row, raw, tail));
            }
        }

        let own: BTreeSet<usize> = accepted.iter().map(|(r, _, _)| r.row).collect();
        let mut loose: Vec<&PowerRow> = Vec::new();
        for o in &power.rows {
            let ch_idx = self.blob[o.offset + 1] as usize;
            if o.policy_type == 4
                && o.limit_unit == "mW"
                && !own.contains(&o.row)
                && ch_idx < 0x20
                && connector_input(ch_idx)?
            {
                loose.push(o);
            }
        }

        let mut result = Vec::with_capacity(accepted.len());
        for (row, raw, tail) in accepted {
            let index = raw[1] as usize;
            let channel = self.power_channel(index)?;
            let mut same = Vec::new();
            let mut thresholds = Vec::new();
            let mut currents = Vec::new();
            for o in &power.rows {
                if o.row != row.row
                    && o.policy_type == row.policy_type
                    && o.limit_unit == row.limit_unit
                    && on_channel(channel, o)?
                {
                    same.push(make_entry(o));
                }
                if o.policy_type == 5 && o.limit_unit == "mA" && on_channel(channel, o)? {
                    thresholds.push(make_entry(o));
                }
                if o.policy_type == 0 && o.limit_unit == "mA" && on_channel(channel, o)? {
                    currents.push(make_entry(o));
                }
            }
            let mut unrecognized = Vec::new();
            for &o in &loose {
                if !on_channel(channel, o)? {
                    let ch_idx = self.blob[o.offset + 1] as usize;
                    let ch_rail = self.power_channel(ch_idx)?[1];
                    unrecognized.push(UnrecognizedConnectorRow {
                        row: o.row,
                        parameter_byte_0: self.blob[o.offset + 14],
                        minimum_raw: o.minimum_raw,
                        default_raw: o.default_raw,
                        maximum_raw: o.maximum_raw,
                        units: o.limit_unit.clone(),
                        channel_index: ch_idx,
                        channel_rail: ch_rail,
                    });
                }
            }
            let mut full_hash = Vec::with_capacity(2 + tail.len());
            full_hash.extend_from_slice(&raw[..2]);
            full_hash.extend_from_slice(&tail);
            result.push(AdaConnectorPolicy {
                row: row.row,
                policy_type: row.policy_type,
                flags: row.flags,
                offset: row.offset,
                minimum_raw: row.minimum_raw,
                default_raw: row.default_raw,
                maximum_raw: row.maximum_raw,
                maximum_offset: row.maximum_offset,
                limit_unit: row.limit_unit.clone(),
                vbios_row_index: row.row,
                units: "mW".to_string(),
                channel_index: index,
                channel_rail: channel[1],
                immutable_row_sha256: sha256_hex(&full_hash),
                minimum_offset: row.offset + 2,
                default_offset: row.offset + 6,
                same_channel_rows: same,
                threshold_rows: thresholds,
                current_limit_rows: currents,
                unrecognized_rows: unrecognized,
            });
        }
        Ok(result)
    }

    /// Ampere and Turing power rows of one role, identified by class, unit, and power channel.
    pub fn ampere_policies(&self, role: &str) -> FormatResult<Vec<AmperePolicy>> {
        let turing = self.family == Family::Turing;
        if !matches!(self.family, Family::Ampere | Family::Turing) {
            return Ok(Vec::new());
        }
        let excluded = if turing {
            matches!(
                role,
                "nvvdd_current" | "nvvdd_power" | "input_current" | "connector_sum"
            )
        } else {
            matches!(role, "nvvdd_current_limit" | "nvvdd_threshold")
        };
        if excluded {
            return Ok(Vec::new());
        }
        let (cls, units): (u8, &str) = match role {
            "slot_power" => (4, "mW"),
            "slot_current" => (5, "mA"),
            "input_current" => (5, "mA"),
            "connector_power" => (4, "mW"),
            "connector_current" => (5, "mA"),
            "connector_sum" => (4, "mW"),
            "nvvdd_current" => (0, "mA"),
            "nvvdd_power" => (5, "mW"),
            "nvvdd_current_limit" => (10, "mA"),
            "nvvdd_threshold" => (5, "mA"),
            _ => {
                return Err(FormatError::new(format!(
                    "unknown Ampere/Turing power policy role: {role}"
                )))
            }
        };
        let wanted: &[u8] = match role {
            "slot_power" | "slot_current" => &[0xFF],
            "input_current" => &[0xE0],
            "connector_power" | "connector_current" => &AMPERE_CONNECTOR_RAILS,
            "nvvdd_current" | "nvvdd_power" | "nvvdd_current_limit" | "nvvdd_threshold" => &[1],
            "connector_sum" => &[],
            _ => unreachable!(),
        };

        let power = self.power_table()?;
        let size = power.entry_size;
        let count = self.blob[self.pointer('P', 0x3C)? + 3] as usize;

        let rail = |index: usize| -> FormatResult<Option<u8>> {
            let e = self.power_channel(index)?;
            if role == "nvvdd_current" {
                return Ok((e[0] == 1 && e[1] == 1).then_some(1));
            }
            if role == "nvvdd_current_limit" {
                return Ok((e == &NVVDD_CURRENT_CHANNEL[..e.len()]).then_some(1));
            }
            if matches!(role, "nvvdd_threshold" | "nvvdd_power") {
                return Ok((e[0] == 1 && e[1] == 1 && e[14] == 5).then_some(1));
            }
            let params_zero = if turing && AMPERE_CONNECTOR_RAILS.contains(&e[1]) {
                e[8..10].iter().all(|&b| b == 0) && e[14] == 0
            } else {
                e[8..15].iter().all(|&b| b == 0)
            };
            if e[0] != 5
                || e[2..8] != CHANNEL_12V
                || !params_zero
                || e[16..].iter().any(|&b| b != 0)
                || (e[1] == 0xFF && e[15] != 0)
            {
                return Ok(None);
            }
            Ok(Some(e[1]))
        };

        let matches_channel = |index: usize| -> FormatResult<bool> {
            if role != "connector_sum" {
                return Ok(rail(index)?.is_some_and(|r| wanted.contains(&r)));
            }
            let entry = self.power_channel(index)?;
            let members = self.relationships(index)?;
            let channels: Vec<usize> = members.iter().map(|r| r[1] as usize).collect();
            let unique: BTreeSet<usize> = channels.iter().copied().collect();
            if entry[0] != 2
                || entry[2..8] != CHANNEL_12V
                || entry[8..14].iter().any(|&b| b != 0)
                || entry[16..].iter().any(|&b| b != 0)
                || unique.len() != channels.len()
                || channels.len() < 2
            {
                return Ok(false);
            }
            for r in members {
                let zero_tail_end = 31.min(r.len());
                let zero_tail_start = 6.min(zero_tail_end);
                let ch = r[1] as usize;
                if r[0] != 1
                    || r.get(2..6) != Some(UNIT_WEIGHT.as_slice())
                    || r[zero_tail_start..zero_tail_end].iter().any(|&b| b != 0)
                    || ch >= count
                    || !rail(ch)?.is_some_and(|rv| AMPERE_CONNECTOR_RAILS.contains(&rv))
                {
                    return Ok(false);
                }
            }
            Ok(true)
        };

        let class_allowed = |ty: u8| -> bool {
            if turing && role == "slot_power" {
                ty == cls || ty == 1
            } else {
                ty == cls
            }
        };

        let mut found: Vec<&PowerRow> = Vec::new();
        for r in &power.rows {
            let ch = self.blob[r.offset + 1] as usize;
            if class_allowed(r.policy_type)
                && r.limit_unit == units
                && r.row != power.tgp_index
                && ch < count
                && matches_channel(ch)?
                && r.minimum_raw <= r.default_raw
                && r.default_raw <= r.maximum_raw
            {
                found.push(r);
            }
        }

        let mut sums: Vec<(&PowerRow, usize, Vec<usize>)> = Vec::new();
        for o in &power.rows {
            let c = self.blob[o.offset + 1] as usize;
            if class_allowed(o.policy_type) && o.limit_unit == units && o.row != power.tgp_index && c < count {
                sums.push((o, c, self.summed_channels(c)?));
            }
        }

        let mut result = Vec::with_capacity(found.len());
        for row in found {
            let index = self.blob[row.offset + 1] as usize;
            let channel = self.power_channel(index)?;
            let raw = &self.blob[row.offset..row.offset + size];
            let mut hashed = Vec::with_capacity(2 + raw.len().saturating_sub(14));
            hashed.extend_from_slice(&raw[..2]);
            hashed.extend_from_slice(&raw[14..]);

            let mut same = Vec::new();
            for o in &power.rows {
                let oc = self.blob[o.offset + 1] as usize;
                if o.row != row.row
                    && o.policy_type == row.policy_type
                    && o.limit_unit == units
                    && oc < count
                    && self.power_channel(oc)? == channel
                {
                    same.push(SameChannelRow {
                        row: o.row,
                        parameter_byte_0: self.blob[o.offset + 14],
                        minimum_raw: o.minimum_raw,
                        default_raw: o.default_raw,
                        maximum_raw: o.maximum_raw,
                        units: o.limit_unit.clone(),
                    });
                }
            }

            let mut summed = Vec::new();
            for (o, c, members) in &sums {
                if members.contains(&index) && o.policy_type == row.policy_type {
                    summed.push(SummedCapRow {
                        row: o.row,
                        channel_index: *c,
                        summed_channels: members.clone(),
                        minimum_raw: o.minimum_raw,
                        default_raw: o.default_raw,
                        maximum_raw: o.maximum_raw,
                        units: o.limit_unit.clone(),
                    });
                }
            }

            result.push(AmperePolicy {
                row: row.row,
                policy_type: row.policy_type,
                flags: row.flags,
                offset: row.offset,
                minimum_raw: row.minimum_raw,
                default_raw: row.default_raw,
                maximum_raw: row.maximum_raw,
                maximum_offset: row.maximum_offset,
                limit_unit: row.limit_unit.clone(),
                vbios_row_index: row.row,
                units: units.to_string(),
                channel_index: index,
                channel_rail: channel[1],
                immutable_row_sha256: sha256_hex(&hashed),
                minimum_offset: row.offset + 2,
                default_offset: row.offset + 6,
                same_channel_rows: same,
                summed_cap_rows: summed,
            });
        }

        Ok(result)
    }

    /// Ampere power rows on an NVVDD channel (class 1, rail 1), in row order.
    pub fn ampere_nvvdd_rows(&self) -> FormatResult<Vec<AmpereNvvddRow>> {
        if self.family != Family::Ampere {
            return Ok(Vec::new());
        }
        let count = self.blob[self.pointer('P', 0x3C)? + 3] as usize;
        let power = self.power_table()?;
        let mut out = Vec::new();
        for row in power.rows {
            let index = self.blob[row.offset + 1] as usize;
            if row.row != power.tgp_index && index < count {
                let ch = self.power_channel(index)?;
                if ch[0] == 1 && ch[1] == 1 {
                    out.push(AmpereNvvddRow {
                        row: row.row,
                        policy_type: row.policy_type,
                        flags: row.flags,
                        offset: row.offset,
                        minimum_raw: row.minimum_raw,
                        default_raw: row.default_raw,
                        maximum_raw: row.maximum_raw,
                        maximum_offset: row.maximum_offset,
                        limit_unit: row.limit_unit,
                        channel_index: index,
                    });
                }
            }
        }
        Ok(out)
    }

    /// Relationship entries of a class-2 power channel (`bytes 14..=15`), or an empty vector.
    pub fn relationships(&self, index: usize) -> FormatResult<Vec<&[u8]>> {
        let at = self.pointer('P', 0x3C)?;
        let hs = self.blob[at + 1] as usize;
        let size = self.blob[at + 2] as usize;
        let count = self.blob[at + 3] as usize;
        let rsize = self.blob[at + 4] as usize;
        let rcount = self.blob[at + 5] as usize;
        let entry = self.power_channel(index)?;
        let first = entry[14] as usize;
        let last = entry[15] as usize;
        if entry[0] != 2 || rsize < 2 || !(first <= last && last < rcount) {
            return Ok(Vec::new());
        }
        let base = at + hs + size * count;
        self.owner(base, rsize * rcount)?;
        let mut out = Vec::with_capacity(last - first + 1);
        for i in first..=last {
            out.push(&self.blob[base + rsize * i..base + rsize * (i + 1)]);
        }
        Ok(out)
    }

    /// Channel indices referenced by a class-2 power channel's relationship entries.
    pub fn summed_channels(&self, index: usize) -> FormatResult<Vec<usize>> {
        Ok(self.relationships(index)?.into_iter().map(|r| r[1] as usize).collect())
    }
}
