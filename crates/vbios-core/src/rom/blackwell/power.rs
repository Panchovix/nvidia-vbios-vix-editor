//! Power policy, channel/device, override profile, and sense-level decoders for [`super::BlackwellRom`].

use crate::errors::{FormatError, FormatResult};
use crate::rom::blackwell::constants::{
    output_chain, CONNECTOR_INPUT_CHANNEL, NOTEBOOK_BASE_TGP_OFFSET, NOTEBOOK_TGP_ROW_PREFIX, PROFILE_POLICIES,
    SINGLE_RAIL_IDS, SINGLE_RAIL_OCP_ROW, SLOT_ROW_SHAPE, STRUCTURAL_DESKTOP_IDS,
};
use crate::rom::blackwell::types::{
    ConnectorPowerPolicy, InputCurrentPolicy, NotebookBaseTgp, OutputOcpPolicy, PowerProfile, PowerProfileEntry,
    PowerProfileField, PowerRow, RuntimeLimitSlot, SelectedTopProfile, SlotPowerPolicy,
};
use crate::rom::blackwell::{unpack_slice, unpack_u32, BlackwellRom};
use crate::rom::image::sha256_hex;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn sha256_concat(slices: &[&[u8]]) -> String {
    let total: usize = slices.iter().map(|s| s.len()).sum();
    let mut buf = Vec::with_capacity(total);
    for s in slices {
        buf.extend_from_slice(s);
    }
    sha256_hex(&buf)
}

impl BlackwellRom {
    /// Decodes the 20 rows of the power policy table (P+0x2C, object 0x13).
    pub fn power_rows(&self) -> FormatResult<Vec<PowerRow>> {
        let at = self.pointer('P', 11 * 4)?;
        let b = &self.blob;
        let version = b[at];
        let hs = b[at + 1] as usize;
        let size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        if !matches!((version, hs, size), (0x40, 0x38, 0x66) | (0x40, 0x3D, 0x66)) || count != 20 {
            return Err(FormatError::new("unsupported power policy table"));
        }
        if self.object_for(at, hs + size * count)?.id != 0x13 {
            return Err(FormatError::new("power policy pointer does not address object 0x13"));
        }
        let mut result = Vec::with_capacity(count);
        for i in 0..count {
            let row = at + hs + size * i;
            let lo = unpack_u32(b, row + 13)?;
            let default = unpack_u32(b, row + 17)?;
            let hi = unpack_u32(b, row + 21)?;
            result.push(PowerRow {
                row: i,
                row_type: b[row],
                offset: row,
                minimum_raw: lo,
                default_raw: default,
                maximum_raw: hi,
            });
        }
        Ok(result)
    }

