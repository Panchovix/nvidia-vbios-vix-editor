//! Bounded PCI/NPDS and BIT parsing, VFE structural helpers, DRAM clock points, and fan curves.

use crate::errors::{FormatError, FormatResult};
use crate::families::Family;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Quadratic coefficients below this are float residue (real slopes are 35 and up).
pub const VFE_RESIDUE: f64 = 1e-6;

/// Bit 4 of a compare equation's output byte (23): the criterion is the value of the equation
/// named by bytes 11/12 (u16), not the float stored there.
pub const VFE_CRITERION_EQUATION: u8 = 0x10;

/// Output clamp (bytes 3..11) of a VFE equation that clamps nothing: `-FLT_MAX`, `+FLT_MAX`.
pub const VFE_UNCLAMPED: [u8; 8] = [0xFF, 0xFF, 0x7F, 0xFF, 0xFF, 0xFF, 0x7F, 0x7F];

/// Bit 4 of a clock programming entry's flag byte: set on stored clocks moved by a clock offset.
pub const DRAM_POINT_OFFSET_BIT: u8 = 0x10;

/// Reviewed flag bytes for DRAM clock programming entries.
pub const DRAM_POINT_FLAGS: [u8; 2] = [0x03, 0x13];

/// Maximum absolute constant MHz offset for a default GPC VF curve offset.
pub const GPC_CURVE_OFFSET_LIMIT: i32 = 500;

/// Stock template VFE variable (type 9, zero range) copied by runtime voltage-offset hooks.
pub const VFE_HOOK_VARIABLE: [u8; 29] = [
    0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Unused VFE variable entry (type 0) as stored in the GB20x unused tail.
pub const VFE_FREE_VARIABLE: [u8; 29] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Symmetric clamp magnitude (uV) for a runtime voltage-offset hook equation (`+-1.25 V`).
pub const VFE_HOOK_LIMIT_UV: i32 = 1_250_000;

/// Hook equation bytes 3..23: clamp `-1.25 V..+1.25 V`, constant `0`, slope `1.0`, curvature `0`.
pub const VFE_HOOK_BODY: [u8; 20] = {
    let f0 = (-(VFE_HOOK_LIMIT_UV as f32)).to_le_bytes();
    let f1 = (VFE_HOOK_LIMIT_UV as f32).to_le_bytes();
    let f2 = 0.0f32.to_le_bytes();
    let f3 = 1.0f32.to_le_bytes();
    let f4 = 0.0f32.to_le_bytes();
    [
        f0[0], f0[1], f0[2], f0[3], f1[0], f1[1], f1[2], f1[3], f2[0], f2[1], f2[2], f2[3], f3[0], f3[1], f3[2], f3[3],
        f4[0], f4[1], f4[2], f4[3],
    ]
};

/// Bounded slice read matching Python `structure.read(...)` bounds checking.
pub fn read_bytes_bounded(blob: &[u8], at: usize, size: usize, end: Option<usize>) -> FormatResult<&[u8]> {
    let limit = match end {
        Some(e) => e.min(blob.len()),
        None => blob.len(),
    };
    let stop = at
        .checked_add(size)
        .ok_or_else(|| FormatError::new(format!("read outside image at {at:#x} ({size} bytes)")))?;
    if stop > limit {
        return Err(FormatError::new(format!(
            "read outside image at {at:#x} ({size} bytes)"
        )));
    }
    Ok(&blob[at..stop])
}

/// Bounded slice read against the full `blob`.
pub fn read_bytes(blob: &[u8], at: usize, size: usize) -> FormatResult<&[u8]> {
    read_bytes_bounded(blob, at, size, None)
}

/// Bounded fixed-size array read against `blob`.
pub fn read_array<const N: usize>(blob: &[u8], at: usize) -> FormatResult<[u8; N]> {
    let slice = read_bytes(blob, at, N)?;
    let mut out = [0u8; N];
    out.copy_from_slice(slice);
    Ok(out)
}

/// Bounded fixed-size array read with an optional end bound.
pub fn read_array_bounded<const N: usize>(blob: &[u8], at: usize, end: Option<usize>) -> FormatResult<[u8; N]> {
    let slice = read_bytes_bounded(blob, at, N, end)?;
    let mut out = [0u8; N];
    out.copy_from_slice(slice);
    Ok(out)
}

/// Bounded `u8` read.
pub fn read_u8(blob: &[u8], at: usize) -> FormatResult<u8> {
    Ok(read_array::<1>(blob, at)?[0])
}

/// Bounded `i8` read.
pub fn read_i8(blob: &[u8], at: usize) -> FormatResult<i8> {
    Ok(read_array::<1>(blob, at)?[0] as i8)
}

/// Bounded little-endian `u16` read.
pub fn read_u16(blob: &[u8], at: usize) -> FormatResult<u16> {
    Ok(u16::from_le_bytes(read_array::<2>(blob, at)?))
}

/// Bounded little-endian `u16` read restricted to `..end`.
pub fn read_u16_in(blob: &[u8], at: usize, end: usize) -> FormatResult<u16> {
    Ok(u16::from_le_bytes(read_array_bounded::<2>(blob, at, Some(end))?))
}

/// Bounded little-endian `i16` read.
pub fn read_i16(blob: &[u8], at: usize) -> FormatResult<i16> {
    Ok(i16::from_le_bytes(read_array::<2>(blob, at)?))
}

/// Bounded little-endian `u32` read.
pub fn read_u32(blob: &[u8], at: usize) -> FormatResult<u32> {
    Ok(u32::from_le_bytes(read_array::<4>(blob, at)?))
}

/// Bounded little-endian `u32` read restricted to `..end`.
pub fn read_u32_in(blob: &[u8], at: usize, end: usize) -> FormatResult<u32> {
    Ok(u32::from_le_bytes(read_array_bounded::<4>(blob, at, Some(end))?))
}

/// Bounded little-endian `i32` read.
pub fn read_i32(blob: &[u8], at: usize) -> FormatResult<i32> {
    Ok(i32::from_le_bytes(read_array::<4>(blob, at)?))
}

/// Bounded little-endian IEEE-754 `f32` read.
pub fn read_f32(blob: &[u8], at: usize) -> FormatResult<f32> {
    Ok(f32::from_le_bytes(read_array::<4>(blob, at)?))
}

/// One DRAM entry from the clock programming table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DramPoint {
    pub index: usize,
    pub offset: usize,
    pub flags: u8,
    pub mhz: u16,
}

