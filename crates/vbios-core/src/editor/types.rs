//! Core types for the offline VBIOS editor engine, field descriptors, bindings, registry, and save outputs.

use crate::errors::{VbiosError, VbiosResult};
use crate::rom::image::{BiosImage, RomBackend};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Map of requested field keys to JSON values, preserving insertion order.
pub type FieldChanges = Map<String, Value>;

/// One `(decoded_value, chunks_per_offset)` entry for a layout-backed field binding.
pub type LayoutEntry = (i64, Vec<Vec<u8>>);

/// One `(byte_offset, raw_bytes)` companion write.
pub type CompanionWrite = (usize, Vec<u8>);

/// One `(optional_decoded_value_key, writes)` entry for a companion-backed field binding.
///
/// `Some(value)` matches that exact decoded stored integer; `None` is the default fallback set.
pub type CompanionEntry = (Option<i64>, Vec<CompanionWrite>);

/// Binary storage encoding for a field binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Encoding {
    /// No storage encoding (read-only or unvalidated field).
    #[default]
    #[serde(rename = "")]
    None,
    /// `<B`: unsigned 8-bit integer (1 byte).
    #[serde(rename = "<B")]
    U8,
    /// `<H`: unsigned 16-bit little-endian integer (2 bytes).
    #[serde(rename = "<H")]
    U16,
    /// `<h`: signed 16-bit little-endian integer (2 bytes).
    #[serde(rename = "<h")]
    I16,
    /// `<I`: unsigned 32-bit little-endian integer (4 bytes).
    #[serde(rename = "<I")]
    U32,
    /// `<i`: signed 32-bit little-endian integer (4 bytes).
    #[serde(rename = "<i")]
    I32,
    /// `<f`: IEEE-754 32-bit little-endian float (4 bytes).
    #[serde(rename = "<f")]
    F32,
    /// `<xi`: 1 pad byte followed by signed 32-bit little-endian integer (5 bytes; factory clock records).
    #[serde(rename = "<xi")]
    PadI32,
}

impl Encoding {
    /// Canonical `struct`-compatible format string matching schema-v1 metadata.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::U8 => "<B",
            Self::U16 => "<H",
            Self::I16 => "<h",
            Self::U32 => "<I",
            Self::I32 => "<i",
            Self::F32 => "<f",
            Self::PadI32 => "<xi",
        }
    }

    /// Parses a `struct`-style encoding string.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "" => Some(Self::None),
            "<B" => Some(Self::U8),
            "<H" => Some(Self::U16),
            "<h" => Some(Self::I16),
            "<I" => Some(Self::U32),
            "<i" => Some(Self::I32),
            "<f" => Some(Self::F32),
            "<xi" => Some(Self::PadI32),
            _ => None,
        }
    }

    /// Returns `true` when no encoding is attached (`Encoding::None`).
    pub const fn is_empty(self) -> bool {
        matches!(self, Self::None)
    }

    /// Byte width of one encoded element (`struct.calcsize(encoding)`).
    pub const fn byte_size(self) -> usize {
        match self {
            Self::None => 0,
            Self::U8 => 1,
            Self::U16 | Self::I16 => 2,
            Self::U32 | Self::I32 | Self::F32 => 4,
            Self::PadI32 => 5,
        }
    }

    /// Signedness reported in `unit_metadata.storage_signed`.
    pub const fn is_signed(self) -> Option<bool> {
        match self {
            Self::None => None,
            Self::U8 | Self::U16 | Self::U32 => Some(false),
            Self::I16 | Self::I32 | Self::F32 | Self::PadI32 => Some(true),
        }
    }

    /// Packs an exact integer stored value into bytes, verifying fit and exact round-trip.
    pub fn pack_i64(self, value: i64) -> Result<(Vec<u8>, StoredValue), PackError> {
        match self {
            Self::None => Err(PackError::Overflow),
            Self::U8 => u8::try_from(value)
                .map(|v| (vec![v], StoredValue::Int(i64::from(v))))
                .map_err(|_| PackError::Overflow),
            Self::U16 => u16::try_from(value)
                .map(|v| (v.to_le_bytes().to_vec(), StoredValue::Int(i64::from(v))))
                .map_err(|_| PackError::Overflow),
            Self::I16 => i16::try_from(value)
                .map(|v| (v.to_le_bytes().to_vec(), StoredValue::Int(i64::from(v))))
                .map_err(|_| PackError::Overflow),
            Self::U32 => u32::try_from(value)
                .map(|v| (v.to_le_bytes().to_vec(), StoredValue::Int(i64::from(v))))
                .map_err(|_| PackError::Overflow),
            Self::I32 => i32::try_from(value)
                .map(|v| (v.to_le_bytes().to_vec(), StoredValue::Int(i64::from(v))))
                .map_err(|_| PackError::Overflow),
            Self::PadI32 => i32::try_from(value)
                .map(|v| {
                    let b = v.to_le_bytes();
                    (vec![0, b[0], b[1], b[2], b[3]], StoredValue::Int(i64::from(v)))
                })
                .map_err(|_| PackError::Overflow),
            Self::F32 => {
                let f = value as f32;
                if !f.is_finite() {
                    return Err(PackError::Overflow);
                }
                let exact = if value.abs() <= (1i64 << 53) {
                    f64::from(f) == (value as f64)
                } else {
                    (f as i128) == i128::from(value)
                };
                if !exact {
                    return Err(PackError::Inexact);
                }
                Ok((f.to_le_bytes().to_vec(), StoredValue::Float(f)))
            }
        }
    }

    /// Packs a [`StoredValue`] into raw little-endian bytes.
    pub fn pack_stored(self, value: StoredValue) -> Result<Vec<u8>, PackError> {
        match (self, value) {
            (Self::F32, StoredValue::Float(f)) => {
                if !f.is_finite() {
                    return Err(PackError::Overflow);
                }
                Ok(f.to_le_bytes().to_vec())
            }
            (enc, StoredValue::Int(n)) => enc.pack_i64(n).map(|(bytes, _)| bytes),
            (enc, StoredValue::Float(f)) => {
                let n = StoredValue::Float(f).as_exact_i64().ok_or(PackError::Inexact)?;
                enc.pack_i64(n).map(|(bytes, _)| bytes)
            }
        }
    }

    /// Unpacks one encoded value from `bytes[..self.byte_size()]`.
    pub fn unpack(self, bytes: &[u8]) -> Option<StoredValue> {
        let size = self.byte_size();
        if size == 0 || bytes.len() < size {
            return None;
        }
        match self {
            Self::None => None,
            Self::U8 => Some(StoredValue::Int(i64::from(bytes[0]))),
            Self::U16 => Some(StoredValue::Int(i64::from(u16::from_le_bytes([bytes[0], bytes[1]])))),
            Self::I16 => Some(StoredValue::Int(i64::from(i16::from_le_bytes([bytes[0], bytes[1]])))),
            Self::U32 => Some(StoredValue::Int(i64::from(u32::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3],
            ])))),
            Self::I32 => Some(StoredValue::Int(i64::from(i32::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3],
            ])))),
            Self::PadI32 => Some(StoredValue::Int(i64::from(i32::from_le_bytes([
                bytes[1], bytes[2], bytes[3], bytes[4],
            ])))),
            Self::F32 => Some(StoredValue::Float(f32::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3],
            ]))),
        }
    }
}