    /// Decodes the NVVDD (row 13) and MSVDD (row 14) output OCP policies.
    pub fn output_ocp_policies(&self) -> FormatResult<Vec<OutputOcpPolicy>> {
        const MAXQ: [&str; 2] = [
            "89498b5f7f781ecf5243a36499bcf6122498f9329b6efe03d6c0a4adf37da99f",
            "ae80a96ab922206ba9ccff0ab634e3f926d095040c51d04f400eeab6c3a1d5a1",
        ];
        const DESKTOP_SAVED: [&str; 2] = [
            "d1437df9c34f8b9431a2e93eb6c9918910c2a48132020a962b46dcf46b056d79",
            "8647926a8ed6d777cad5e927b6b1e911f8820c8bf478033163af335c0f5e2548",
        ];

        let rows = self.power_rows()?;
        let device = self.legacy.device;
        let reviewed = matches!(device, 0x2BB4 | 0x2B85 | 0x2C02 | 0x2C05 | 0x2C33);
        let single = SINGLE_RAIL_IDS.contains(&device) && self.single_rail();
        let notebook_layout = self.notebook_power_layout()?;
        let desktop = STRUCTURAL_DESKTOP_IDS.contains(&device) && self.split_rail() && !notebook_layout;
        let notebook = notebook_layout && self.split_rail();
        let single_notebook = notebook_layout && self.single_rail();
        let saved: [Option<&str>; 2] = if device == 0x2BB4 {
            [Some(MAXQ[0]), Some(MAXQ[1])]
        } else if single {
            [Some(SINGLE_RAIL_OCP_ROW), None]
        } else {
            [Some(DESKTOP_SAVED[0]), Some(DESKTOP_SAVED[1])]
        };

        let mut result = Vec::with_capacity(2);
        let mut absent = single;
        for (i, (index, label, monitor_rail_id)) in [(13usize, "NVVDD", 1u32), (14usize, "MSVDD", 16u32)]
            .into_iter()
            .enumerate()
        {
            let row = rows[index];
            let raw = &self.blob[row.offset..row.offset + 102];
            let fingerprint = sha256_concat(&[&raw[..13], &raw[25..]]);
            let discriminator = unpack_u32(raw, 1)?;
            let ordered = row.row_type == 7
                && discriminator == 1
                && row.minimum_raw <= row.default_raw
                && row.default_raw <= row.maximum_raw;

            let basis = if ordered && reviewed && saved[i] == Some(fingerprint.as_str()) {
                Some("saved-get")
            } else if ordered
                && single
                && saved[i] == Some(fingerprint.as_str())
                && self.nvvdd_channel_chain(raw[5] as usize)
            {
                Some("structural-channel")
            } else if ordered
                && desktop
                && saved[i] == Some(fingerprint.as_str())
                && self.output_channel_chain(raw[5] as usize, label)
            {
                Some("structural-desktop")
            } else if ordered && notebook && fingerprint == MAXQ[i] && self.output_channel_chain(raw[5] as usize, label)
            {
                Some("structural-notebook")
            } else if ordered
                && single_notebook
                && label == "NVVDD"
                && fingerprint == SINGLE_RAIL_OCP_ROW
                && self.nvvdd_channel_chain(raw[5] as usize)
            {
                absent = true;
                Some("structural-notebook-single-rail")
            } else {
                None
            };

            let recognized = basis.is_some();
            result.push(OutputOcpPolicy {
                row: row.row,
                row_type: row.row_type,
                offset: row.offset,
                minimum_raw: row.minimum_raw,
                default_raw: row.default_raw,
                maximum_raw: row.maximum_raw,
                logical_rail_id: label.to_string(),
                vbios_row_index: index,
                monitor_index: raw[5],
                unit_discriminator_raw: discriminator,
                immutable_row_sha256: fingerprint,
                association_recognized: recognized,
                association_basis: basis.map(str::to_string),
                rail_absent: absent && label == "MSVDD",
                rm_policy_type: if recognized { Some(18) } else { None },
                api_policy_type: if recognized { Some(19) } else { None },
                monitor_class: if recognized { Some(6) } else { None },
                power_monitor_rail_id: if recognized { Some(monitor_rail_id) } else { None },
                units: if recognized { "mA" } else { "unknown" }.to_string(),
                maximum_offset: row.offset + 21,
            });
        }
        Ok(result)
    }

    /// Returns `true` when the power policy table uses the notebook TGP layout (row 2 TGP, rows 7/8 empty).
    pub fn notebook_power_layout(&self) -> FormatResult<bool> {
        let at = self.pointer('P', 11 * 4)?;
        let rows = self.power_rows()?;
        let hdr = &self.blob[at + 21..at + 24];
        Ok((hdr == [0xFF, 0xFF, 2] || hdr == [0xFF, 2, 2])
            && rows[2].row_type == 1
            && [7, 8]
                .iter()
                .all(|&i| rows[i].row_type == 0 && rows[i].maximum_raw == 0))
    }

    /// Decodes the runtime power limit TGP index byte (policy header byte 22) on notebook layouts.
    pub fn runtime_limit_slot(&self) -> FormatResult<Option<RuntimeLimitSlot>> {
        if !self.notebook_power_layout()? || (self.blob[self.power_rows()?[2].offset + 1] & 1) != 0 {
            return Ok(None);
        }
        let at = self.pointer('P', 11 * 4)? + 22;
        if self.object_for(at, 1).is_err() {
            return Ok(None);
        }
        Ok(Some(RuntimeLimitSlot {
            offset: at,
            row: self.blob[at + 1],
            state: if self.blob[at] == 0xFF { 0 } else { 1 },
        }))
    }