/// Parsed DRAM clock programming entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DramPoints {
    pub offset: usize,
    pub size: usize,
    pub points: Vec<DramPoint>,
}

/// Parses DRAM entries `first..=last` of the clock programming table at `at` (version `0x40` or `0x50`).
pub fn dram_points(blob: &[u8], at: usize, first: usize, last: usize, version: u8) -> FormatResult<DramPoints> {
    if at.checked_add(8).is_none_or(|e| e > blob.len()) {
        return Err(FormatError::new("clock programming table header exceeds the image"));
    }
    let hs = blob[at + 1] as usize;
    let size = blob[at + 2] as usize;
    let count = blob[at + 3] as usize;
    let c1 = blob[at + 4] as usize;
    let s1 = blob[at + 5] as usize;
    let c2 = blob[at + 6] as usize;
    let s2 = blob[at + 7] as usize;
    if blob[at] != version || hs != 8 || size < 3 {
        return Err(FormatError::new("unsupported clock programming table"));
    }
    let stride = size + c1 * s1 + c2 * s2;
    let table_size = hs
        .checked_add(
            stride
                .checked_mul(count)
                .ok_or_else(|| FormatError::new("clock programming table exceeds the image"))?,
        )
        .ok_or_else(|| FormatError::new("clock programming table exceeds the image"))?;
    if at.checked_add(table_size).is_none_or(|e| e > blob.len()) {
        return Err(FormatError::new("clock programming table exceeds the image"));
    }
    if !(first <= last && last < count) || last - first < 2 {
        return Err(FormatError::new("unsupported DRAM clock programming entries"));
    }
    let mut points = Vec::with_capacity(last - first + 1);
    for i in first..=last {
        let e = at + hs + stride * i;
        let mhz = read_u16(blob, e + 1)?;
        points.push(DramPoint {
            index: i,
            offset: e,
            flags: blob[e],
            mhz,
        });
    }
    let moved: Vec<bool> = points
        .iter()
        .map(|p| (p.flags & DRAM_POINT_OFFSET_BIT) == DRAM_POINT_OFFSET_BIT)
        .collect();
    let bad_flags = points.iter().any(|p| !DRAM_POINT_FLAGS.contains(&p.flags));
    let non_rising = points.windows(2).any(|w| w[0].mhz >= w[1].mhz);
    let moved_idle = moved[0] || moved[1];
    let top_unmoved = !moved.last().copied().unwrap_or(false);
    let moved_not_suffix = moved.windows(2).any(|w| w[0] && !w[1]);
    if bad_flags || non_rising || moved_idle || top_unmoved || moved_not_suffix {
        return Err(FormatError::new(
            "DRAM clock programming entries outside the reviewed shape",
        ));
    }
    Ok(DramPoints {
        offset: at,
        size: table_size,
        points,
    })
}