impl fmt::Display for Encoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Failure kind returned by [`Encoding::pack_i64`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackError {
    Overflow,
    Inexact,
}

/// A decoded value in raw stored table units (either integer or IEEE-754 float32).
#[derive(Debug, Clone, Copy)]
pub enum StoredValue {
    Int(i64),
    Float(f32),
}

impl StoredValue {
    /// Returns the exact integer value when representable as `i64`.
    pub fn as_exact_i64(self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(n),
            Self::Float(f) => {
                if !f.is_finite() || f.fract() != 0.0 {
                    return None;
                }
                let d = f64::from(f);
                if d < (i64::MIN as f64) || d >= 9_223_372_036_854_775_808.0 {
                    return None;
                }
                Some(d as i64)
            }
        }
    }

    /// Converts to `f64` for numeric ordering comparisons.
    pub fn as_f64(self) -> f64 {
        match self {
            Self::Int(n) => n as f64,
            Self::Float(f) => f64::from(f),
        }
    }

    /// Converts to a JSON number (`Value::Number`), failing if non-finite.
    pub fn to_json_value(self) -> VbiosResult<Value> {
        match self {
            Self::Int(n) => Ok(Value::from(n)),
            Self::Float(f) => serde_json::Number::from_f64(f64::from(f))
                .map(Value::Number)
                .ok_or_else(|| VbiosError::new("INVALID_VALUE", "non-finite float cannot be represented in JSON")),
        }
    }

    /// Exact numeric equality matching Python `int`/`float` value comparison.
    pub fn value_eq(self, other: Self) -> bool {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::Int(a), Self::Float(b)) | (Self::Float(b), Self::Int(a)) => Self::Float(b).as_exact_i64() == Some(a),
        }
    }

    /// Numeric greater-than comparison.
    pub fn value_gt(self, other: Self) -> bool {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a > b,
            _ => self.as_f64() > other.as_f64(),
        }
    }

    /// Minimum of two stored values.
    pub fn value_min(self, other: Self) -> Self {
        if self.value_gt(other) {
            other
        } else {
            self
        }
    }
}

impl fmt::Display for StoredValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int(n) => write!(f, "{n}"),
            Self::Float(v) => write!(f, "{v}"),
        }
    }
}

impl PartialEq for StoredValue {
    fn eq(&self, other: &Self) -> bool {
        self.value_eq(*other)
    }
}

/// Bounds metadata carried inside [`FieldDescriptor::bounds`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldBounds {
    pub minimum: Option<Value>,
    pub maximum: Option<Value>,
    pub kind: String,
    pub hardware_safe_maximum: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding_minimum: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding_maximum: Option<Value>,
}

/// Offline VBIOS writability capability metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VbiosFieldCapability {
    pub writable: String,
    pub persistence: String,
    pub effect: String,
}

/// Runtime GPU capability placeholder metadata (offline editor performs zero GPU queries).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntimeFieldCapability {
    pub writable: String,
    pub persistence: String,
    pub applied: String,
    pub evaluated_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<Value>,
}

/// Combined VBIOS and runtime capability metadata on a [`FieldDescriptor`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldCapability {
    pub vbios: VbiosFieldCapability,
    pub runtime: RuntimeFieldCapability,
}