    /// Decodes the notebook base TGP candidate at row 2 +73 (u32 mW), or `None`.
    pub fn notebook_base_tgp(&self) -> FormatResult<Option<NotebookBaseTgp>> {
        if !self.notebook_power_layout()? {
            return Ok(None);
        }
        let row = self.power_rows()?[2];
        let at = row.offset + NOTEBOOK_BASE_TGP_OFFSET;
        let value = unpack_u32(&self.blob, at)?;
        if self.blob[row.offset..row.offset + NOTEBOOK_TGP_ROW_PREFIX.len()] != NOTEBOOK_TGP_ROW_PREFIX
            || !(row.default_raw <= value && value <= row.maximum_raw)
        {
            return Ok(None);
        }
        Ok(Some(NotebookBaseTgp {
            row: 2,
            offset: at,
            value_raw: value,
            rated_raw: row.default_raw,
            maximum_raw: row.maximum_raw,
        }))
    }

    /// Returns `true` for a recognized rail table with one (NVVDD) row.
    pub fn single_rail(&self) -> bool {
        self.pointer('P', 0x68)
            .and_then(|r| self.rail_count(r))
            .is_ok_and(|c| c == 1)
    }

    /// Returns `true` for a recognized rail table with two (NVVDD and MSVDD) rows.
    pub fn split_rail(&self) -> bool {
        self.pointer('P', 0x68)
            .and_then(|r| self.rail_count(r))
            .is_ok_and(|c| c == 2)
    }

    /// Returns one 26-byte entry of the 32-row power channel table (P+0x3C, object 0x16).
    pub fn power_channel(&self, index: usize) -> FormatResult<&[u8]> {
        let b = &self.blob;
        let at = self.pointer('P', 0x3C)?;
        if b[at..at + 4] != [0x20, 0x11, 0x1A, 0x20] {
            return Err(FormatError::new("unsupported power channel table"));
        }
        if self.object_for(at, 0x11 + 0x1A * 0x20)?.id != 0x16 {
            return Err(FormatError::new("power channel table does not address object 0x16"));
        }
        if index >= 0x20 {
            return Err(FormatError::new("power channel index is outside the table"));
        }
        let start = at + 0x11 + 0x1A * index;
        Ok(&b[start..start + 0x1A])
    }

    /// Returns one 25-byte entry of the 11-row power device table (P+0x28, object 0x12).
    pub fn power_device(&self, index: usize) -> FormatResult<&[u8]> {
        let b = &self.blob;
        let at = self.pointer('P', 0x28)?;
        if b[at..at + 4] != [0x30, 0x18, 0x19, 0x0B] {
            return Err(FormatError::new("unsupported power device table"));
        }
        if self.object_for(at, 0x18 + 0x19 * 0x0B)?.id != 0x12 {
            return Err(FormatError::new("power device table does not address object 0x12"));
        }
        if index >= 0x0B {
            return Err(FormatError::new("power device index is outside the table"));
        }
        let start = at + 0x18 + 0x19 * index;
        Ok(&b[start..start + 0x19])
    }

    /// Checks whether `monitor` follows the reviewed NVVDD channel and power device chain.
    pub fn nvvdd_channel_chain(&self, monitor: usize) -> bool {
        self.output_channel_chain(monitor, "NVVDD")
    }

    /// Checks whether `monitor` follows the reviewed output channel and power device chain for `rail`.
    pub fn output_channel_chain(&self, monitor: usize, rail: &str) -> bool {
        let Some((channel_bytes, device_bytes)) = output_chain(rail) else {
            return false;
        };
        let Ok(channel) = self.power_channel(monitor) else {
            return false;
        };
        channel == channel_bytes.as_slice()
            && self
                .power_device(channel[14] as usize)
                .is_ok_and(|dev| dev == device_bytes.as_slice())
    }