/// Bytes of an unused VFE equation slot: type 0, no links, zero floats (25-byte u16-link layouts end in `0xff`).
pub fn vfe_free_slot(size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(if size == 25 { 25 } else { 24 });
    out.extend_from_slice(&[0x00, 0xFF, 0xFF]);
    out.extend_from_slice(&[0u8; 20]);
    if size == 25 {
        out.extend_from_slice(&[0x00, 0xFF]);
    } else {
        out.push(0x00);
    }
    out
}

/// A constant MHz equation: type 1 on `var`, no next link, `min = max = constant = value`, zero slopes.
pub fn vfe_constant_mhz(size: usize, var: u8, value: f32) -> Vec<u8> {
    let mut out = Vec::with_capacity(if size == 25 { 25 } else { 24 });
    out.extend_from_slice(&[1, var, 0xFF]);
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&0.0f32.to_le_bytes());
    out.extend_from_slice(&0.0f32.to_le_bytes());
    out.push(1);
    if size == 25 {
        out.push(0xFF);
    }
    out
}

/// 25-byte hook equation: quadratic (1) on `var`, next link `target` (bytes `2 | 24 << 8`),
/// [`VFE_HOOK_BODY`], uV output (2).
pub fn vfe_hook_equation(var: u8, target: u16) -> [u8; 25] {
    let mut out = [0u8; 25];
    out[0] = 1;
    out[1] = var;
    out[2] = (target & 0xFF) as u8;
    out[3..23].copy_from_slice(&VFE_HOOK_BODY);
    out[23] = 2;
    out[24] = (target >> 8) as u8;
    out
}

/// Link role recorded by [`vfe_referrers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VfeLinkKind {
    Next,
    Child,
    Criterion,
}

#[inline]
fn vfe_none_sentinel(width: usize) -> usize {
    (1usize << (8 * width)) - 1
}

#[inline]
fn vfe_high(e: &[u8], k: usize, width: usize) -> usize {
    if width == 2 {
        (e[k + 4] as usize) << 8
    } else {
        0
    }
}

#[inline]
fn vfe_next(e: &[u8], width: usize) -> usize {
    (e[2] as usize) | if width == 2 { (e[24] as usize) << 8 } else { 0 }
}

fn vfe_entry_slice(blob: &[u8], base: usize, size: usize, width: usize, index: usize) -> FormatResult<&[u8]> {
    let min_size = if width == 2 { 25 } else { 24 };
    if size < min_size {
        return Err(FormatError::new("unsupported VFE equation entry size"));
    }
    let start = base
        .checked_add(
            size.checked_mul(index)
                .ok_or_else(|| FormatError::new("VFE equation outside the image"))?,
        )
        .ok_or_else(|| FormatError::new("VFE equation outside the image"))?;
    let stop = start
        .checked_add(size)
        .ok_or_else(|| FormatError::new("VFE equation outside the image"))?;
    if stop > blob.len() {
        return Err(FormatError::new("VFE equation outside the image"));
    }
    Ok(&blob[start..stop])
}

/// Maps equation index -> `[(referrer_index, link_kind)]` for all equations in the VFE table.
pub fn vfe_referrers(
    blob: &[u8],
    base: usize,
    size: usize,
    width: usize,
    count: usize,
) -> FormatResult<BTreeMap<usize, Vec<(usize, VfeLinkKind)>>> {
    let none = vfe_none_sentinel(width);
    let mut result: BTreeMap<usize, Vec<(usize, VfeLinkKind)>> = BTreeMap::new();
    for i in 0..count {
        let e = vfe_entry_slice(blob, base, size, width, i)?;
        if !matches!(e[0], 0 | 1 | 2 | 3 | 4 | 7) {
            return Err(FormatError::new("unreviewed VFE equation kind"));
        }
        if e[0] == 0 {
            continue;
        }
        let mut links = Vec::with_capacity(4);
        links.push((vfe_next(e, width), VfeLinkKind::Next));
        if e[0] == 2 {
            links.push(((e[11] as usize) | vfe_high(e, 11, width), VfeLinkKind::Child));
            links.push(((e[12] as usize) | vfe_high(e, 12, width), VfeLinkKind::Child));
        } else if e[0] == 3 {
            links.push(((e[15] as usize) | vfe_high(e, 15, width), VfeLinkKind::Child));
            links.push(((e[16] as usize) | vfe_high(e, 16, width), VfeLinkKind::Child));
            if (e[23] & VFE_CRITERION_EQUATION) != 0 {
                let crit = (e[11] as usize) | ((e[12] as usize) << 8);
                links.push((crit, VfeLinkKind::Criterion));
            }
        }
        for (x, kind) in links {
            if x != none {
                result.entry(x).or_default().push((i, kind));
            }
        }
    }
    Ok(result)
}