/// Storage unit and encoding metadata on a [`FieldDescriptor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitMetadata {
    pub symbol: String,
    pub stored_symbol: Option<String>,
    pub storage_encoding: Option<String>,
    pub storage_signed: Option<bool>,
}

/// Schema version and format variant metadata on a [`FieldDescriptor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionMetadata {
    pub schema_version: u32,
    pub format_variant: Option<String>,
}

/// Switch dependency (`depends_on`) gating edits to a dependent field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldDependency {
    pub field: String,
    pub value: Value,
}

/// Typed schema-v1 descriptor for one inspected VBIOS field.
#[derive(Debug, Clone, Deserialize)]
pub struct FieldDescriptor {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub field_type: String,
    pub units: String,
    pub current: Option<Value>,
    pub bounds: FieldBounds,
    pub editable: bool,
    pub capability_status: String,
    pub evidence: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordering_group: Option<String>,
    pub capability: FieldCapability,
    pub unit_metadata: UnitMetadata,
    pub value_semantics: String,
    pub version_metadata: VersionMetadata,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_units: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experimental: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opt_in: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<FieldDependency>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias_of: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
    /// Preserves insertion order of extra/keyword descriptor keys to match Python `field(..., **extra)`.
    #[serde(skip)]
    extra_order: Vec<String>,
}

impl PartialEq for FieldDescriptor {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
            && self.label == other.label
            && self.field_type == other.field_type
            && self.units == other.units
            && self.current == other.current
            && self.bounds == other.bounds
            && self.editable == other.editable
            && self.capability_status == other.capability_status
            && self.evidence == other.evidence
            && self.ordering_group == other.ordering_group
            && self.capability == other.capability
            && self.unit_metadata == other.unit_metadata
            && self.value_semantics == other.value_semantics
            && self.version_metadata == other.version_metadata
            && self.reason == other.reason
            && self.stored_units == other.stored_units
            && self.experimental == other.experimental
            && self.opt_in == other.opt_in
            && self.depends_on == other.depends_on
            && self.section == other.section
            && self.alias_of == other.alias_of
            && self.extra == other.extra
    }
}

impl Serialize for FieldDescriptor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        use std::collections::BTreeSet;

        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("key", &self.key)?;
        map.serialize_entry("label", &self.label)?;
        map.serialize_entry("type", &self.field_type)?;
        map.serialize_entry("units", &self.units)?;
        map.serialize_entry("current", &self.current)?;
        map.serialize_entry("bounds", &self.bounds)?;
        map.serialize_entry("editable", &self.editable)?;
        map.serialize_entry("capability_status", &self.capability_status)?;
        map.serialize_entry("evidence", &self.evidence)?;

        let mut emitted_value_semantics = false;
        let mut emitted_version_metadata = false;
        let mut emitted_experimental = false;
        let mut emitted_opt_in = false;
        let mut emitted_depends_on = false;
        let mut emitted_section = false;
        let mut emitted_alias_of = false;
        let mut emitted_extra: BTreeSet<&str> = BTreeSet::new();

        for k in &self.extra_order {
            match k.as_str() {
                "value_semantics" if !emitted_value_semantics => {
                    map.serialize_entry("value_semantics", &self.value_semantics)?;
                    emitted_value_semantics = true;
                }
                "version_metadata" if !emitted_version_metadata => {
                    map.serialize_entry("version_metadata", &self.version_metadata)?;
                    emitted_version_metadata = true;
                }
                "experimental" if !emitted_experimental => {
                    if let Some(v) = &self.experimental {
                        map.serialize_entry("experimental", v)?;
                        emitted_experimental = true;
                    }
                }
                "opt_in" if !emitted_opt_in => {
                    if let Some(v) = &self.opt_in {
                        map.serialize_entry("opt_in", v)?;
                        emitted_opt_in = true;
                    }
                }
                "depends_on" if !emitted_depends_on => {
                    if let Some(v) = &self.depends_on {
                        map.serialize_entry("depends_on", v)?;
                        emitted_depends_on = true;
                    }
                }
                "section" if !emitted_section => {
                    if let Some(v) = &self.section {
                        map.serialize_entry("section", v)?;
                        emitted_section = true;
                    }
                }
                "alias_of" if !emitted_alias_of => {
                    if let Some(v) = &self.alias_of {
                        map.serialize_entry("alias_of", v)?;
                        emitted_alias_of = true;
                    }
                }
                other => {
                    if !emitted_extra.contains(other) {
                        if let Some(v) = self.extra.get(other) {
                            map.serialize_entry(other, v)?;
                            emitted_extra.insert(other);
                        }
                    }
                }
            }
        }
        if !emitted_experimental {
            if let Some(v) = &self.experimental {
                map.serialize_entry("experimental", v)?;
            }
        }
        if !emitted_opt_in {
            if let Some(v) = &self.opt_in {
                map.serialize_entry("opt_in", v)?;
            }
        }
        if !emitted_depends_on {
            if let Some(v) = &self.depends_on {
                map.serialize_entry("depends_on", v)?;
            }
        }
        if !emitted_section {
            if let Some(v) = &self.section {
                map.serialize_entry("section", v)?;
            }
        }
        if !emitted_alias_of {
            if let Some(v) = &self.alias_of {
                map.serialize_entry("alias_of", v)?;
            }
        }
        for (k, v) in &self.extra {
            if !emitted_extra.contains(k.as_str()) {
                map.serialize_entry(k, v)?;
            }
        }

        if let Some(v) = &self.ordering_group {
            map.serialize_entry("ordering_group", v)?;
        }
        map.serialize_entry("capability", &self.capability)?;
        map.serialize_entry("unit_metadata", &self.unit_metadata)?;
        if !emitted_value_semantics {
            map.serialize_entry("value_semantics", &self.value_semantics)?;
        }
        if !emitted_version_metadata {
            map.serialize_entry("version_metadata", &self.version_metadata)?;
        }
        if let Some(v) = &self.reason {
            map.serialize_entry("reason", v)?;
        }
        if let Some(v) = &self.stored_units {
            map.serialize_entry("stored_units", v)?;
        }
        map.end()
    }
}