    /// Decodes the row 9 board input-current policy and row 7 linked limit.
    pub fn input_current_policy(&self) -> FormatResult<InputCurrentPolicy> {
        const MAXQ_TEMPLATE: &str = "7c11cc9ad24243005ea2b2db09655814eec3c75314d8de29b39b5f5742d1a6e3";
        const OTHER_TEMPLATE: &str = "7c5a98dbd3611f9d253b399e6e23658374fdcd2462cb66148a9fac0c67e80116";
        const LINKED_TEMPLATE: &str = "4540611a94541f1567e29ead43584850b9df10e10f6723c417d9f636931ab581";

        let rows = self.power_rows()?;
        let row = rows[9];
        let linked_row = rows[7];
        let raw = &self.blob[row.offset..row.offset + 102];
        let fingerprint = sha256_concat(&[&raw[..13], &raw[25..]]);
        let expected = match self.legacy.device {
            0x2BB4 | 0x2F04 => Some(MAXQ_TEMPLATE),
            0x2B85 | 0x2C02 | 0x2C05 | 0x2C33 | 0x2BB1 | 0x2D04 | 0x2C31 => Some(OTHER_TEMPLATE),
            _ => None,
        };
        let recognized = expected == Some(fingerprint.as_str())
            && row.row_type == 11
            && raw[1] == 1
            && row.minimum_raw <= row.default_raw
            && row.default_raw <= row.maximum_raw;

        let linked = &self.blob[linked_row.offset..linked_row.offset + 102];
        let linked_fingerprint = sha256_concat(&[&linked[..13], &linked[25..61], &linked[65..]]);
        let link = recognized && linked_row.row_type == 13 && linked[33] == 9 && linked_fingerprint == LINKED_TEMPLATE;
        let linked_limit_raw = if link { Some(unpack_u32(linked, 61)?) } else { None };

        Ok(InputCurrentPolicy {
            row: row.row,
            row_type: row.row_type,
            offset: row.offset,
            minimum_raw: row.minimum_raw,
            default_raw: row.default_raw,
            maximum_raw: row.maximum_raw,
            vbios_row_index: 9,
            monitor_index: raw[5],
            unit_discriminator_raw: raw[1],
            immutable_row_sha256: fingerprint,
            association_recognized: recognized,
            rm_policy_type: if recognized { Some(30) } else { None },
            api_policy_type: if recognized { Some(25) } else { None },
            monitor_class: if recognized { Some(8) } else { None },
            units: if recognized { "mA" } else { "unknown" }.to_string(),
            default_offset: row.offset + 17,
            maximum_offset: row.offset + 21,
            linked_limit_recognized: link,
            linked_limit_row_sha256: linked_fingerprint,
            linked_limit_offset: linked_row.offset + 61,
            linked_limit_raw,
        })
    }

    /// Decodes the PCIe-slot power policy (row 19 on SFF, row 18 on 5060 Ti).
    pub fn slot_power_policy(&self) -> FormatResult<SlotPowerPolicy> {
        const SLOT_FP: &str = "49a8b1d3fa593e9e002d2097969b1ee7c899928f575a680cb90087de20daf471";

        let index = match self.legacy.device {
            0x2C33 => 19,
            0x2D04 => 18,
            _ => 19,
        };
        let row = self.power_rows()?[index];
        let raw = &self.blob[row.offset..row.offset + 102];
        let fingerprint = sha256_concat(&[&raw[..13], &raw[25..]]);
        let recognized = matches!(self.legacy.device, 0x2C33 | 0x2D04)
            && row.row_type == 2
            && raw[1] == 0
            && raw[5] == 1
            && fingerprint == SLOT_FP
            && row.minimum_raw <= row.default_raw
            && row.default_raw <= row.maximum_raw;

        Ok(SlotPowerPolicy {
            row: row.row,
            row_type: row.row_type,
            offset: row.offset,
            minimum_raw: row.minimum_raw,
            default_raw: row.default_raw,
            maximum_raw: row.maximum_raw,
            vbios_row_index: index,
            monitor_index: raw[5],
            immutable_row_sha256: fingerprint,
            association_recognized: recognized,
            units: if recognized { "mW" } else { "unknown" }.to_string(),
            default_offset: row.offset + 17,
            maximum_offset: row.offset + 21,
        })
    }

