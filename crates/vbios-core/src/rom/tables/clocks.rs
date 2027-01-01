//! Clocks table (`C+8`), DRAM clock programming points, GPC VF curve slot, and clock programming VFE indices.

use crate::errors::{FormatError, FormatResult};
use crate::families::Family;
use crate::rom::structure::{dram_points, gpc_curve_slot, read_i16, DramPoints, GpcCurveSlot};
use crate::rom::tables::constants::{
    ADA_CLOCK_HEADER, ADA_CLOCK_ROWS, ADA_VFE_PREFIX, AMPERE_CLOCK_RAIL_TYPES, AMPERE_VFE_PREFIX, TURING_CLOCK_HEADER,
    TURING_CLOCK_ROWS,
};
use crate::rom::tables::TableRom;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One domain row of the clocks table (`C+8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockRange {
    pub row: usize,
    pub domain: String,
    pub minimum_mhz: i16,
    pub maximum_mhz: i16,
    pub minimum_offset: usize,
    pub maximum_offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range_stored: Option<bool>,
}

impl TableRom {
    /// Parses the clocks table (`C+8`) across Ada, Ampere, and Turing.
    pub fn clock_ranges(&self) -> FormatResult<Vec<ClockRange>> {
        let at = self.pointer('C', 8)?;
        let b = &self.blob;
        if self.family == Family::Turing {
            return self.turing_clock_ranges(at);
        }
        if self.family == Family::Ampere {
            if b[at] != 0x40
                || !matches!(b[at + 1], 0x0B | 0x0C)
                || b[at + 2..at + 5] != [0x0D, 0x0A, 3]
                || !matches!(b[at + 5], 1 | 2)
                || b[at + 6..at + 9] != [0x03, 0xE8, 0x03]
            {
                return Err(FormatError::new("unvalidated clock table variant"));
            }
        } else if b[at..at + ADA_CLOCK_HEADER.len()] != ADA_CLOCK_HEADER {
            return Err(FormatError::new("unvalidated clock table variant"));
        }

        let hs = b[at + 1] as usize;
        let size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        let subcount = b[at + 4] as usize;
        let subsize = b[at + 5] as usize;
        let stride = size + subcount * subsize;
        self.owner(at, hs + stride * count)?;

        if self.data.tokens[&'C'].size >= 0x24 && self.pointer('C', 0x20)? != at + hs + stride * count {
            let label = if self.family == Family::Ada { "Ada" } else { "Ampere" };
            return Err(FormatError::new(format!(
                "{label} clock table does not end at the next C-token table"
            )));
        }

        let mut rows = Vec::with_capacity(count);
        for i in 0..count {
            let row = at + hs + i * stride;
            let lo = read_i16(b, row + 3)?;
            let hi = read_i16(b, row + 5)?;
            let domain = self.ada_clock_row(i, row, size, b[at + 5] as usize)?;
            rows.push(ClockRange {
                row: i,
                domain: domain.to_string(),
                minimum_mhz: lo,
                maximum_mhz: hi,
                minimum_offset: row + 3,
                maximum_offset: row + 5,
                range_stored: None,
            });
        }
        Ok(rows)
    }

    /// Ada and Ampere: parses the DRAM entries of the clock programming table (`C+0x0C`, v0x40).
    pub fn dram_points(&self) -> FormatResult<DramPoints> {
        if !matches!(self.family, Family::Ada | Family::Ampere) {
            return Err(FormatError::new(
                "DRAM clock points are reviewed on Ada and Ampere only",
            ));
        }
        let rows: Vec<ClockRange> = self
            .clock_ranges()?
            .into_iter()
            .filter(|r| r.domain == "DRAM")
            .collect();
        if rows.len() != 1 {
            return Err(FormatError::new("no single DRAM clock row"));
        }
        let row = rows[0].minimum_offset - 3;
        let at = self.pointer('C', 0x0C)?;
        let result = dram_points(
            &self.blob,
            at,
            self.blob[row + 1] as usize,
            self.blob[row + 2] as usize,
            0x40,
        )?;
        self.owner(at, result.size)?;
        Ok(result)
    }

    /// Ada and Ampere: locates where a default GPC curve offset lives in the VFE table.
    pub fn gpc_curve(&self) -> FormatResult<GpcCurveSlot> {
        if !matches!(self.family, Family::Ada | Family::Ampere) {
            return Err(FormatError::new(
                "the GPC curve offset is reviewed on Ada and Ampere only",
            ));
        }
        let rows: Vec<ClockRange> = self.clock_ranges()?.into_iter().filter(|r| r.domain == "GPC").collect();
        if rows.len() != 1 {
            return Err(FormatError::new("no single GPC clock row"));
        }
        let row = rows[0].minimum_offset - 3;
        let first = self.blob[row + 1] as usize;
        let last = self.blob[row + 2] as usize;
        let b = &self.blob;
        let at = self.pointer('C', 0x0C)?;
        let hs = b[at + 1] as usize;
        let size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        let c1 = b[at + 4] as usize;
        let s1 = b[at + 5] as usize;
        let c2 = b[at + 6] as usize;
        let s2 = b[at + 7] as usize;
        let stride = size + c1 * s1 + c2 * s2;
        if b[at] != 0x40 || hs != 8 || !matches!(size, 13 | 15) || first != last || first >= count {
            return Err(FormatError::new("unreviewed GPC clock programming entry"));
        }
        self.owner(at, hs + stride * count)?;

        let root_of = |i: usize| -> usize {
            let e = at + hs + stride * i;
            (b[e + 3] as usize) | if size == 15 { (b[e + 13] as usize) << 8 } else { 0 }
        };
        let root = root_of(first);
        if (0..count).any(|i| i != first && (b[at + hs + stride * i] & 0x0F) == 1 && root_of(i) == root) {
            return Err(FormatError::new("another clock programming entry names the GPC root"));
        }

        let vfe = self.pointer('P', 0x20)?;
        if b[vfe..vfe + 5] != ADA_VFE_PREFIX && b[vfe..vfe + 5] != AMPERE_VFE_PREFIX {
            return Err(FormatError::new("unvalidated VFE dimensions"));
        }
        let esize = b[vfe + 4] as usize;
        let width = if esize == 25 { 2 } else { 1 };
        let vcount = (b[vfe + 5] as usize) | if width == 2 { (b[vfe + 10] as usize) << 8 } else { 0 };
        let base = vfe + b[vfe + 1] as usize + (b[vfe + 2] as usize) * (b[vfe + 3] as usize);
        self.owner(vfe, (base - vfe) + esize * vcount)?;
        gpc_curve_slot(b, base, esize, width, vcount, root)
    }

    /// Ada: maps each clock programming entry (`C+0x0C`, v0x40) to its VFE equation index.
    pub fn clock_programming_vfe(&self) -> FormatResult<BTreeMap<usize, usize>> {
        if self.family != Family::Ada {
            return Err(FormatError::new(
                "clock programming VFE indices are reviewed on Ada only",
            ));
        }
        let b = &self.blob;
        let at = self.pointer('C', 0x0C)?;
        if at + 8 > b.len() {
            return Err(FormatError::new("clock programming table header exceeds the image"));
        }
        let hs = b[at + 1] as usize;
        let size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        let c1 = b[at + 4] as usize;
        let s1 = b[at + 5] as usize;
        let c2 = b[at + 6] as usize;
        let s2 = b[at + 7] as usize;
        if b[at] != 0x40 || hs != 8 || size != 15 {
            return Err(FormatError::new("unreviewed Ada clock programming table"));
        }
        let stride = size + c1 * s1 + c2 * s2;
        self.owner(at, hs + stride * count)?;
        let mut out = BTreeMap::new();
        for i in 0..count {
            let e = at + hs + stride * i;
            out.insert(i, (b[e + 3] as usize) | ((b[e + 13] as usize) << 8));
        }
        Ok(out)
    }

    fn turing_clock_ranges(&self, at: usize) -> FormatResult<Vec<ClockRange>> {
        let b = &self.blob;
        if b[at..at + TURING_CLOCK_HEADER.len()] != TURING_CLOCK_HEADER {
            return Err(FormatError::new("unvalidated clock table variant"));
        }
        let hs = b[at + 1] as usize;
        let size = b[at + 2] as usize;
        let count = b[at + 3] as usize;
        self.owner(at, hs + size * count)?;
        let mut rows = Vec::with_capacity(TURING_CLOCK_ROWS.len());
        for (i, &(name, usage, ordering)) in TURING_CLOCK_ROWS.iter().enumerate() {
            let row = at + hs + size * i;
            if b[row] != usage || b[row + 7] != ordering || b[row + 8] != 0 || b[row + 9..row + 11] != [0xFF, 0xFF] {
                return Err(FormatError::new(format!(
                    "Turing clock row {i} does not match the GV HAL {name} row"
                )));
            }
            let lo = read_i16(b, row + 3)?;
            let hi = read_i16(b, row + 5)?;
            rows.push(ClockRange {
                row: i,
                domain: name.to_string(),
                minimum_mhz: lo,
                maximum_mhz: hi,
                minimum_offset: row + 3,
                maximum_offset: row + 5,
                range_stored: Some(usage == 1),
            });
        }
        Ok(rows)
    }

    fn ada_clock_row(&self, i: usize, row: usize, size: usize, rails: usize) -> FormatResult<&'static str> {
        let b = &self.blob;
        let (name, usage, ordering, mut rail) = ADA_CLOCK_ROWS[i];
        let byte8_ok = if name == "DRAM" {
            matches!(b[row + 8], 0 | 1)
        } else {
            b[row + 8] == 0
        };
        if self.family == Family::Ampere {
            if let Some(&(_, override_rail)) = AMPERE_CLOCK_RAIL_TYPES.iter().find(|&&(k, _)| k == name) {
                rail = override_rail;
            }
            let active: Vec<usize> = (0..rails)
                .map(|k| row + size + 3 * k)
                .filter(|&pos| b[pos] != 0)
                .collect();
            let usage_ok = if matches!(name, "HUB" | "DISP") {
                b[row] == 0 || b[row] == usage
            } else {
                b[row] == usage
            };
            let active_ok = if rail != 0 {
                active.len() == 1 && b[active[0]] == rail
            } else {
                active.is_empty()
            };
            let sub_range_ok = !(b[row] == 1 && rail == 1) || b[active[0] + 1..active[0] + 3] == b[row + 1..row + 3];
            if !usage_ok
                || b[row + 7] != ordering
                || !byte8_ok
                || b[row + 9..row + 11] != [0xFF, 0xFF]
                || !active_ok
                || !sub_range_ok
            {
                return Err(FormatError::new(format!(
                    "Ampere clock row {i} does not match the GV HAL {name} row"
                )));
            }
            return Ok(name);
        }

        if b[row] != usage
            || b[row + 7] != ordering
            || !byte8_ok
            || b[row + 9..row + 11] != [0xFF, 0xFF]
            || b[row + size] != rail
            || (usage == 1 && rail == 1 && b[row + size + 1..row + size + 3] != b[row + 1..row + 3])
        {
            return Err(FormatError::new(format!(
                "Ada clock row {i} does not match the GV HAL {name} row"
            )));
        }
        Ok(name)
    }
}