/// Indices of equations evaluated by `root` (next links, children, and criterion equations) in DFS walk order.
pub fn vfe_tree(
    blob: &[u8],
    base: usize,
    size: usize,
    width: usize,
    count: usize,
    root: usize,
) -> FormatResult<Vec<usize>> {
    let none = vfe_none_sentinel(width);
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(i) = pending.pop() {
        if seen.contains(&i) {
            continue;
        }
        if i >= count {
            return Err(FormatError::new("VFE tree link outside the equation table"));
        }
        seen.insert(i);
        order.push(i);
        let e = vfe_entry_slice(blob, base, size, width, i)?;
        let mut links = Vec::with_capacity(4);
        if e[0] != 0 {
            links.push(vfe_next(e, width));
        }
        if e[0] == 2 {
            links.push((e[11] as usize) | vfe_high(e, 11, width));
            links.push((e[12] as usize) | vfe_high(e, 12, width));
        } else if e[0] == 3 {
            links.push((e[15] as usize) | vfe_high(e, 15, width));
            links.push((e[16] as usize) | vfe_high(e, 16, width));
            if (e[23] & VFE_CRITERION_EQUATION) != 0 {
                links.push((e[11] as usize) | ((e[12] as usize) << 8));
            }
        }
        for x in links.into_iter().filter(|&x| x != none).rev() {
            pending.push(x);
        }
    }
    Ok(order)
}

/// Output clamp classification of a VFE equation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VfeClampState {
    /// Bytes 3..11 equal [`VFE_UNCLAMPED`].
    Unclamped,
    /// Finite clamp where `minimum == maximum` and the value is an exact whole uV.
    Pinned(f64),
    /// Any other clamp state.
    Other,
}

/// Classifies the output clamp at `at + 3..at + 11` of a VFE equation.
pub fn vfe_clamp_state(blob: &[u8], at: usize) -> VfeClampState {
    let Some(stop) = at.checked_add(11) else {
        return VfeClampState::Other;
    };
    if stop > blob.len() {
        return VfeClampState::Other;
    }
    if blob[at + 3..at + 11] == VFE_UNCLAMPED {
        return VfeClampState::Unclamped;
    }
    let lo = f32::from_le_bytes(blob[at + 3..at + 7].try_into().unwrap()) as f64;
    let hi = f32::from_le_bytes(blob[at + 7..at + 11].try_into().unwrap()) as f64;
    if lo.is_finite() && lo == hi && lo.trunc() == lo {
        return VfeClampState::Pinned(lo);
    }
    VfeClampState::Other
}

/// Computes `(lowest, highest)` float32-rounded value of the quadratic VFE equation at `at` over
/// its variable's stored range, or `None`.
pub fn quadratic_span(blob: &[u8], at: usize, variables: usize, variable_size: usize) -> Option<(f64, f64)> {
    if at.checked_add(23)? > blob.len() {
        return None;
    }
    let c0 = f32::from_le_bytes(blob[at + 11..at + 15].try_into().ok()?) as f64;
    let c1 = f32::from_le_bytes(blob[at + 15..at + 19].try_into().ok()?) as f64;
    let c2 = f32::from_le_bytes(blob[at + 19..at + 23].try_into().ok()?) as f64;
    let var_idx = blob[at + 1] as usize;
    let entry = variables.checked_add(variable_size.checked_mul(var_idx)?)?;
    if entry.checked_add(9)? > blob.len() {
        return None;
    }
    let lo = f32::from_le_bytes(blob[entry + 1..entry + 5].try_into().ok()?) as f64;
    let hi = f32::from_le_bytes(blob[entry + 5..entry + 9].try_into().ok()?) as f64;
    if ![c0, c1, c2, lo, hi].iter().all(|&x| x.is_finite() && x.abs() < 1e30) || lo > hi {
        return None;
    }
    let mut points = Vec::with_capacity(3);
    points.push(lo);
    points.push(hi);
    if c2 != 0.0 {
        let vertex = -c1 / (2.0 * c2);
        if lo < vertex && vertex < hi {
            points.push(vertex);
        }
    }
    let mut values = Vec::with_capacity(points.len());
    for x in points {
        let v = c0 + c1 * x + c2 * x * x;
        if !(v.is_finite() && v.abs() < 1e30) {
            return None;
        }
        values.push((v as f32) as f64);
    }
    let min_v = values.iter().copied().fold(values[0], py_min);
    let max_v = values.iter().copied().fold(values[0], py_max);
    Some((min_v, max_v))
}

/// Counts how many times each equation index is referenced in the VFE table.
pub fn vfe_reference_counts(
    blob: &[u8],
    base: usize,
    size: usize,
    width: usize,
    count: usize,
) -> FormatResult<BTreeMap<usize, usize>> {
    let refs = vfe_referrers(blob, base, size, width, count)?;
    Ok(refs.into_iter().map(|(index, who)| (index, who.len())).collect())
}