impl FieldDescriptor {
    /// Serializes this descriptor to a schema-v1 [`serde_json::Value`].
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("FieldDescriptor serialization cannot fail")
    }

    /// Looks up an extra metadata field by name.
    pub fn extra_get(&self, key: &str) -> Option<&Value> {
        self.extra.get(key)
    }

    /// Looks up an extra string metadata field.
    pub fn extra_str(&self, key: &str) -> Option<&str> {
        self.extra.get(key).and_then(Value::as_str)
    }

    /// Looks up an extra `usize` metadata field.
    pub fn extra_usize(&self, key: &str) -> Option<usize> {
        self.extra.get(key).and_then(Value::as_u64).map(|v| v as usize)
    }

    /// Extracts `policy_indices` as `Vec<usize>` when present in `extra`.
    pub fn policy_indices(&self) -> Vec<usize> {
        self.extra_usize_list("policy_indices")
    }

    /// Extracts `rated_policy_indices` as `Vec<usize>` when present in `extra`.
    pub fn rated_policy_indices(&self) -> Vec<usize> {
        self.extra_usize_list("rated_policy_indices")
    }

    fn extra_usize_list(&self, key: &str) -> Vec<usize> {
        self.extra
            .get(key)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|v| v.as_u64().map(|n| n as usize)).collect())
            .unwrap_or_default()
    }
}

/// Complete binding pairing a [`FieldDescriptor`] with its ROM write locations and encoding rules.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldBinding {
    pub descriptor: FieldDescriptor,
    pub offsets: Vec<usize>,
    pub encoding: Encoding,
    pub scale: Decimal,
    /// Optional per-value byte layouts for fields whose stored form differs per offset.
    pub layout: Vec<LayoutEntry>,
    /// Optional companion raw-byte writes paired with specific decoded values (or `None` as default).
    pub companion: Vec<CompanionEntry>,
    /// Optional offsets that follow raises above `offsets[0]` and are capped by lowers (lower sense levels).
    pub followers: Vec<usize>,
    /// Optional offsets that are only capped by lowers and never raised.
    pub capped: Vec<usize>,
}

/// Alias matching Python's `Binding` name.
pub type Binding = FieldBinding;

impl FieldBinding {
    /// Returns `true` when two bindings declare identical write mechanics (ignoring descriptor prose).
    pub fn same_mechanics(&self, other: &Self) -> bool {
        self.offsets == other.offsets
            && self.encoding == other.encoding
            && self.scale == other.scale
            && self.layout == other.layout
            && self.companion == other.companion
            && self.followers == other.followers
            && self.capped == other.capped
    }

    /// Looks up the layout chunk vector for `decoded_value`.
    pub fn layout_for(&self, decoded_value: i64) -> Option<&[Vec<u8>]> {
        self.layout
            .iter()
            .rev()
            .find(|(v, _)| *v == decoded_value)
            .map(|(_, chunks)| chunks.as_slice())
    }

    /// Looks up the companion write slice for `decoded_value`, falling back to the `None` default entry.
    pub fn companion_for(&self, decoded_value: Option<i64>) -> &[CompanionWrite] {
        if let Some(val) = decoded_value {
            if let Some((_, writes)) = self.companion.iter().rev().find(|(k, _)| *k == Some(val)) {
                return writes.as_slice();
            }
        }
        self.companion
            .iter()
            .rev()
            .find(|(k, _)| k.is_none())
            .map(|(_, writes)| writes.as_slice())
            .unwrap_or(&[])
    }
}

/// Ergonomic builder matching Python `registry.field(...)` semantics 1:1.
#[derive(Debug, Clone)]
pub struct FieldBuilder {
    key: String,
    label: String,
    field_type: String,
    units: String,
    current: Option<Value>,
    minimum: Option<Value>,
    maximum: Option<Value>,
    editable: bool,
    evidence: Vec<Value>,
    offsets: Vec<usize>,
    encoding: Encoding,
    scale: Decimal,
    reason: Option<String>,
    stored_units: Option<String>,
    writable_status: Option<String>,
    ordering_group: Option<String>,
    encoding_bounds: Option<(Value, Value)>,
    layout: Vec<LayoutEntry>,
    companion: Vec<CompanionEntry>,
    followers: Vec<usize>,
    capped: Vec<usize>,
    value_semantics: Option<String>,
    version_metadata: Option<VersionMetadata>,
    experimental: Option<bool>,
    opt_in: Option<bool>,
    depends_on: Option<FieldDependency>,
    section: Option<String>,
    alias_of: Option<String>,
    extra: BTreeMap<String, Value>,
    extra_order: Vec<String>,
}

