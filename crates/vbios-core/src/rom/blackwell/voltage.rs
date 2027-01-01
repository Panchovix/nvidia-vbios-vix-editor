//! Voltage rail, VFE equation, VMIN tree, follow-OV, and runtime voltage-offset hook decoders
//! for [`super::BlackwellRom`].

use crate::errors::{FormatError, FormatResult};
use crate::rom::blackwell::constants::{
    HOOK_BIT_P_SIZE, HOOK_PARTIAL_BLOCKED, HOOK_PARTIAL_DIAGNOSTIC, HOOK_REMOVE_WAITS, HOOK_ROLES, HOOK_VFE_HEADER,
    P104_ENTRY_TYPES, RAIL_SELECTORS, VMIN_SELECTOR,
};
use crate::rom::blackwell::types::{
    FollowOvEquation, InstalledHook, RailEquation, RailLimit, RailVmin, RuntimeHookSlot, RuntimeHooksNew,
    RuntimeHooksReport, RuntimeHooksState, VminTree, VminTreeKind, VminTreeState,
};
use crate::rom::blackwell::{unpack_f32, unpack_slice, unpack_u16, unpack_u32, BlackwellRom};
use crate::rom::structure::{
    vfe_clamp_state, vfe_free_slot, vfe_hook_equation, vfe_range_with, vfe_referrers, vfe_tree, VfeClampState,
    VFE_CRITERION_EQUATION, VFE_FREE_VARIABLE, VFE_HOOK_BODY, VFE_HOOK_VARIABLE, VFE_UNCLAMPED,
};
use std::collections::{BTreeMap, BTreeSet};

fn is_end_tail(free: &[usize], size: usize) -> bool {
    let start = size.saturating_sub(free.len());
    free.len() <= size && free.iter().enumerate().all(|(k, &v)| v == start + k)
}

impl BlackwellRom {
    /// Returns the row count (1 for NVVDD alone, 2 for NVVDD and MSVDD) of the rail v0x30 table at `rail`.
    pub fn rail_count(&self, rail: usize) -> FormatResult<usize> {
        let header = unpack_slice(&self.blob, rail, 5)?;
        let count = header[3] as usize;
        if header[..3] != [0x30, 5, 0x41] || !matches!(count, 1 | 2) || (count == 1 && header[4] != 0) {
            return Err(FormatError::new(
                "unsupported rail table; v0x30 with one or two rows is required",
            ));
        }
        if rail + 5 + 0x41 * count > self.legacy.end {
            return Err(FormatError::new("rail table exceeds legacy image"));
        }
        Ok(count)
    }

    /// Returns `(offset, size)` of the rail table (P+0x68): 5-byte header plus 65-byte rows.
    pub fn rail_table(&self) -> FormatResult<(usize, usize)> {
        let rail = self.pointer('P', 0x68)?;
        Ok((rail, 5 + 65 * self.rail_count(rail)?))
    }

    /// Static rail equation selector/bounds inspection for REL, ALT, OV, and INFO VMIN (+0x21).
    pub fn rail_equations(&self) -> FormatResult<Vec<RailEquation>> {
        let b = &self.blob;
        let rail = self.pointer('P', 0x68)?;
        let vfe = self.pointer('P', 0x20)?;
        let count = self
            .rail_count(rail)
            .map_err(|_| FormatError::new("unvalidated Blackwell rail selector layout"))?;
        if b[vfe..vfe + 5] != [0x30, 14, 29, 255, 25] {
            return Err(FormatError::new("unvalidated Blackwell VFE output layout"));
        }
        if self.object_for(vfe, 1)?.id != 0x14 {
            return Err(FormatError::new("rail/VFE ownership or extent is invalid"));
        }
        let equations = vfe + b[vfe + 1] as usize + b[vfe + 2] as usize * b[vfe + 3] as usize;
        self.object_for(vfe, equations - vfe)?;

        let labels = ["NVVDD", "MSVDD"];
        let mut result = Vec::with_capacity(count * 4);
        for (i, &label) in labels[..count].iter().enumerate() {
            let row = rail + 5 + 65 * i;
            if b[row..row + 2] != [1, (i + 1) as u8] {
                return Err(FormatError::new("unvalidated rail logical identity"));
            }
            for &(role, offset) in &[("REL", 0x0Dusize), ("ALT", 0x0F), ("OV", 0x11), ("VMIN", 0x21)] {
                let selector = unpack_u16(b, row + offset)? as usize;
                let hook = self.runtime_hook(row + offset, false)?;
                let selector_raw = hook.map_or(selector, |h| h.target);
                let absent = selector == 0xFFFF;
                let boot_voltage_uv = unpack_u32(b, row + 0x19)?;
                let mut item = RailEquation {
                    logical_rail_id: label.to_string(),
                    rail_index: i,
                    rail_entry: row,
                    role: role.to_string(),
                    selector_offset: row + offset,
                    selector_width_bits: 16,
                    selector_raw,
                    absent,
                    boot_voltage_uv,
                    equation_offset: None,
                    maximum_offset: None,
                    equation_size: 25,
                    output_minimum_uv: None,
                    output_maximum_uv: None,
                    layout_recognized: false,
                    runtime_hook: hook,
                    equation_type: None,
                    output_unit_code: None,
                    output_flags: None,
                    editable_ceiling: None,
                    diagnostic: None,
                };
                if !absent {
                    let at = equations + selector_raw * 25;
                    let res: FormatResult<()> = (|| {
                        self.runtime_hook(row + offset, true)?;
                        if self.object_for(at, 25)?.id != 0x14 {
                            return Err(FormatError::new("selector does not address object14"));
                        }
                        let lo = unpack_f32(b, at + 3)? as f64;
                        let hi = unpack_f32(b, at + 7)? as f64;
                        item.equation_offset = Some(at);
                        item.maximum_offset = Some(at + 7);
                        item.equation_type = Some(b[at]);
                        item.output_unit_code = Some(b[at + 23] & 15);
                        item.output_flags = Some(b[at + 23]);
                        item.output_minimum_uv = Some(lo);
                        item.output_maximum_uv = Some(hi);
                        if !lo.is_finite() || !hi.is_finite() || lo > hi {
                            item.output_minimum_uv = None;
                            item.output_maximum_uv = None;
                            return Err(FormatError::new("invalid VFE output clamp bounds"));
                        }
                        let valid_kind = if role == "REL" {
                            matches!(b[at], 1 | 7)
                        } else {
                            b[at] == 1
                        };
                        if !valid_kind || (b[at + 23] & 15) != 2 {
                            return Err(FormatError::new("unreviewed equation kind or output unit"));
                        }
                        item.layout_recognized = true;
                        item.editable_ceiling = Some(true);
                        Ok(())
                    })();
                    if let Err(exc) = res {
                        item.diagnostic = Some(exc.message);
                    }
                }
                result.push(item);
            }
        }
        Ok(result)
    }