/// Located default GPC curve offset slot in the VFE table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpcCurveSlot {
    pub root: usize,
    pub root_offset: usize,
    pub var: u8,
    pub link_offsets: Vec<usize>,
    pub slot: usize,
    pub slot_offset: usize,
    pub size: usize,
    pub width: usize,
    pub current: i32,
}

/// Locates where a default GPC curve offset lives in the VFE table.
pub fn gpc_curve_slot(
    blob: &[u8],
    base: usize,
    size: usize,
    width: usize,
    count: usize,
    root: usize,
) -> FormatResult<GpcCurveSlot> {
    let none = vfe_none_sentinel(width);
    if root >= count {
        return Err(FormatError::new("GPC root outside the VFE table"));
    }
    let at = base + size * root;
    let e = vfe_entry_slice(blob, base, size, width, root)?;
    let refs = vfe_reference_counts(blob, base, size, width, count)?;
    if e[0] != 3 || (e[23] & 15) != 1 || refs.get(&root).copied().unwrap_or(0) != 0 {
        return Err(FormatError::new("unreviewed GPC root equation"));
    }
    let mut link_offsets = vec![at + 2];
    if width == 2 {
        link_offsets.push(at + 24);
    }
    let nxt = vfe_next(e, width);
    let (slot, current) = if nxt == none {
        let candidate = (0..count).find(|&i| blob[base + size * i] == 0);
        let free_bytes = vfe_free_slot(size);
        let Some(slot) = candidate else {
            return Err(FormatError::new("no clean free VFE slot for a GPC curve offset"));
        };
        if slot >= none
            || refs.get(&slot).copied().unwrap_or(0) != 0
            || blob[base + size * slot..base + size * slot + size] != free_bytes[..]
        {
            return Err(FormatError::new("no clean free VFE slot for a GPC curve offset"));
        }
        (slot, 0)
    } else {
        let slot = nxt;
        let s = if slot < count {
            vfe_entry_slice(blob, base, size, width, slot)?
        } else {
            &[]
        };
        let value = if s.len() == size {
            Some(f32::from_le_bytes(s[11..15].try_into().unwrap()))
        } else {
            None
        };
        let valid = match value {
            Some(v) => {
                s == vfe_constant_mhz(size, e[1], v).as_slice()
                    && refs.get(&slot).copied() == Some(1)
                    && v.is_finite()
                    && v.trunc() == v
                    && v.abs() <= GPC_CURVE_OFFSET_LIMIT as f32
                    && v != 0.0
            }
            None => false,
        };
        if !valid {
            return Err(FormatError::new(
                "the GPC root links an equation outside the reviewed offset shape",
            ));
        }
        (slot, value.unwrap() as i32)
    };
    Ok(GpcCurveSlot {
        root,
        root_offset: at,
        var: e[1],
        link_offsets,
        slot,
        slot_offset: base + size * slot,
        size,
        width,
        current,
    })
}

/// Stored 3-point curve of a fan policy entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanCurve {
    pub curve_levels: [u8; 3],
    pub curve_points: [(u16, u16); 3],
}

/// Reads the stored fan curve of the fan policy entry at `at`.
pub fn fan_curve(blob: &[u8], at: usize) -> FormatResult<FanCurve> {
    let levels_at = at
        .checked_add(14)
        .ok_or_else(|| FormatError::new(format!("read outside image at {at:#x} (3 bytes)")))?;
    let curve_levels = read_array::<3>(blob, levels_at)?;
    let mut curve_points = [(0u16, 0u16); 3];
    for (k, slot) in curve_points.iter_mut().enumerate() {
        let p_at = at
            .checked_add(18 + 4 * k)
            .ok_or_else(|| FormatError::new(format!("read outside image at {at:#x} (4 bytes)")))?;
        let raw = read_bytes(blob, p_at, 4)?;
        let temp = u16::from_le_bytes([raw[0], raw[1]]);
        let rpm = u16::from_le_bytes([raw[2], raw[3]]);
        *slot = (temp, rpm);
    }
    Ok(FanCurve {
        curve_levels,
        curve_points,
    })
}

#[inline]
fn py_min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