    /// Decodes auxiliary power connector input rows (type 2, mW) matching `SLOT_ROW_SHAPE`
    /// and `CONNECTOR_INPUT_CHANNEL`, in row order.
    pub fn connector_power_policies(&self) -> FormatResult<Vec<ConnectorPowerPolicy>> {
        let mut result = Vec::new();
        for row in self.power_rows()? {
            if PROFILE_POLICIES.contains(&row.row) {
                continue;
            }
            let raw = &self.blob[row.offset..row.offset + 102];
            if sha256_concat(&[&raw[..5], &raw[6..13], &raw[25..]]) != SLOT_ROW_SHAPE
                || !(row.minimum_raw <= row.default_raw && row.default_raw <= row.maximum_raw)
            {
                continue;
            }
            let Ok(channel) = self.power_channel(raw[5] as usize) else {
                continue;
            };
            if channel == CONNECTOR_INPUT_CHANNEL.as_slice() {
                result.push(ConnectorPowerPolicy {
                    row: row.row,
                    row_type: row.row_type,
                    offset: row.offset,
                    minimum_raw: row.minimum_raw,
                    default_raw: row.default_raw,
                    maximum_raw: row.maximum_raw,
                    vbios_row_index: row.row,
                    monitor_index: raw[5],
                    channel_rail: channel[1],
                    immutable_row_sha256: sha256_concat(&[&raw[..13], &raw[25..]]),
                    units: "mW".to_string(),
                    default_offset: row.offset + 17,
                    maximum_offset: row.offset + 21,
                });
            }
        }
        Ok(result)
    }

    /// Decodes the power table's override profiles (P+0xF4).
    pub fn power_profiles(&self) -> FormatResult<Vec<PowerProfile>> {
        const HEADER: [u8; 10] = [0x10, 0x0A, 0x05, 0x04, 0x07, 0x08, 0x01, 0x10, 0x09, 0x08];
        let at = self.pointer('P', 0xF4)?;
        if self.blob[at..at + 10] != HEADER {
            return Err(FormatError::new("unsupported power override profile table"));
        }
        self.object_for(at, 0xFE + 16 * 0x49)?;
        let mut profiles = Vec::new();
        for i in 0..16 {
            let row = at + 0xFE + i * 0x49;
            let flag = self.blob[row] & 15;
            if flag == 0 {
                continue;
            }
            if flag != 1 {
                return Err(FormatError::new("unsupported power override profile type"));
            }
            let mut entries = Vec::new();
            let mut seen = BTreeSet::new();
            for j in 0..8 {
                let entry = row + 1 + j * 9;
                let kind = self.blob[entry] & 15;
                if kind == 0 {
                    continue;
                }
                let selector = unpack_u32(&self.blob, entry + 1)?;
                let value = unpack_u32(&self.blob, entry + 5)?;
                let policy = (selector & 255) as usize;
                let field_code = selector >> 8;
                if kind != 1 || !PROFILE_POLICIES.contains(&policy) || !matches!(field_code, 0 | 1) {
                    return Err(FormatError::new("unsupported power override entry"));
                }
                let field = if field_code == 0 {
                    PowerProfileField::Maximum
                } else {
                    PowerProfileField::Default
                };
                if !seen.insert((policy, field)) {
                    return Err(FormatError::new("duplicate power override selector"));
                }
                entries.push(PowerProfileEntry {
                    policy,
                    field,
                    value_raw: value,
                    value_offset: entry + 5,
                });
            }
            profiles.push(PowerProfile {
                index: i,
                offset: row,
                entries,
            });
        }
        Ok(profiles)
    }

    /// Returns all override profiles whose `(policy, field)` values equal the base power rows 2/7/8/9.
    pub fn matching_power_profiles(&self) -> FormatResult<Vec<PowerProfile>> {
        let rows = self.power_rows()?;
        let mut expected = BTreeMap::new();
        for i in PROFILE_POLICIES {
            expected.insert((i, PowerProfileField::Maximum), rows[i].maximum_raw);
            expected.insert((i, PowerProfileField::Default), rows[i].default_raw);
        }
        let profiles = self.power_profiles()?;
        Ok(profiles
            .into_iter()
            .filter(|p| {
                let map: BTreeMap<(usize, PowerProfileField), u32> =
                    p.entries.iter().map(|e| ((e.policy, e.field), e.value_raw)).collect();
                map == expected
            })
            .collect())
    }