    /// Returns the constant voltage (uV) of a constant VFE equation at `at` in object 0x14, else `None`.
    pub fn constant_equation(&self, at: usize) -> Option<f64> {
        if self.object_for(at, 25).ok()?.id != 0x14 {
            return None;
        }
        let b = &self.blob;
        let lo = unpack_f32(b, at + 3).ok()? as f64;
        let hi = unpack_f32(b, at + 7).ok()? as f64;
        let c0 = unpack_f32(b, at + 11).ok()? as f64;
        let c1 = unpack_f32(b, at + 15).ok()? as f64;
        let c2 = unpack_f32(b, at + 19).ok()? as f64;
        let next = (b[at + 2] as u16) | ((b[at + 24] as u16) << 8);
        if b[at] != 1
            || (b[at + 23] & 15) != 2
            || next != 0xFFFF
            || !lo.is_finite()
            || !(lo == hi && hi == c0)
            || c1 != 0.0
            || c2 != 0.0
        {
            return None;
        }
        Some(lo)
    }

    /// Returns equation indices referenced by any VFE equation (excluding links from `skip`),
    /// or `None` when an unreviewed equation kind is encountered.
    pub fn equation_references(
        &self,
        equations: usize,
        count: usize,
        skip: &BTreeSet<usize>,
    ) -> Option<BTreeSet<usize>> {
        let b = &self.blob;
        let mut refs = BTreeSet::new();
        for i in 0..count {
            let start = equations.checked_add(25usize.checked_mul(i)?)?;
            let end = start.checked_add(25)?;
            if end > b.len() {
                return None;
            }
            let e = &b[start..end];
            if !matches!(e[0], 0 | 1 | 2 | 3 | 7) {
                return None;
            }
            if skip.contains(&i) {
                continue;
            }
            let mut links = Vec::with_capacity(4);
            if e[0] != 0 {
                links.push((e[2] as usize) | ((e[24] as usize) << 8));
            }
            if e[0] == 2 {
                links.push((e[11] as usize) | ((e[15] as usize) << 8));
                links.push((e[12] as usize) | ((e[16] as usize) << 8));
            } else if e[0] == 3 {
                links.push((e[15] as usize) | ((e[19] as usize) << 8));
                links.push((e[16] as usize) | ((e[20] as usize) << 8));
                if (e[23] & VFE_CRITERION_EQUATION) != 0 {
                    links.push((e[11] as usize) | ((e[12] as usize) << 8));
                }
            }
            for x in links {
                if x != 0xFFFF {
                    refs.insert(x);
                }
            }
        }
        Some(refs)
    }