impl FieldBuilder {
    fn record_extra_key(&mut self, key: &str) {
        if !self.extra_order.iter().any(|k| k == key) {
            self.extra_order.push(key.to_string());
        }
    }

    /// Starts a new [`FieldBuilder`] with required identity and unit fields.
    pub fn new(key: impl Into<String>, label: impl Into<String>, units: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            field_type: "number".to_string(),
            units: units.into(),
            current: None,
            minimum: None,
            maximum: None,
            editable: false,
            evidence: Vec::new(),
            offsets: Vec::new(),
            encoding: Encoding::None,
            scale: Decimal::ONE,
            reason: None,
            stored_units: None,
            writable_status: None,
            ordering_group: None,
            encoding_bounds: None,
            layout: Vec::new(),
            companion: Vec::new(),
            followers: Vec::new(),
            capped: Vec::new(),
            value_semantics: None,
            version_metadata: None,
            experimental: None,
            opt_in: None,
            depends_on: None,
            section: None,
            alias_of: None,
            extra: BTreeMap::new(),
            extra_order: Vec::new(),
        }
    }

    /// Overrides the JSON `type` attribute (defaults to `"number"`).
    pub fn field_type(mut self, field_type: impl Into<String>) -> Self {
        self.field_type = field_type.into();
        self
    }

    /// Sets `current` from an optional JSON value.
    pub fn current_value(mut self, current: Option<Value>) -> Self {
        self.current = current;
        self
    }

    /// Sets `current` to an integer JSON number.
    pub fn current_i64(mut self, current: i64) -> Self {
        self.current = Some(Value::from(current));
        self
    }

    /// Sets `current` to an optional integer JSON number.
    pub fn current_opt_i64(mut self, current: Option<i64>) -> Self {
        self.current = current.map(Value::from);
        self
    }

    /// Sets `current` to a floating-point JSON number.
    pub fn current_f64(mut self, current: f64) -> Self {
        self.current = serde_json::Number::from_f64(current).map(Value::Number);
        self
    }

    /// Sets `current` to an optional floating-point JSON number.
    pub fn current_opt_f64(mut self, current: Option<f64>) -> Self {
        self.current = current.and_then(|v| serde_json::Number::from_f64(v).map(Value::Number));
        self
    }

    /// Sets `(minimum, maximum)` bounds from optional JSON values.
    pub fn bounds_values(mut self, minimum: Option<Value>, maximum: Option<Value>) -> Self {
        self.minimum = minimum;
        self.maximum = maximum;
        self
    }

    /// Sets `(minimum, maximum)` bounds from `i64` values.
    pub fn bounds_i64(mut self, minimum: i64, maximum: i64) -> Self {
        self.minimum = Some(Value::from(minimum));
        self.maximum = Some(Value::from(maximum));
        self
    }

    /// Sets `(minimum, maximum)` bounds from optional `i64` values.
    pub fn bounds_opt_i64(mut self, minimum: Option<i64>, maximum: Option<i64>) -> Self {
        self.minimum = minimum.map(Value::from);
        self.maximum = maximum.map(Value::from);
        self
    }

    /// Sets `(minimum, maximum)` bounds from `f64` values.
    pub fn bounds_f64(mut self, minimum: f64, maximum: f64) -> Self {
        self.minimum = serde_json::Number::from_f64(minimum).map(Value::Number);
        self.maximum = serde_json::Number::from_f64(maximum).map(Value::Number);
        self
    }

    /// Sets `(minimum, maximum)` bounds from optional `f64` values.
    pub fn bounds_opt_f64(mut self, minimum: Option<f64>, maximum: Option<f64>) -> Self {
        self.minimum = minimum.and_then(|v| serde_json::Number::from_f64(v).map(Value::Number));
        self.maximum = maximum.and_then(|v| serde_json::Number::from_f64(v).map(Value::Number));
        self
    }

    /// Marks the field editable or read-only.
    pub fn editable(mut self, editable: bool) -> Self {
        self.editable = editable;
        self
    }

    /// Sets the evidence records list.
    pub fn evidence(mut self, evidence: Vec<Value>) -> Self {
        self.evidence = evidence;
        self
    }

    /// Sets primary ROM write offsets.
    pub fn offsets(mut self, offsets: impl Into<Vec<usize>>) -> Self {
        self.offsets = offsets.into();
        self
    }

    /// Sets binary storage encoding.
    pub fn encoding(mut self, encoding: Encoding) -> Self {
        self.encoding = encoding;
        self
    }

    /// Sets exact decimal scaling factor from display units to stored units.
    pub fn scale(mut self, scale: Decimal) -> Self {
        self.scale = scale;
        self
    }

    /// Sets integer scaling factor from display units to stored units.
    pub fn scale_i64(mut self, scale: i64) -> Self {
        self.scale = Decimal::from(scale);
        self
    }

    /// Sets the explanatory reason text (empty strings are treated as absent, matching Python).
    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        let s = reason.into();
        self.reason = if s.is_empty() { None } else { Some(s) };
        self
    }

    /// Sets an optional reason text.
    pub fn reason_opt(mut self, reason: Option<String>) -> Self {
        self.reason = reason.filter(|s| !s.is_empty());
        self
    }

    /// Sets `stored_units` (empty strings are treated as absent, matching Python).
    pub fn stored_units(mut self, stored_units: impl Into<String>) -> Self {
        let s = stored_units.into();
        self.stored_units = if s.is_empty() { None } else { Some(s) };
        self
    }

    /// Sets an optional `stored_units`.
    pub fn stored_units_opt(mut self, stored_units: Option<String>) -> Self {
        self.stored_units = stored_units.filter(|s| !s.is_empty());
        self
    }

    /// Overrides `capability.vbios.writable`.
    pub fn writable_status(mut self, status: impl Into<String>) -> Self {
        self.writable_status = Some(status.into());
        self
    }

    /// Sets an optional `capability.vbios.writable` override.
    pub fn writable_status_opt(mut self, status: Option<&str>) -> Self {
        self.writable_status = status.map(ToString::to_string);
        self
    }

    /// Sets `ordering_group` together with joint `(encoding_minimum, encoding_maximum)`.
    pub fn ordering_group(mut self, group: impl Into<String>, enc_min: Value, enc_max: Value) -> Self {
        let g = group.into();
        if !g.is_empty() {
            self.ordering_group = Some(g);
            self.encoding_bounds = Some((enc_min, enc_max));
        }
        self
    }

    /// Sets `ordering_group` conditionally.
    pub fn ordering_group_opt(mut self, group: Option<(String, Value, Value)>) -> Self {
        if let Some((g, lo, hi)) = group {
            if !g.is_empty() {
                self.ordering_group = Some(g);
                self.encoding_bounds = Some((lo, hi));
            }
        }
        self
    }

    /// Attaches per-value raw byte layouts.
    pub fn layout(mut self, layout: Vec<LayoutEntry>) -> Self {
        self.layout = layout;
        self
    }

    /// Attaches companion raw byte write sets.
    pub fn companion(mut self, companion: Vec<CompanionEntry>) -> Self {
        self.companion = companion;
        self
    }

    /// Attaches follower offsets (raised on raise, capped on lower).
    pub fn followers(mut self, followers: Vec<usize>) -> Self {
        self.followers = followers;
        self
    }

    /// Attaches capped-only offsets (capped on lower, never raised).
    pub fn capped(mut self, capped: Vec<usize>) -> Self {
        self.capped = capped;
        self
    }

    /// Sets `value_semantics` (defaults to `"stored-field-value"`).
    pub fn value_semantics(mut self, semantics: impl Into<String>) -> Self {
        self.value_semantics = Some(semantics.into());
        self.record_extra_key("value_semantics");
        self
    }

    /// Sets explicit `version_metadata`.
    pub fn version_metadata(mut self, version_metadata: VersionMetadata) -> Self {
        self.version_metadata = Some(version_metadata);
        self.record_extra_key("version_metadata");
        self
    }

    /// Marks the field `experimental: true` when `flag` is `true`, or omits the key when `false`.
    pub fn experimental(mut self, flag: bool) -> Self {
        self.experimental = flag.then_some(true);
        if flag {
            self.record_extra_key("experimental");
        }
        self
    }

    /// Sets `experimental` from an optional bool.
    pub fn experimental_opt(mut self, flag: Option<bool>) -> Self {
        self.experimental = flag;
        if flag.is_some() {
            self.record_extra_key("experimental");
        }
        self
    }

    /// Marks the field `opt_in: true` when `flag` is `true`, or omits the key when `false`.
    pub fn opt_in(mut self, flag: bool) -> Self {
        self.opt_in = flag.then_some(true);
        if flag {
            self.record_extra_key("opt_in");
        }
        self
    }

    /// Sets a switch dependency (`depends_on`).
    pub fn depends_on(mut self, field: impl Into<String>, value: Value) -> Self {
        self.depends_on = Some(FieldDependency {
            field: field.into(),
            value,
        });
        self.record_extra_key("depends_on");
        self
    }

    /// Sets an optional switch dependency.
    pub fn depends_on_opt(mut self, dep: Option<FieldDependency>) -> Self {
        if dep.is_some() {
            self.record_extra_key("depends_on");
        }
        self.depends_on = dep;
        self
    }

    /// Sets the explicit `section` tag (e.g., `"advanced"`).
    pub fn section(mut self, section: impl Into<String>) -> Self {
        self.section = Some(section.into());
        self.record_extra_key("section");
        self
    }

    /// Marks this field as an alias of another canonical field key.
    pub fn alias_of(mut self, target: impl Into<String>) -> Self {
        self.alias_of = Some(target.into());
        self.record_extra_key("alias_of");
        self
    }

    /// Inserts an arbitrary extra metadata property, routing known first-class descriptor fields cleanly.
    pub fn extra(mut self, key: impl Into<String>, value: Value) -> Self {
        let key = key.into();
        match key.as_str() {
            "experimental" => {
                self.experimental = value.as_bool();
                if self.experimental.is_some() {
                    self.record_extra_key("experimental");
                }
            }
            "opt_in" => {
                self.opt_in = value.as_bool();
                if self.opt_in.is_some() {
                    self.record_extra_key("opt_in");
                }
            }
            "section" => {
                self.section = value.as_str().map(ToString::to_string);
                if self.section.is_some() {
                    self.record_extra_key("section");
                }
            }
            "alias_of" => {
                self.alias_of = value.as_str().map(ToString::to_string);
                if self.alias_of.is_some() {
                    self.record_extra_key("alias_of");
                }
            }
            "value_semantics" => {
                if let Some(s) = value.as_str() {
                    self.value_semantics = Some(s.to_string());
                    self.record_extra_key("value_semantics");
                }
            }
            "depends_on" => {
                if let Ok(dep) = serde_json::from_value::<FieldDependency>(value) {
                    self.depends_on = Some(dep);
                    self.record_extra_key("depends_on");
                }
            }
            "reason" => self.reason = value.as_str().filter(|s| !s.is_empty()).map(ToString::to_string),
            "stored_units" => self.stored_units = value.as_str().filter(|s| !s.is_empty()).map(ToString::to_string),
            _ => {
                self.record_extra_key(&key);
                self.extra.insert(key, value);
            }
        }
        self
    }

    /// Inserts multiple extra metadata properties at once.
    pub fn extras(mut self, entries: impl IntoIterator<Item = (String, Value)>) -> Self {
        for (k, v) in entries {
            self = self.extra(k, v);
        }
        self
    }

    /// Finalizes the [`FieldBinding`], matching Python `registry.field(...)` defaults and deduplication.
    pub fn build(self) -> FieldBinding {
        let (encoding_minimum, encoding_maximum) = match (&self.ordering_group, self.encoding_bounds) {
            (Some(_), Some((lo, hi))) => (Some(lo), Some(hi)),
            _ => (None, None),
        };
        let bounds = FieldBounds {
            minimum: self.minimum,
            maximum: self.maximum,
            kind: "encoding-and-preserved-defaults".to_string(),
            hardware_safe_maximum: None,
            encoding_minimum,
            encoding_maximum,
        };
        let writable = self.writable_status.unwrap_or_else(|| {
            if self.editable {
                "verified".to_string()
            } else if self.current.is_none() || self.evidence.is_empty() {
                "unknown".to_string()
            } else {
                "unsupported".to_string()
            }
        });
        let runtime_offset = self.extra.get("runtime_offset").cloned();
        let capability = FieldCapability {
            vbios: VbiosFieldCapability {
                writable,
                persistence: "unknown".to_string(),
                effect: "offline encoded bytes only; firmware acceptance unknown".to_string(),
            },
            runtime: RuntimeFieldCapability {
                writable: "unknown".to_string(),
                persistence: "unknown".to_string(),
                applied: "unknown".to_string(),
                evaluated_value: None,
                offset: runtime_offset,
            },
        };
        let unit_metadata = UnitMetadata {
            symbol: self.units.clone(),
            stored_symbol: self.stored_units.clone(),
            storage_encoding: if self.encoding.is_empty() {
                None
            } else {
                Some(self.encoding.as_str().to_string())
            },
            storage_signed: self.encoding.is_signed(),
        };
        let format_variant = self
            .evidence
            .iter()
            .find_map(|e| e.get("format").and_then(Value::as_str).map(ToString::to_string));
        let version_metadata = self.version_metadata.unwrap_or(VersionMetadata {
            schema_version: 1,
            format_variant,
        });
        let descriptor = FieldDescriptor {
            key: self.key,
            label: self.label,
            field_type: self.field_type,
            units: self.units,
            current: self.current,
            bounds,
            editable: self.editable,
            capability_status: if self.editable { "supported" } else { "read-only" }.to_string(),
            evidence: self.evidence,
            ordering_group: self.ordering_group,
            capability,
            unit_metadata,
            value_semantics: self.value_semantics.unwrap_or_else(|| "stored-field-value".to_string()),
            version_metadata,
            reason: self.reason,
            stored_units: self.stored_units,
            experimental: self.experimental,
            opt_in: self.opt_in,
            depends_on: self.depends_on,
            section: self.section,
            alias_of: self.alias_of,
            extra: self.extra,
            extra_order: self.extra_order,
        };
        // A follower or capped offset is never one of the value's own offsets.
        let followers: Vec<usize> = self
            .followers
            .into_iter()
            .filter(|at| !self.offsets.contains(at))
            .collect();
        let capped: Vec<usize> = self
            .capped
            .into_iter()
            .filter(|at| !self.offsets.contains(at) && !followers.contains(at))
            .collect();
        FieldBinding {
            descriptor,
            offsets: self.offsets,
            encoding: self.encoding,
            scale: self.scale,
            layout: self.layout,
            companion: self.companion,
            followers,
            capped,
        }
    }
}