    /// Decodes the two selection stages before the override profiles as `(profile, power_mw, param)`.
    pub fn profile_selection(&self) -> FormatResult<[Vec<(u8, u32, u8)>; 2]> {
        let at = self.pointer('P', 0xF4)?;
        let b = &self.blob;
        let specs: [(usize, [u8; 5]); 2] = [
            (at + 0x0A, [0x01, 0x08, 0x00, 0x00, 0x00]),
            (at + 0x47, [0x02, 0x00, 0x00, 0x00, 0x00]),
        ];
        let mut stages: [Vec<(u8, u32, u8)>; 2] = [Vec::new(), Vec::new()];
        for (stage_idx, (row, header)) in specs.into_iter().enumerate() {
            if b.get(row..row + 5) != Some(&header[..]) {
                return Err(FormatError::new("profile selection stages are off or unrecognized"));
            }
            for j in 0..8 {
                let e = unpack_slice(b, row + 5 + 7 * j, 7)?;
                if !matches!(e[0], 0 | 1) {
                    return Err(FormatError::new("unrecognized profile selection entry"));
                }
                if e[0] == 1 {
                    let value = unpack_u32(e, 2)?;
                    stages[stage_idx].push((e[1], value, e[6]));
                }
            }
        }
        Ok(stages)
    }

    /// Decodes the override profile reached by the top selection level when no profile matches the base table.
    pub fn selected_top_profile(&self) -> FormatResult<SelectedTopProfile> {
        let profiles = self.power_profiles()?;
        if profiles.is_empty() {
            return Err(FormatError::new("no override profiles"));
        }
        if !self.matching_power_profiles()?.is_empty() {
            return Err(FormatError::new("a profile matches the base table"));
        }
        let stages = self.profile_selection()?;
        let codes: Vec<u8> = stages[0].iter().map(|&(_, _, code)| code).collect();
        let Some(&max_code) = codes.iter().max() else {
            return Err(FormatError::new("profile selection stage 1 has no unique top code"));
        };
        if codes.iter().filter(|&&c| c == max_code).count() != 1 {
            return Err(FormatError::new("profile selection stage 1 has no unique top code"));
        }
        let power = stages[0]
            .iter()
            .find(|&&(_, _, code)| code == max_code)
            .map(|&(_, value, _)| value)
            .unwrap();
        let targets: Vec<u8> = stages[1]
            .iter()
            .filter(|&&(_, value, _)| value == power)
            .map(|&(profile, _, _)| profile)
            .collect();
        if power == 0 || targets.len() != 1 {
            return Err(FormatError::new("the top selection level reaches no single profile"));
        }
        let target_idx = targets[0] as usize;
        let Some(top) = profiles.iter().find(|p| p.index == target_idx) else {
            return Err(FormatError::new(format!(
                "selected override profile {} is not enabled",
                targets[0]
            )));
        };

        let rows = self.power_rows()?;
        let index = top.index;
        let mut values = BTreeMap::new();
        for e in &top.entries {
            values.insert((e.policy, e.field), e.value_raw);
        }
        let mut required_keys = BTreeSet::new();
        for i in PROFILE_POLICIES {
            required_keys.insert((i, PowerProfileField::Maximum));
            required_keys.insert((i, PowerProfileField::Default));
        }
        let present_keys: BTreeSet<(usize, PowerProfileField)> = values.keys().copied().collect();
        if present_keys != required_keys {
            return Err(FormatError::new(format!(
                "override profile {index} lacks policy 2/7/8/9 maximum/default entries"
            )));
        }

        for i in PROFILE_POLICIES {
            if values[&(i, PowerProfileField::Default)] > values[&(i, PowerProfileField::Maximum)] {
                return Err(FormatError::with_details(
                    format!("override profile {index} has a default above its maximum"),
                    json!({ "policy": i, "field": "default", "ordering": true }),
                ));
            }
        }
        let board_max: BTreeSet<u32> = [2, 7, 8]
            .iter()
            .map(|&i| values[&(i, PowerProfileField::Maximum)])
            .collect();
        if board_max.len() != 1 {
            return Err(FormatError::with_details(
                format!("override profile {index} board maxima disagree"),
                json!({ "policy": 2, "field": "maximum" }),
            ));
        }
        // Iterate in top.entries order to match Python dict insertion order on first failure.
        for e in &top.entries {
            let base = match e.field {
                PowerProfileField::Maximum => rows[e.policy].maximum_raw,
                PowerProfileField::Default => rows[e.policy].default_raw,
            };
            if e.value_raw > base {
                return Err(FormatError::with_details(
                    format!(
                        "override profile {index} policy {} {} exceeds the base table",
                        e.policy,
                        e.field.as_str()
                    ),
                    json!({ "policy": e.policy, "field": e.field.as_str() }),
                ));
            }
        }
        for i in [8usize, 9] {
            if values[&(i, PowerProfileField::Default)] < rows[i].minimum_raw {
                return Err(FormatError::with_details(
                    format!("override profile {index} default is below the base minimum"),
                    json!({ "policy": i, "field": "default", "ordering": true }),
                ));
            }
        }
        for p in &profiles {
            if p.index == index {
                continue;
            }
            for e in &p.entries {
                if e.value_raw > values[&(e.policy, e.field)] {
                    return Err(FormatError::with_details(
                        format!(
                            "override profile {} policy {} {} exceeds the same entry of override profile {index}",
                            p.index,
                            e.policy,
                            e.field.as_str()
                        ),
                        json!({ "policy": e.policy, "field": e.field.as_str() }),
                    ));
                }
            }
        }

        Ok(SelectedTopProfile {
            index,
            offset: top.offset,
            entries: top.entries.clone(),
            values,
            selection_power_raw: power,
            selection_code: max_code,
        })
    }