#[inline]
fn py_max(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

/// Computes `(lowest, highest)` uV of the VFE equation list at `index`, or `None` when unbounded.
pub fn vfe_range(
    blob: &[u8],
    base: usize,
    size: usize,
    width: usize,
    count: usize,
    index: usize,
) -> Option<(f64, f64)> {
    vfe_range_with(blob, base, size, width, count, index, &[], false, None)
}

/// Full variant of [`vfe_range`] supporting initial `seen` indices, `clamped_children`, and `variables`.
#[allow(clippy::too_many_arguments)]
pub fn vfe_range_with(
    blob: &[u8],
    base: usize,
    size: usize,
    width: usize,
    count: usize,
    index: usize,
    seen: &[usize],
    clamped_children: bool,
    variables: Option<&BTreeMap<u8, f64>>,
) -> Option<(f64, f64)> {
    let initial_seen: BTreeSet<usize> = seen.iter().copied().collect();
    let span = vfe_span(
        blob,
        base,
        size,
        width,
        count,
        index,
        initial_seen,
        clamped_children,
        variables,
    )?;
    if span.0.is_finite() && span.1.is_finite() {
        Some(span)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn vfe_span(
    blob: &[u8],
    base: usize,
    size: usize,
    width: usize,
    count: usize,
    mut index: usize,
    mut seen: BTreeSet<usize>,
    clamped_children: bool,
    variables: Option<&BTreeMap<u8, f64>>,
) -> Option<(f64, f64)> {
    let none = vfe_none_sentinel(width);
    let min_size = if width == 2 { 25 } else { 24 };
    if size < min_size {
        return None;
    }
    let mut low = 0.0f64;
    let mut high = 0.0f64;
    while index != none {
        if index >= count || seen.contains(&index) {
            return None;
        }
        seen.insert(index);
        let start = base.checked_add(size.checked_mul(index)?)?;
        let stop = start.checked_add(size)?;
        if stop > blob.len() {
            return None;
        }
        let e = &blob[start..stop];
        let lo = f32::from_le_bytes(e[3..7].try_into().ok()?) as f64;
        let hi = f32::from_le_bytes(e[7..11].try_into().ok()?) as f64;
        let c0 = f32::from_le_bytes(e[11..15].try_into().ok()?) as f64;
        let c1 = f32::from_le_bytes(e[15..19].try_into().ok()?) as f64;
        let c2 = f32::from_le_bytes(e[19..23].try_into().ok()?) as f64;
        if (e[23] & 15) != 2 || lo.is_nan() || hi.is_nan() || lo > hi {
            return None;
        }
        let span = if e[0] == 1 && variables.is_some_and(|vars| vars.contains_key(&e[1])) {
            let x = variables.unwrap()[&e[1]];
            let val = c0 + c1 * x + c2 * x * x;
            (val, val)
        } else if e[0] == 1 || e[0] == 7 {
            let constant = e[0] == 1 && c1.abs() < VFE_RESIDUE && c2.abs() < VFE_RESIDUE;
            if constant {
                (c0, c0)
            } else {
                (f64::NEG_INFINITY, f64::INFINITY)
            }
        } else if e[0] == 2 || e[0] == 3 {
            let (k0, k1) = if e[0] == 2 { (11, 12) } else { (15, 16) };
            let i0 = (e[k0] as usize) | vfe_high(e, k0, width);
            let i1 = (e[k1] as usize) | vfe_high(e, k1, width);
            let child0 = vfe_span(
                blob,
                base,
                size,
                width,
                count,
                i0,
                seen.clone(),
                clamped_children,
                variables,
            )?;
            let child1 = vfe_span(
                blob,
                base,
                size,
                width,
                count,
                i1,
                seen.clone(),
                clamped_children,
                variables,
            )?;
            if !clamped_children
                && !(child0.0.is_finite() && child0.1.is_finite() && child1.0.is_finite() && child1.1.is_finite())
            {
                return None;
            }
            (py_min(child0.0, child1.0), py_max(child0.1, child1.1))
        } else {
            return None;
        };
        let lo = if lo.abs() < 1e30 {
            lo
        } else {
            f64::INFINITY.copysign(lo)
        };
        let hi = if hi.abs() < 1e30 {
            hi
        } else {
            f64::INFINITY.copysign(hi)
        };
        low += py_min(py_max(span.0, lo), hi);
        high += py_max(py_min(span.1, hi), lo);
        index = vfe_next(e, width);
    }
    Some((low, high))
}

/// One scanned PCI (`PCIR`) or extended (`NPDS`) ROM image header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageEntry {
    pub start: usize,
    pub end: usize,
    pub size: usize,
    pub vendor: u16,
    pub device: u16,
    #[serde(rename = "type")]
    pub image_type: u8,
    pub last: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pcir: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npds: Option<usize>,
}

/// Structural boundary issue reported by [`scan_images`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanIssue {
    pub code: String,
    pub offset: usize,
}

/// Output of [`scan_images`]: PCI images, extended NPDS images, and boundary diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
    pub pci: Vec<ImageEntry>,
    pub extended: Vec<ImageEntry>,
    pub issues: Vec<ScanIssue>,
}