    /// Maps VFE equation index -> list of external table names referencing that u16 value.
    pub fn equation_index_names(&self) -> FormatResult<BTreeMap<usize, Vec<&'static str>>> {
        let b = &self.blob;
        let mut names: BTreeMap<usize, Vec<&'static str>> = BTreeMap::new();
        let mut record = |at: usize, table: &'static str| -> FormatResult<()> {
            let idx = unpack_u16(b, at)? as usize;
            names.entry(idx).or_default().push(table);
            Ok(())
        };

        if let Some(at) = self.optional_pointer('C', 0x0C)? {
            let hs = b[at + 1] as usize;
            let size = b[at + 2] as usize;
            let count = b[at + 3] as usize;
            let c1 = b[at + 4] as usize;
            let s1 = b[at + 5] as usize;
            let c2 = b[at + 6] as usize;
            let s2 = b[at + 7] as usize;
            let stride = size + c1 * s1 + c2 * s2;
            if b[at] != 0x50 || hs != 8 || self.object_for(at, 1)?.id != 4 {
                return Err(FormatError::new(
                    "the clock programming table (C+0x0c) has an unreviewed layout",
                ));
            }
            self.object_for(at, hs + stride * count)?;
            for i in 0..count {
                for k in 0..stride.saturating_sub(1) {
                    record(at + hs + stride * i + k, "clock programming")?;
                }
            }
        }

        if let Some(at) = self.optional_pointer('C', 0x10)? {
            if b[at..at + 3] != [0x20, 7, 13] || self.object_for(at, 1)?.id != 5 {
                return Err(FormatError::new("the FLL table (C+0x10) has an unreviewed layout"));
            }
            let count = b[at + 3] as usize;
            self.object_for(at, 7 + 13 * count)?;
            record(at + 5, "FLL")?;
            for i in 0..count {
                for k in 0..12 {
                    record(at + 7 + 13 * i + k, "FLL")?;
                }
            }
        }

        if let Some(at) = self.optional_pointer('P', 0x70)? {
            let count = b[at + 3] as usize;
            if b[at..at + 3] != [0x20, 4, 5] || !(self.legacy.start <= at && at + 4 + 5 * count <= self.legacy.end) {
                return Err(FormatError::new(
                    "the voltage policy table (P+0x70) has an unreviewed layout",
                ));
            }
            for i in 0..count {
                for k in 1..4 {
                    record(at + 4 + 5 * i + k, "voltage policy")?;
                }
            }
        }

        if let Some(at) = self.optional_pointer('P', 0x104)? {
            if b[at..at + 3] != [0x10, 5, 21] || self.object_for(at, 1)?.id != 0xA7 {
                return Err(FormatError::new("the table at P+0x104 has an unreviewed layout"));
            }
            let count = b[at + 3] as usize;
            self.object_for(at, 5 + 21 * count)?;
            for i in 0..count {
                let entry = at + 5 + 21 * i;
                if !P104_ENTRY_TYPES.contains(&b[entry]) {
                    return Err(FormatError::new("the table at P+0x104 has an unreviewed entry type"));
                }
                for k in [5usize, 7] {
                    record(entry + k, "P+0x104")?;
                }
            }
        }

        Ok(names)
    }

    /// Decodes the evaluated VMIN equation per rail (row +0x13).
    pub fn rail_vmin(&self) -> FormatResult<Vec<RailVmin>> {
        let b = &self.blob;
        let rail = self.pointer('P', 0x68)?;
        let vfe = self.pointer('P', 0x20)?;
        let row_count = self.rail_count(rail)?;
        if b[vfe..vfe + 5] != [0x30, 14, 29, 255, 25] || self.object_for(vfe, 1)?.id != 0x14 {
            return Err(FormatError::new("unvalidated Blackwell VFE output layout"));
        }
        let equations = vfe + b[vfe + 1] as usize + b[vfe + 2] as usize * b[vfe + 3] as usize;
        let count = (b[vfe + 5] as usize) | ((b[vfe + 10] as usize) << 8);
        self.object_for(vfe, equations + 25 * count - vfe)?;
        let hooks = self.hook_equations();
        let refs = self.equation_references(equations, count, &hooks);
        let rows: Vec<usize> = (0..row_count).map(|i| rail + 5 + 65 * i).collect();
        let mut selected = Vec::with_capacity(rows.len() * RAIL_SELECTORS.len());
        for &row in &rows {
            for &offset in &RAIL_SELECTORS {
                selected.push(self.selected_equation(row + offset)?);
            }
        }

        let labels = ["NVVDD", "MSVDD"];
        let mut result = Vec::with_capacity(rows.len());
        let mut names: Option<Result<BTreeMap<usize, Vec<&'static str>>, String>> = None;

        for (i, (&label, &row)) in labels[..rows.len()].iter().zip(rows.iter()).enumerate() {
            if b[row..row + 2] != [1, (i + 1) as u8] {
                return Err(FormatError::new("unvalidated rail logical identity"));
            }
            let selector = self.selected_equation(row + VMIN_SELECTOR)?;
            let mut rel_idx = self.selected_equation(row + 0x0D)?;
            if self.runtime_hook(row + 0x0D, true).is_err() {
                rel_idx = 0xFFFF;
            }
            let rel_lowest_uv = if rel_idx == 0xFFFF {
                None
            } else {
                vfe_range_with(b, equations, 25, 2, count, rel_idx, &[], true, None).map(|r| r.0)
            };
            let mut item = RailVmin {
                logical_rail_id: label.to_string(),
                rail_index: i,
                rail_entry: row,
                selector_offset: row + VMIN_SELECTOR,
                selector_raw: selector,
                equation_offset: None,
                equation_size: 25,
                equation_type: None,
                value_uv: None,
                pinned: false,
                rel_lowest_uv,
                added_uv: (0.0, 0.0),
                runtime_hook: self.runtime_hook(row + VMIN_SELECTOR, false)?,
                tree: None,
                minimum_offset: None,
                maximum_offset: None,
                value_offset: None,
                diagnostic: None,
            };

            if let Err(exc) = self.runtime_hook(row + VMIN_SELECTOR, true) {
                item.diagnostic = Some(exc.message);
                result.push(item);
                continue;
            }
            if selector >= count {
                item.diagnostic = Some("is absent or outside the equation table".to_string());
                result.push(item);
                continue;
            }
            let at = equations + 25 * selector;
            item.equation_offset = Some(at);
            item.equation_type = Some(b[at]);
            let value = self.constant_equation(at);
            let shared = refs.as_ref().is_none_or(|r| r.contains(&selector))
                || selected.iter().filter(|&&x| x == selector).count() > 1;

            if value.is_none() && matches!(b[at], 2 | 3) {
                let kind = if b[at] == 2 { "a min/max" } else { "a compare" };
                match self.vmin_tree(at, equations, count) {
                    Err(diag) => item.diagnostic = Some(diag),
                    Ok(_) if shared => {
                        item.diagnostic = Some(format!(
                            "is {kind} equation tree that another equation or rail selector uses"
                        ));
                    }
                    Ok(tree) => {
                        let table_names =
                            names.get_or_insert_with(|| self.equation_index_names().map_err(|exc| exc.message));
                        match table_names {
                            Err(msg) => {
                                item.diagnostic = Some(format!(
                                    "is {kind} equation tree, but {msg}, so another user of it cannot be ruled out"
                                ));
                            }
                            Ok(map) if map.contains_key(&selector) => {
                                item.diagnostic = Some(format!(
                                    "is {kind} equation tree that the {} table also names",
                                    map[&selector][0]
                                ));
                            }
                            Ok(_) => {
                                if tree.state == VminTreeState::Pinned {
                                    item.value_uv = tree.pinned_uv;
                                    item.pinned = true;
                                }
                                item.tree = Some(tree);
                                item.minimum_offset = Some(at + 3);
                                item.maximum_offset = Some(at + 7);
                            }
                        }
                    }
                }
            } else if value.is_none() {
                item.diagnostic = Some("is not a constant voltage equation in object 0x14".to_string());
            } else if shared {
                item.diagnostic = Some("is used by another equation or rail selector".to_string());
            } else {
                item.value_uv = value;
                item.pinned = true;
                item.minimum_offset = Some(at + 3);
                item.maximum_offset = Some(at + 7);
                item.value_offset = Some(at + 11);
            }
            result.push(item);
        }

        Ok(result)
    }

    /// Inspects the clamp state of a min/max or compare VMIN tree root at `at`.
    pub fn vmin_tree(&self, at: usize, equations: usize, count: usize) -> Result<VminTree, String> {
        let b = &self.blob;
        let nodes = (|| -> FormatResult<Vec<usize>> {
            if self.object_for(at, 25)?.id != 0x14 {
                return Err(FormatError::new("outside object 0x14"));
            }
            vfe_tree(b, equations, 25, 2, count, (at - equations) / 25)
        })()
        .map_err(|_| "is a min/max or compare equation tree outside object 0x14 or the equation table".to_string())?;

        let valid_output = if b[at] == 2 {
            b[at + 23] == 2
        } else {
            b[at + 23] == 2 || b[at + 23] == (2 | VFE_CRITERION_EQUATION)
        };
        let next = (b[at + 2] as u16) | ((b[at + 24] as u16) << 8);
        if !valid_output || next != 0xFFFF {
            return Err("is an equation tree without a plain voltage output or with a next equation".to_string());
        }

        let (state, pinned_uv) = match vfe_clamp_state(b, at) {
            VfeClampState::Unclamped => (VminTreeState::Stock, None),
            VfeClampState::Pinned(val) => (VminTreeState::Pinned, Some(val)),
            VfeClampState::Other => {
                return Err("is an equation tree whose root has an unreviewed output clamp".to_string());
            }
        };
        let kind = if b[at] == 2 {
            VminTreeKind::MinMax
        } else {
            VminTreeKind::Compare
        };
        Ok(VminTree {
            state,
            kind,
            pinned_uv,
            nodes: nodes.len(),
            stock_clamp: VFE_UNCLAMPED,
        })
    }

    /// Resolves where a flat follow-OV NVVDD value (`REL = ALT = OV`) lives, or returns a diagnostic string.
    pub fn follow_ov_equation(&self) -> FormatResult<Result<FollowOvEquation, String>> {
        let b = &self.blob;
        let rail = self.pointer('P', 0x68)?;
        let vfe = self.pointer('P', 0x20)?;
        let row_count = self.rail_count(rail)?;
        let rows: Vec<usize> = (0..row_count).map(|i| rail + 5 + 65 * i).collect();
        if b[vfe..vfe + 5] != [0x30, 14, 29, 255, 25] || self.object_for(vfe, 1)?.id != 0x14 {
            return Err(FormatError::new("unvalidated Blackwell VFE output layout"));
        }
        let equations = vfe + b[vfe + 1] as usize + b[vfe + 2] as usize * b[vfe + 3] as usize;
        let count = (b[vfe + 5] as usize) | ((b[vfe + 10] as usize) << 8);
        self.object_for(vfe, equations + 25 * count - vfe)?;

        if let Err(exc) = self.runtime_hook(rows[0] + 0x11, true) {
            return Ok(Err(format!("the OV selector {}", exc.message)));
        }
        let index = self.selected_equation(rows[0] + 0x11)?;
        let value = if index < count {
            self.constant_equation(equations + 25 * index)
        } else {
            None
        };
        let Some(value_uv) = value else {
            return Ok(Err("the OV equation is not a constant voltage equation".to_string()));
        };
        let hooks = self.hook_equations();
        let Some(refs) = self.equation_references(equations, count, &hooks) else {
            return Ok(Err(
                "the VFE table holds an equation kind the editor does not read".to_string()
            ));
        };
        let names = match self.equation_index_names() {
            Ok(n) => n,
            Err(exc) => {
                return Ok(Err(format!(
                    "{}, so other users of the OV equation cannot be ruled out",
                    exc.message
                )));
            }
        };
        let own: BTreeSet<usize> = [0x0Dusize, 0x0F, 0x11].into_iter().map(|o| rows[0] + o).collect();
        let mut used: BTreeSet<usize> = refs;
        used.extend(names.keys().copied());
        for &row in &rows {
            for &offset in &RAIL_SELECTORS {
                let at = row + offset;
                if !own.contains(&at) {
                    used.insert(self.selected_equation(at)?);
                }
            }
        }
        let dedicated = !used.contains(&index);
        if dedicated {
            return Ok(Ok(FollowOvEquation {
                index,
                offset: equations + 25 * index,
                value_uv,
                dedicated: true,
                slot: None,
                slot_offset: None,
            }));
        }
        if !hooks.is_empty() {
            return Ok(Err(
                "the OV equation is shared, and moving the selectors to a copy of it would drop the runtime voltage-offset hooks (runtime_voltage_offsets)"
                    .to_string(),
            ));
        }
        let free_bytes = vfe_free_slot(25);
        let slot = (0..count).find(|&i| b[equations + 25 * i] == 0);
        let Some(slot) = slot else {
            return Ok(Err(
                "the OV equation is shared and the first unused VFE slot is missing, not clean or used".to_string(),
            ));
        };
        let slot_offset = equations + 25 * slot;
        if used.contains(&slot) || b[slot_offset..slot_offset + 25] != free_bytes[..] {
            return Ok(Err(
                "the OV equation is shared and the first unused VFE slot is missing, not clean or used".to_string(),
            ));
        }
        Ok(Ok(FollowOvEquation {
            index,
            offset: equations + 25 * index,
            value_uv,
            dedicated: false,
            slot: Some(slot),
            slot_offset: Some(slot_offset),
        }))
    }

    /// Inspects runtime voltage-offset hooks on `HOOK_ROLES`, cached per immutable ROM instance.
    pub fn runtime_hooks(&self) -> FormatResult<RuntimeHooksReport> {
        self.cached_hooks().clone()
    }

    pub(crate) fn cached_hooks(&self) -> &FormatResult<RuntimeHooksReport> {
        self.hook_cache.get_or_init(|| self.compute_hook_report())
    }

    /// Returns the installed hook at rail selector byte offset `at`, or `None`.
    /// When `strict` is `true`, returns `Err(HOOK_PARTIAL_DIAGNOSTIC)` if `at` holds a hook-shaped
    /// equation inside a `"partial"` image.
    pub fn runtime_hook(&self, at: usize, strict: bool) -> FormatResult<Option<InstalledHook>> {
        let Ok(report) = self.cached_hooks() else {
            return Ok(None);
        };
        let Some(slot) = report.slots.iter().find(|s| s.selector_offset == at) else {
            return Ok(None);
        };
        if report.state == RuntimeHooksState::On {
            return Ok(Some(InstalledHook {
                word: slot.word,
                hook: slot.hook.expect("installed hook slot must carry hook index"),
                variable: slot.variable.expect("installed hook slot must carry variable index"),
                target: slot.target,
                hook_offset: slot.hook_offset.expect("installed hook slot must carry hook_offset"),
                variable_offset: slot
                    .variable_offset
                    .expect("installed hook slot must carry variable_offset"),
            }));
        }
        if strict && slot.hooked {
            return Err(FormatError::new(HOOK_PARTIAL_DIAGNOSTIC));
        }
        Ok(None)
    }

    /// Returns the VFE equation index evaluated by the rail row word at `at`:
    /// an installed hook's target, or otherwise the raw stored u16 word.
    pub fn selected_equation(&self, at: usize) -> FormatResult<usize> {
        if let Some(hook) = self.runtime_hook(at, false)? {
            return Ok(hook.target);
        }
        Ok(unpack_u16(&self.blob, at)? as usize)
    }

    /// Returns the set of installed hook equation indices when hooks are `"on"`, or empty otherwise.
    pub fn hook_equations(&self) -> BTreeSet<usize> {
        let Ok(report) = self.cached_hooks() else {
            return BTreeSet::new();
        };
        if report.state != RuntimeHooksState::On {
            return BTreeSet::new();
        }
        report.slots.iter().filter_map(|s| s.hook).collect()
    }

    fn compute_hook_report(&self) -> FormatResult<RuntimeHooksReport> {
        let b = &self.blob;
        let rail = self.pointer('P', 0x68)?;
        let vfe = self.pointer('P', 0x20)?;
        let row_count = self.rail_count(rail)?;
        if b[vfe..vfe + 5] != [0x30, 14, 29, 255, 25] || self.object_for(vfe, 1)?.id != 0x14 {
            return Err(FormatError::new("unvalidated Blackwell VFE output layout"));
        }
        let variables = vfe + b[vfe + 1] as usize;
        let equations = variables + 29 * 255;
        let count = (b[vfe + 5] as usize) | ((b[vfe + 10] as usize) << 8);
        self.object_for(vfe, equations + 25 * count - vfe)?;

        let eq = |i: usize| -> &[u8] { &b[equations + 25 * i..equations + 25 * i + 25] };
        let var = |i: usize| -> &[u8] { &b[variables + 29 * i..variables + 29 * i + 29] };

        let labels = ["NVVDD", "MSVDD"];
        let mut slots = Vec::new();
        let mut words = Vec::new();
        for (i, &label) in labels[..row_count].iter().enumerate() {
            let row = rail + 5 + 65 * i;
            if b[row..row + 2] != [1, (i + 1) as u8] {
                return Err(FormatError::new("unvalidated rail logical identity"));
            }
            for &offset in &RAIL_SELECTORS {
                words.push(unpack_u16(b, row + offset)? as usize);
            }
            for &(role, offset) in &HOOK_ROLES {
                let word = unpack_u16(b, row + offset)? as usize;
                if word < count {
                    let entry = eq(word);
                    let shaped = entry[0] == 1 && entry[3..11] == VFE_HOOK_BODY[..8];
                    slots.push(RuntimeHookSlot {
                        rail: label.to_string(),
                        role: role.to_string(),
                        selector_offset: row + offset,
                        word,
                        hooked: shaped,
                        hook: None,
                        variable: None,
                        target: word,
                        hook_offset: None,
                        variable_offset: None,
                    });
                }
            }
        }

        let layout = b[vfe..vfe + 6] == HOOK_VFE_HEADER.0
            && b[vfe + 7..vfe + 14] == HOOK_VFE_HEADER.1
            && self.tokens[&'P'].size >= HOOK_BIT_P_SIZE;
        let templates: Vec<usize> = (0..255).filter(|&i| var(i) == VFE_HOOK_VARIABLE).collect();
        let free_v: Vec<usize> = (0..255).filter(|&i| var(i)[0] == 0).collect();
        let free_e: Vec<usize> = (0..count).filter(|&i| eq(i)[0] == 0).collect();
        let refs = vfe_referrers(b, equations, 25, 2, count).ok();
        let unused_tail = is_end_tail(&free_v, 255) && is_end_tail(&free_e, count);

        let mut report = RuntimeHooksReport {
            state: RuntimeHooksState::Off,
            slots,
            reference: None,
            diagnostic: None,
            blocked: None,
            words: BTreeMap::new(),
            writes: BTreeMap::new(),
            dirty: Vec::new(),
            layout,
            unused_tail,
            new: None,
        };

        let layout_reason = "the VFE table header or the BIT P token differs from the layout runtime tools accept";

        if report.slots.iter().any(|s| s.hooked) {
            let mut problem: Option<String> = if layout { None } else { Some(layout_reason.to_string()) };
            for s in &mut report.slots {
                if problem.is_some() {
                    break;
                }
                let where_label = format!("the {} {} selector", s.rail, s.role);
                let e = if s.word < count { Some(eq(s.word)) } else { None };
                let target = e.map(|entry| (entry[2] as usize) | ((entry[24] as usize) << 8));
                let matches_hook = match (e, target) {
                    (Some(entry), Some(t)) => entry == vfe_hook_equation(entry[1], t as u16),
                    _ => false,
                };
                if !matches_hook {
                    problem = Some(format!("{where_label} does not select a hook"));
                } else {
                    let entry = e.unwrap();
                    let t = target.unwrap();
                    if entry[1] == 0xFF || var(entry[1] as usize) != VFE_HOOK_VARIABLE {
                        problem = Some(format!(
                            "the variable of {where_label}'s hook is not a copy of the stock template"
                        ));
                    } else if t >= count || t == s.word || eq(t)[0] == 0 {
                        problem = Some(format!("{where_label}'s hook links no other equation in use"));
                    } else {
                        s.hook = Some(s.word);
                        s.variable = Some(entry[1]);
                        s.target = t;
                        s.hook_offset = Some(equations + 25 * s.word);
                        s.variable_offset = Some(variables + 29 * (entry[1] as usize));
                    }
                }
            }

            let mut hooks_vec = Vec::new();
            let mut used_vec = Vec::new();
            if problem.is_none() {
                hooks_vec = report.slots.iter().map(|s| s.hook.unwrap()).collect();
                used_vec = report.slots.iter().map(|s| s.variable.unwrap() as usize).collect();
                let unique_hooks: BTreeSet<usize> = hooks_vec.iter().copied().collect();
                let unique_used: BTreeSet<usize> = used_vec.iter().copied().collect();
                if unique_hooks.len() != hooks_vec.len() || unique_used.len() != used_vec.len() {
                    problem = Some("two selectors share a hook or a hook variable".to_string());
                } else if report.slots.iter().any(|s| unique_hooks.contains(&s.target)) {
                    problem = Some("a hook links another hook".to_string());
                } else if hooks_vec
                    .iter()
                    .any(|&h| words.iter().filter(|&&w| w == h).count() != 1)
                {
                    problem = Some("a hook is named by another rail row word too".to_string());
                } else if refs.is_none() {
                    problem = Some("the VFE table holds an equation kind the editor does not read".to_string());
                } else if hooks_vec.iter().any(|h| refs.as_ref().unwrap().contains_key(h)) {
                    problem = Some("another equation links a hook".to_string());
                } else if (0..count)
                    .any(|i| !unique_hooks.contains(&i) && eq(i)[0] != 0 && unique_used.contains(&(eq(i)[1] as usize)))
                {
                    problem = Some("another equation reads a hook variable".to_string());
                } else if !templates.iter().any(|t| !unique_used.contains(t)) {
                    problem = Some(
                        "no stock template variable is left for runtime tools to read as the reference".to_string(),
                    );
                }
            }

            if let Some(p) = problem {
                for s in &mut report.slots {
                    s.hook = None;
                    s.variable = None;
                    s.target = s.word;
                    s.hook_offset = None;
                    s.variable_offset = None;
                }
                report.state = RuntimeHooksState::Partial;
                report.blocked = Some(format!("{HOOK_PARTIAL_BLOCKED}{p}"));
                report.diagnostic = Some(p);
                return Ok(report);
            }

            let unique_used: BTreeSet<usize> = used_vec.iter().copied().collect();
            report.state = RuntimeHooksState::On;
            report.reference = templates.iter().copied().find(|t| !unique_used.contains(t));
            report.words.insert(0, report.slots.iter().map(|s| s.target).collect());
            report.words.insert(1, hooks_vec.clone());

            let mut clear_writes: Vec<(usize, Vec<u8>)> = Vec::with_capacity(report.slots.len() * 2);
            for s in &report.slots {
                clear_writes.push((s.variable_offset.unwrap(), VFE_FREE_VARIABLE.to_vec()));
            }
            let free_eq = vfe_free_slot(25);
            for s in &report.slots {
                clear_writes.push((s.hook_offset.unwrap(), free_eq.clone()));
            }
            report.writes.insert(0, clear_writes);
            report.writes.insert(1, Vec::new());

            let mut restored_v = free_v.clone();
            restored_v.extend(&used_vec);
            restored_v.sort_unstable();
            let mut restored_e = free_e.clone();
            restored_e.extend(&hooks_vec);
            restored_e.sort_unstable();
            if !(is_end_tail(&restored_v, 255) && is_end_tail(&restored_e, count)) {
                report.blocked = Some(HOOK_REMOVE_WAITS.to_string());
            }
            return Ok(report);
        }

        // state == "off"
        let targets: Vec<usize> = report.slots.iter().map(|s| s.word).collect();
        let new_v: Vec<usize> = free_v.iter().take(report.slots.len()).copied().collect();
        let new_e: Vec<usize> = free_e.iter().take(report.slots.len()).copied().collect();
        let reason: Option<String> = if !layout {
            Some(layout_reason.to_string())
        } else if report.slots.is_empty() {
            Some("no REL, ALT, OV or VMIN selector is present".to_string())
        } else if targets.iter().any(|&t| eq(t)[0] == 0) {
            Some("a REL, ALT, OV or VMIN selector names no equation in use".to_string())
        } else if templates.is_empty() {
            Some("the image has no stock template variable".to_string())
        } else if !(is_end_tail(&free_v, 255) && is_end_tail(&free_e, count)) {
            Some("the unused VFE variables or equations do not form one block at the end of their table".to_string())
        } else if new_v.len() < report.slots.len() || new_e.len() < report.slots.len() {
            Some(format!(
                "the VFE table has {} unused variables and {} unused equations, and the hooks need {} of each",
                free_v.len(),
                free_e.len(),
                report.slots.len()
            ))
        } else if refs.is_none() {
            Some("the VFE table holds an equation kind the editor does not read".to_string())
        } else if new_e
            .iter()
            .any(|i| refs.as_ref().unwrap().contains_key(i) || words.contains(i))
            || (0..count).any(|i| eq(i)[0] != 0 && new_v.contains(&(eq(i)[1] as usize)))
        {
            Some("an unused VFE entry the hooks would take is named by an equation or a rail row word".to_string())
        } else {
            match self.equation_index_names() {
                Err(exc) => Some(format!(
                    "{}, so another user of the unused VFE entries the hooks would take cannot be ruled out",
                    exc.message
                )),
                Ok(names) => {
                    if let Some(conflict) = new_e.iter().find(|i| names.contains_key(i)) {
                        let table = names[conflict][0];
                        Some(format!(
                            "an unused VFE equation the hooks would take is named by the {table} table"
                        ))
                    } else {
                        None
                    }
                }
            }
        };

        report.blocked = reason.clone();
        if reason.is_none() {
            report.words.insert(0, targets.clone());
            report.words.insert(1, new_e.clone());
            let mut install_writes: Vec<(usize, Vec<u8>)> = Vec::with_capacity(new_v.len() + new_e.len());
            for &v in &new_v {
                install_writes.push((variables + 29 * v, VFE_HOOK_VARIABLE.to_vec()));
            }
            for ((&v, &e), &t) in new_v.iter().zip(new_e.iter()).zip(targets.iter()) {
                install_writes.push((equations + 25 * e, vfe_hook_equation(v as u8, t as u16).to_vec()));
            }
            report.writes.insert(0, Vec::new());
            report.writes.insert(1, install_writes);

            let free_eq = vfe_free_slot(25);
            let mut dirty = Vec::new();
            for &v in &new_v {
                if var(v) != VFE_FREE_VARIABLE {
                    dirty.push(format!("variable {v}"));
                }
            }
            for &e in &new_e {
                if eq(e) != free_eq.as_slice() {
                    dirty.push(format!("equation {e}"));
                }
            }
            report.dirty = dirty;
            report.new = Some(RuntimeHooksNew {
                variables: new_v,
                equations: new_e,
            });
        }
        Ok(report)
    }

    /// Decodes REL voltage equation bounds per rail from the rail v0x30 and VFE tables.
    pub fn rail_limits(&self) -> FormatResult<Vec<RailLimit>> {
        let b = &self.blob;
        let rail = self.pointer('P', 26 * 4)?;
        let vfe = self.pointer('P', 8 * 4)?;
        let count = self.rail_count(rail)?;
        if b[vfe..vfe + 5] != [0x30, 14, 29, 255, 25] {
            return Err(FormatError::new("unsupported VFE header"));
        }
        let owner = self.object_for(vfe, 1)?;
        if owner.id != 0x14 {
            return Err(FormatError::new("VFE pointer does not address object 0x14"));
        }
        let equations = vfe + b[vfe + 1] as usize + b[vfe + 2] as usize * b[vfe + 3] as usize;
        self.object_for(vfe, equations - vfe)?;

        let labels = ["NVVDD", "MSVDD"];
        let mut results = Vec::with_capacity(count);
        for (i, &label) in labels[..count].iter().enumerate() {
            let row = rail + 5 + i * 0x41;
            if b[row] != 1 || b[row + 1] != (i + 1) as u8 {
                return Err(FormatError::new("unrecognized rail identity fields"));
            }
            self.runtime_hook(row + 0x0D, true)?;
            let eq = self.selected_equation(row + 0x0D)?;
            let at = equations + eq * 25;
            if self.object_for(at, 25)?.id != 0x14 || (b[at + 23] & 15) != 2 {
                return Err(FormatError::new("rail equation is not a voltage output in object 0x14"));
            }
            let lo = unpack_f32(b, at + 3)? as f64;
            let hi = unpack_f32(b, at + 7)? as f64;
            if !lo.is_finite() || !hi.is_finite() || !(0.0 <= lo && lo <= hi) {
                return Err(FormatError::new("invalid voltage equation bounds"));
            }
            results.push(RailLimit {
                rail_index: i,
                rail_name_inferred: label.to_string(),
                rail_entry: row,
                rel_index_offset: row + 0x0D,
                rel_equation_index_inferred: eq,
                equation_offset: at,
                equation_type: b[at],
                output_minimum_uv: lo,
                output_maximum_uv: hi,
                maximum_offset: at + 7,
            });
        }
        Ok(results)
    }
}