/// Output of resolving all registered field resolvers for one ROM image.
#[derive(Debug, Clone)]
pub struct ResolverOutput {
    pub fields: Vec<FieldDescriptor>,
    pub bindings: BTreeMap<String, FieldBinding>,
    pub diagnostics: Vec<Value>,
}

/// Static function pointer signature for reviewed field resolvers.
pub type ResolverFn = fn(&BiosImage, &RomBackend) -> VbiosResult<Vec<FieldBinding>>;

/// Named static resolver descriptor used by [`crate::editor::registry::REVIEWED_RESOLVERS`].
#[derive(Clone, Copy)]
pub struct NamedResolver {
    pub name: &'static str,
    pub resolver: ResolverFn,
}

impl fmt::Debug for NamedResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NamedResolver").field("name", &self.name).finish()
    }
}

type BoxedResolverFn = Arc<dyn Fn(&BiosImage, &RomBackend) -> VbiosResult<Vec<FieldBinding>> + Send + Sync>;

#[derive(Clone)]
struct RegisteredResolver {
    name: String,
    callback: BoxedResolverFn,
}

impl fmt::Debug for RegisteredResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisteredResolver").field("name", &self.name).finish()
    }
}

/// Explicit extension point for reviewed field resolvers.
///
/// Mirrors Python `FieldRegistry`: executes resolvers in registration order, records per-resolver
/// `VbiosError`s as diagnostics, and rejects duplicate field keys with `REGISTRY_CONFLICT`.
#[derive(Debug, Clone, Default)]
pub struct FieldRegistry {
    resolvers: Vec<RegisteredResolver>,
}