/// Scans `blob` on 512-byte boundaries for `PCIR` (`0x55 0xAA`) and `NPDS` (`VN`) ROM images.
pub fn scan_images(blob: &[u8]) -> ScanResult {
    let mut pci = Vec::new();
    let mut extended = Vec::new();
    let mut issues = Vec::new();

    let mut start = 0usize;
    while start + 0x1A <= blob.len() {
        let sig = &blob[start..start + 2];
        let magic: &[u8; 4] = if sig == [0x55, 0xAA] {
            b"PCIR"
        } else if sig == b"VN" {
            b"NPDS"
        } else {
            start += 512;
            continue;
        };

        let rel = u16::from_le_bytes([blob[start + 0x18], blob[start + 0x19]]) as usize;
        let header = start + rel;
        let magic_ok = header
            .checked_add(4)
            .and_then(|end| blob.get(header..end))
            .is_some_and(|slice| slice == magic);
        if !magic_ok {
            start += 512;
            continue;
        }
        if header < start + 0x1A || header.checked_add(0x18).is_none_or(|e| e > blob.len()) {
            issues.push(ScanIssue {
                code: "INVALID_IMAGE_HEADER".to_string(),
                offset: start,
            });
            start += 512;
            continue;
        }
        let vendor = u16::from_le_bytes([blob[header + 4], blob[header + 5]]);
        let device = u16::from_le_bytes([blob[header + 6], blob[header + 7]]);
        let header_size = u16::from_le_bytes([blob[header + 10], blob[header + 11]]) as usize;
        let size = (u16::from_le_bytes([blob[header + 0x10], blob[header + 0x11]]) as usize) * 512;
        let end = start + size;
        if header_size < 0x18 || size == 0 || end > blob.len() || header + header_size > end {
            issues.push(ScanIssue {
                code: "TRUNCATED_IMAGE".to_string(),
                offset: start,
            });
            start += 512;
            continue;
        }
        let is_pcir = magic == b"PCIR";
        let entry = ImageEntry {
            start,
            end,
            size,
            vendor,
            device,
            image_type: blob[header + 0x14],
            last: (blob[header + 0x15] & 0x80) != 0,
            pcir: if is_pcir { Some(header) } else { None },
            npds: if is_pcir { None } else { Some(header) },
        };
        if is_pcir {
            pci.push(entry);
        } else {
            extended.push(entry);
        }
        start += 512;
    }

    let mut ordered: Vec<&ImageEntry> = pci.iter().chain(extended.iter()).collect();
    ordered.sort_by_key(|p| p.start);
    for pair in ordered.windows(2) {
        if pair[0].end > pair[1].start {
            issues.push(ScanIssue {
                code: "OVERLAPPING_IMAGES".to_string(),
                offset: pair[1].start,
            });
        }
    }

    ScanResult { pci, extended, issues }
}

/// Offset of the NPDE header after an image's NPDS (16-byte aligned) when it holds a last-image byte.
pub fn npde(blob: &[u8], image: &ImageEntry) -> Option<usize> {
    let header = image.npds?;
    let npds_len = u16::from_le_bytes(blob.get(header + 0x0A..header + 0x0C)?.try_into().ok()?) as usize;
    let at = header.checked_add(npds_len)?.checked_add(0xF)? & !0xF;
    let end_0b = at.checked_add(0x0B)?;
    if blob.get(at..at.checked_add(4)?) != Some(b"NPDE") || end_0b > image.end || end_0b > blob.len() {
        return None;
    }
    let rev = u16::from_le_bytes([blob[at + 4], blob[at + 5]]);
    let len = u16::from_le_bytes([blob[at + 6], blob[at + 7]]);
    if (rev != 0x100 && rev != 0x101) || len < 0x0B {
        return None;
    }
    Some(at)
}

/// One parsed BIT token entry from a legacy x86 image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BitToken {
    pub version: u8,
    pub size: usize,
    pub data: usize,
}

const BIT_SIGNATURE: &[u8; 6] = b"\xFF\xB8BIT\x00";