    /// Returns `(code, mW, profile)` for each profile reached by an intermediate stage 1 code.
    pub fn sense_level_profiles(&self) -> Vec<(u8, u32, PowerProfile)> {
        let Ok([first, second]) = self.profile_selection() else {
            return Vec::new();
        };
        let Ok(profile_list) = self.power_profiles() else {
            return Vec::new();
        };
        let Ok(matching_list) = self.matching_power_profiles() else {
            return Vec::new();
        };
        let profiles: BTreeMap<usize, PowerProfile> = profile_list.into_iter().map(|p| (p.index, p)).collect();
        let matching: BTreeSet<usize> = matching_list.into_iter().map(|p| p.index).collect();

        let mut codes: Vec<u8> = first.iter().map(|&(_, _, code)| code).collect();
        codes.sort_unstable();
        let unique_codes: BTreeSet<u8> = codes.iter().copied().collect();
        if codes.is_empty() || unique_codes.len() != codes.len() {
            return Vec::new();
        }
        let lowest = codes[0];
        let highest = *codes.last().unwrap();

        let reached = |power: u32| -> Option<usize> {
            if power == 0 {
                return None;
            }
            let targets: Vec<usize> = second
                .iter()
                .filter(|&&(_, value, _)| value == power)
                .map(|&(profile, _, _)| profile as usize)
                .collect();
            if targets.len() == 1 && profiles.contains_key(&targets[0]) {
                Some(targets[0])
            } else {
                None
            }
        };

        let by_code: BTreeMap<u8, Option<usize>> =
            first.iter().map(|&(_, power, code)| (code, reached(power))).collect();
        let mut ends: BTreeSet<usize> = BTreeSet::new();
        if let Some(Some(idx)) = by_code.get(&lowest) {
            ends.insert(*idx);
        }
        if let Some(Some(idx)) = by_code.get(&highest) {
            ends.insert(*idx);
        }

        let mut sorted_first = first;
        sorted_first.sort_by_key(|&(_, _, code)| code);
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        for (_, power, code) in sorted_first {
            let Some(Some(index)) = by_code.get(&code) else {
                continue;
            };
            if lowest < code
                && code < highest
                && !ends.contains(index)
                && !matching.contains(index)
                && seen.insert(*index)
            {
                result.push((code, power, profiles[index].clone()));
            }
        }
        result
    }

    /// Returns [`Self::selected_top_profile`], or `None` when any condition fails.
    pub fn top_power_profile(&self) -> Option<SelectedTopProfile> {
        self.selected_top_profile().ok()
    }
}