impl FieldRegistry {
    /// Creates an empty [`FieldRegistry`].
    pub fn new() -> Self {
        Self { resolvers: Vec::new() }
    }

    /// Registers a static [`ResolverFn`] under `name`.
    pub fn register(&mut self, name: impl Into<String>, resolver: ResolverFn) -> &mut Self {
        self.resolvers.push(RegisteredResolver {
            name: name.into(),
            callback: Arc::new(resolver),
        });
        self
    }

    /// Registers a [`NamedResolver`].
    pub fn register_named(&mut self, entry: NamedResolver) -> &mut Self {
        self.register(entry.name, entry.resolver)
    }

    /// Registers a custom closure/boxed resolver (for extensions and synthetic tests).
    pub fn register_fn<F>(&mut self, name: impl Into<String>, resolver: F) -> &mut Self
    where
        F: Fn(&BiosImage, &RomBackend) -> VbiosResult<Vec<FieldBinding>> + Send + Sync + 'static,
    {
        self.resolvers.push(RegisteredResolver {
            name: name.into(),
            callback: Arc::new(resolver),
        });
        self
    }

    /// Evaluates every registered resolver in order, returning ordered bindings and diagnostics.
    pub fn bindings(&self, image: &BiosImage, parser: &RomBackend) -> VbiosResult<(Vec<FieldBinding>, Vec<Value>)> {
        let mut result = Vec::new();
        let mut diagnostics = Vec::new();
        for entry in &self.resolvers {
            match (entry.callback)(image, parser) {
                Ok(mut items) => result.append(&mut items),
                Err(exc) => {
                    diagnostics.push(json!({
                        "code": exc.code,
                        "message": exc.message,
                        "resolver": entry.name,
                    }));
                }
            }
        }
        let mut seen = BTreeMap::new();
        for b in &result {
            if seen.insert(b.descriptor.key.as_str(), ()).is_some() {
                return Err(VbiosError::new(
                    "REGISTRY_CONFLICT",
                    "duplicate field keys in evidence registry",
                ));
            }
        }
        Ok((result, diagnostics))
    }