/// Parses the unique BIT structure inside `legacy`, validating dimensions, checksum, and token bounds.
pub fn parse_bit(blob: &[u8], legacy: &ImageEntry) -> FormatResult<BTreeMap<char, BitToken>> {
    let start = legacy.start;
    let end = legacy.end;
    if start > end || end > blob.len() {
        return Err(FormatError::new("legacy image outside blob"));
    }
    let mut cursor = start;
    let mut candidates: Vec<BTreeMap<char, BitToken>> = Vec::new();
    while cursor + BIT_SIGNATURE.len() <= end {
        let Some(rel) = blob[cursor..end]
            .windows(BIT_SIGNATURE.len())
            .position(|w| w == BIT_SIGNATURE)
        else {
            break;
        };
        let at = cursor + rel;
        if at + 12 > end {
            return Err(FormatError::new("truncated BIT header"));
        }
        let hs = blob[at + 8] as usize;
        let ts = blob[at + 9] as usize;
        let count = blob[at + 10] as usize;
        if hs < 12 || ts < 6 || count == 0 || at + hs + ts * count > end {
            return Err(FormatError::new("invalid BIT dimensions"));
        }
        let sum = blob[at..at + hs].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        if sum != 0 {
            return Err(FormatError::new("BIT header checksum failed"));
        }
        let mut tokens = BTreeMap::new();
        for i in 0..count {
            let entry_at = at + hs + i * ts;
            let raw = read_bytes_bounded(blob, entry_at, 6, Some(end))?;
            let tid = raw[0];
            let version = raw[1];
            let size = u16::from_le_bytes([raw[2], raw[3]]) as usize;
            let pointer = u16::from_le_bytes([raw[4], raw[5]]) as usize;
            let key = tid as char;
            if tokens.contains_key(&key) {
                return Err(FormatError::new("duplicate BIT token ID"));
            }
            if pointer + size > legacy.size {
                return Err(FormatError::new("BIT token points outside legacy image"));
            }
            tokens.insert(
                key,
                BitToken {
                    version,
                    size,
                    data: start + pointer,
                },
            );
        }
        candidates.push(tokens);
        cursor = at + 1;
    }
    if candidates.len() != 1 {
        return Err(FormatError::new(format!(
            "expected one BIT, found {}",
            candidates.len()
        )));
    }
    Ok(candidates.pop().unwrap())
}

/// Selects contiguous legacy / EFI / NPDS data chains; all bounds derive from headers.
pub fn image_chains(
    blob: &[u8],
    pci: &[ImageEntry],
    extended: &[ImageEntry],
    family: Option<Family>,
) -> FormatResult<Vec<Vec<ImageEntry>>> {
    let mut by_start: BTreeMap<usize, &ImageEntry> = BTreeMap::new();
    for entry in pci.iter().chain(extended.iter()) {
        by_start.insert(entry.start, entry);
    }

    let efi_less_allowed = matches!(family, Some(Family::Ampere | Family::Turing | Family::Ada));
    let is_ampere = family == Some(Family::Ampere);
    let is_turing = family == Some(Family::Turing);

    let mut chains = Vec::new();
    for legacy in pci {
        if legacy.vendor != 0x10DE || legacy.image_type != 0 {
            continue;
        }
        let efi = by_start.get(&legacy.end).copied();
        let (mut images, mut cursor) =
            if efi_less_allowed && legacy.last && efi.is_some_and(|e| e.image_type == 0xE0 && e.npds.is_some()) {
                (vec![legacy.clone()], legacy.end)
            } else {
                let Some(efi) = efi.filter(|e| e.image_type == 3 && e.pcir.is_some()) else {
                    return Err(FormatError::new("legacy image lacks a contiguous EFI image"));
                };
                let id_ok = matches!((efi.vendor, efi.device), (0, 0) | (0x10DE, 0))
                    || (efi.vendor == 0x10DE && efi.device == legacy.device);
                if !id_ok {
                    return Err(FormatError::new("EFI image PCI identity disagrees with legacy image"));
                }
                (vec![legacy.clone(), efi.clone()], efi.end)
            };

        let legacy_chip = legacy.device & 0xFF80;
        let chip_matches = |dev: u16| -> bool {
            let c = dev & 0xFF80;
            c == legacy_chip || (is_ampere && c == 0x2200)
        };

        let first = images.len();
        while let Some(&image) = by_start.get(&cursor) {
            if image.image_type != 0xE0 || image.npds.is_none() || image.vendor != 0x10DE {
                break;
            }
            if !chip_matches(image.device)
                || (is_ampere && images.len() > first && image.device != images[first].device)
            {
                return Err(FormatError::new("NPDS chip identity disagrees with legacy image"));
            }
            images.push(image.clone());
            cursor = image.end;
            if image.last {
                break;
            }
        }

        if is_turing && images.len() > first && !images.last().unwrap().last {
            if let Some(&tail) = by_start.get(&cursor) {
                if tail.image_type == 0x70
                    && tail.npds.is_some()
                    && tail.vendor == 0x10DE
                    && tail.last
                    && (tail.device == 0 || chip_matches(tail.device))
                {
                    let at = npde(blob, images.last().unwrap());
                    if at.is_none_or(|pos| (blob[pos + 0x0A] & 0x80) == 0) {
                        images.push(tail.clone());
                    }
                }
            }
        }

        if images.len() == first || !images.last().unwrap().last {
            return Err(FormatError::new("NPDS data chain lacks a complete last image"));
        }
        chains.push(images);
    }

    Ok(chains)
}