    /// Evaluates every registered resolver into a structured [`ResolverOutput`].
    pub fn resolve(&self, image: &BiosImage, parser: &RomBackend) -> VbiosResult<ResolverOutput> {
        let (list, diagnostics) = self.bindings(image, parser)?;
        let mut fields = Vec::with_capacity(list.len());
        let mut bindings = BTreeMap::new();
        for b in list {
            fields.push(b.descriptor.clone());
            bindings.insert(b.descriptor.key.clone(), b);
        }
        Ok(ResolverOutput {
            fields,
            bindings,
            diagnostics,
        })
    }
}

/// Verified immutable result of `edit()` or `plan()`.
#[derive(Debug, Clone, PartialEq)]
pub struct EditResult {
    pub image: BiosImage,
    pub manifest: Value,
}

impl EditResult {
    /// Raw bytes of the edited image.
    pub fn blob(&self) -> &[u8] {
        self.image.blob()
    }

    /// Returns a cloned copy of the schema-v1 edit manifest JSON object.
    pub fn to_dict(&self) -> Value {
        self.manifest.clone()
    }
}

/// Input accepted by [`crate::editor::api::save`]: either an [`EditResult`] or a [`BiosImage`].
#[derive(Debug, Clone, Copy)]
pub enum SaveTarget<'a> {
    Edit(&'a EditResult),
    Image(&'a BiosImage),
}

impl<'a> From<&'a EditResult> for SaveTarget<'a> {
    fn from(value: &'a EditResult) -> Self {
        Self::Edit(value)
    }
}

impl<'a> From<&'a BiosImage> for SaveTarget<'a> {
    fn from(value: &'a BiosImage) -> Self {
        Self::Image(value)
    }
}

/// Publication record returned by [`crate::editor::api::save`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavePublication {
    pub schema_version: u32,
    pub output: String,
    pub sha256: String,
    pub manifest: Option<String>,
}

impl SavePublication {
    /// Converts to a schema-v1 [`serde_json::Value`].
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("SavePublication serialization cannot fail")
    }
}

/// Outcome of saving one optional loader sidecar (`-loader.bin` or `-loader-e0end.bin`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LoaderSidecarResult {
    Saved {
        schema_version: u32,
        output: String,
        sha256: String,
        manifest: Option<String>,
        representation: Option<String>,
    },
    Failed {
        error: String,
    },
}

/// Publication record returned by [`crate::editor::api::save_with_loaders`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveWithLoadersPublication {
    pub schema_version: u32,
    pub output: String,
    pub sha256: String,
    pub manifest: Option<String>,
    pub loader: Option<LoaderSidecarResult>,
    pub loaders: Vec<LoaderSidecarResult>,
}
