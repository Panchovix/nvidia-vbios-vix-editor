//! Framework-free, transactional state for the immutable public editor API.
//!
//! Pure 1:1 Rust port of `gui/controller.py` backed by [`vbios_core::editor`] and
//! [`vbios_core::rom::memory`]. All document snapshots are immutable; state transitions only
//! install results whose `(generation, input_revision)` matches the active request.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rust_decimal::Decimal;
use serde_json::Value;

use vbios_core::editor::api::{inspect_image, inspect_image_with, load, plan, plan_with_registry, save_with_loaders};
use vbios_core::editor::transfer::{import_fields, import_fields_with_registries};
use vbios_core::editor::types::{
    EditResult, FieldChanges, FieldRegistry, LoaderSidecarResult, SaveWithLoadersPublication,
};
use vbios_core::errors::{VbiosError, VbiosResult};
use vbios_core::rom::image::BiosImage;
use vbios_core::rom::memory::{compare, memory_report};

use crate::presentation::{opt_in_field_keys, primary_preview, section_order, technical_field_keys, to_stored};

pub use vbios_core::editor::api::LOADER_GSP_LIMIT;

static NEXT_DOC_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_DOC_ID.fetch_add(1, Ordering::Relaxed)
}

/// Indexes a list of field descriptors by their `"key"` string.
pub fn fields_by_key(list: Vec<Value>) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    for f in list {
        let Some(k) = f.get("key").and_then(Value::as_str).map(ToString::to_string) else {
            continue;
        };
        map.insert(k, f);
    }
    map
}

fn parse_finite_decimal(value: &Value) -> Option<Decimal> {
    match value {
        Value::Bool(_) | Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(Decimal::from(i))
            } else if let Some(u) = n.as_u64() {
                Some(Decimal::from(u))
            } else {
                let s = n.to_string();
                Decimal::from_str(&s).ok().or_else(|| Decimal::from_scientific(&s).ok())
            }
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            let lower = trimmed.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "nan" | "+nan" | "-nan" | "inf" | "+inf" | "-inf" | "infinity" | "+infinity" | "-infinity"
            ) {
                return None;
            }
            Decimal::from_str(trimmed)
                .ok()
                .or_else(|| Decimal::from_scientific(trimmed).ok())
        }
    }
}

fn json_current_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Null), None) | (None, Some(Value::Null)) => true,
        (Some(va), Some(vb)) => {
            if let (Some(da), Some(db)) = (parse_finite_decimal(va), parse_finite_decimal(vb)) {
                da == db
            } else {
                va == vb
            }
        }
        _ => false,
    }
}

fn decimal_to_json_value(amount: Decimal) -> Value {
    let normalized = amount.normalize();
    if normalized.fract().is_zero() {
        if let Ok(i) = i64::try_from(normalized) {
            return Value::from(i);
        }
    }
    Value::String(normalized.to_string())
}

/// Immutable snapshot of one open VBIOS document and any verified staged proposal.
#[derive(Debug, Clone)]
pub struct Document {
    /// Unique identifier for this immutable document snapshot (used for stale-dialog protection).
    pub instance_id: u64,
    /// Shared identity token for the underlying loaded original `BiosImage`.
    pub original_id: u64,
    pub original: BiosImage,
    pub report: Value,
    pub changes: FieldChanges,
    pub staged: Option<EditResult>,
    pub last_saved: Option<SaveWithLoadersPublication>,
    pub generation: u64,
    pub input_revision: u64,
    pub pending_inputs: BTreeMap<String, String>,
}

impl Document {
    /// Creates a fresh immutable document from a loaded image and its inspection report.
    pub fn new(original: BiosImage, report: Value) -> Self {
        let original_id = next_id();
        Self {
            instance_id: next_id(),
            original_id,
            original,
            report,
            changes: FieldChanges::new(),
            staged: None,
            last_saved: None,
            generation: 0,
            input_revision: 0,
            pending_inputs: BTreeMap::new(),
        }
    }

    /// Alias accessor matching `controller.py`'s `document.proposal`.
    pub fn proposal(&self) -> Option<&EditResult> {
        self.staged.as_ref()
    }

    /// Returns `true` when `other` shares the same loaded immutable original ROM instance.
    pub fn same_original(&self, other: &Self) -> bool {
        self.original_id == other.original_id && Arc::ptr_eq(&self.original.arc_blob(), &other.original.arc_blob())
    }

    /// `(before, after)` descriptors of each field the staged copy changes, in report order.
    ///
    /// A copy can also lose or gain fields (a lower fan channel count clears the last channels, a
    /// higher one enables stored channels): `after` is `None` for a field only the original has,
    /// `before` is `None` for one only the copy has, listed last. A requested field the copy no
    /// longer lists (an idle power switch over the entries the ROM enables, saved Off) shows the
    /// requested value.
    pub fn preview(&self) -> Vec<(Option<Value>, Option<Value>)> {
        let Some(proposal) = &self.staged else {
            return Vec::new();
        };
        let after_fields = proposal
            .manifest
            .get("after")
            .and_then(|a| a.get("fields"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let before_fields = self
            .report
            .get("fields")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let requested = proposal.manifest.get("requested").and_then(Value::as_object);

        let mut after_map: BTreeMap<&str, &Value> = BTreeMap::new();
        for f in after_fields {
            if let Some(k) = f.get("key").and_then(Value::as_str) {
                after_map.insert(k, f);
            }
        }
        let mut before_keys: BTreeSet<&str> = BTreeSet::new();
        for f in before_fields {
            if let Some(k) = f.get("key").and_then(Value::as_str) {
                before_keys.insert(k);
            }
        }

        let mut pairs = Vec::new();
        for field in before_fields {
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            match after_map.get(key) {
                Some(after_field) => {
                    if !json_current_equal(field.get("current"), after_field.get("current")) {
                        pairs.push((Some(field.clone()), Some((*after_field).clone())));
                    }
                }
                None => {
                    let after_val = requested.and_then(|req| req.get(key)).map(|req_val| {
                        let mut synthetic = field.clone();
                        if let Some(obj) = synthetic.as_object_mut() {
                            let val = parse_finite_decimal(req_val)
                                .map(decimal_to_json_value)
                                .unwrap_or_else(|| req_val.clone());
                            obj.insert("current".to_string(), val);
                        }
                        synthetic
                    });
                    pairs.push((Some(field.clone()), after_val));
                }
            }
        }

        for field in after_fields {
            if let Some(key) = field.get("key").and_then(Value::as_str) {
                if !before_keys.contains(key) {
                    pairs.push((None, Some(field.clone())));
                }
            }
        }

        pairs
    }

    /// Primary preview pairs filtered of technical aliases and unrequested gated fields.
    pub fn primary_preview(&self) -> Vec<(Option<Value>, Option<Value>)> {
        let after_report = self.staged.as_ref().and_then(|p| p.manifest.get("after"));
        let requested_keys: BTreeSet<String> = self.changes.keys().cloned().collect();
        primary_preview(&self.report, after_report, &self.preview(), &requested_keys)
    }
}

/// Copy typed field descriptors; prefer the validated MHz alias over raw table editing.
pub fn controls(report: &Value) -> Vec<Value> {
    let mut fields: Vec<Value> = report
        .get("fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let memory_alias_editable = fields.iter().any(|f| {
        f.get("key").and_then(Value::as_str) == Some("memory_offset_max_mhz")
            && f.get("editable").and_then(Value::as_bool) == Some(true)
    });

    if memory_alias_editable {
        for field in &mut fields {
            if field.get("key").and_then(Value::as_str) == Some("dram_max_table_mhz") {
                if let Some(obj) = field.as_object_mut() {
                    obj.insert("editable".to_string(), Value::Bool(false));
                    obj.insert(
                        "reason".to_string(),
                        Value::String("Same field as the MHz control; edit that control.".to_string()),
                    );
                }
            }
        }
    }

    let keys: BTreeSet<String> = fields
        .iter()
        .filter_map(|f| f.get("key").and_then(Value::as_str).map(ToString::to_string))
        .collect();

    for field in &mut fields {
        let has_canonical = field
            .get("alias_of")
            .and_then(Value::as_str)
            .is_some_and(|target| keys.contains(target));
        if has_canonical {
            if let Some(obj) = field.as_object_mut() {
                obj.insert("editable".to_string(), Value::Bool(false));
                obj.insert(
                    "reason".to_string(),
                    Value::String("Equivalent representation; use the main control.".to_string()),
                );
            }
        }
    }

    fields
}

/// Visible GUI controls ordered by section, excluding technical aliases, unknown placeholders, and
/// (unless `show_advanced` is true) opt-in XOC-style fields.
pub fn visible_controls(report: &Value, show_advanced: bool) -> Vec<Value> {
    let mut hidden = technical_field_keys(report);
    if !show_advanced {
        hidden.extend(opt_in_field_keys(report));
    }
    section_order(&controls(report))
        .into_iter()
        .filter(|f| f.get("key").and_then(Value::as_str).is_none_or(|k| !hidden.contains(k)))
        .collect()
}

/// Opens a local ROM file and inspects its exact loaded bytes once.
pub fn open_document(path: impl AsRef<Path>) -> VbiosResult<Document> {
    open_document_with_registry(path, None)
}

/// Opens a local ROM file using an optional custom [`FieldRegistry`] (for synthetic tests).
pub fn open_document_with_registry(path: impl AsRef<Path>, registry: Option<&FieldRegistry>) -> VbiosResult<Document> {
    let image = load(path)?;
    Ok(open_image(image, registry))
}

/// Inspects an already-loaded immutable [`BiosImage`] into a [`Document`].
pub fn open_image(image: BiosImage, registry: Option<&FieldRegistry>) -> Document {
    let report = match registry {
        Some(reg) => inspect_image_with(&image, reg),
        None => inspect_image(&image),
    };
    Document::new(image, report)
}

/// Validates and stages `changes` (in stored units) against an immutable `document`.
pub fn stage_document(document: Option<&Document>, changes: &BTreeMap<String, Value>) -> VbiosResult<Document> {
    stage_document_with_registry(document, changes, None)
}

/// Validates and stages `changes` using an optional custom [`FieldRegistry`].
pub fn stage_document_with_registry(
    document: Option<&Document>,
    changes: &BTreeMap<String, Value>,
    registry: Option<&FieldRegistry>,
) -> VbiosResult<Document> {
    let Some(doc) = document else {
        return Err(VbiosError::new("INVALID_IMAGE", "Open a ROM first."));
    };
    let fields = fields_by_key(controls(&doc.report));

    if changes.contains_key("dram_max_table_mhz") && changes.contains_key("memory_offset_max_mhz") {
        return Err(VbiosError::new(
            "CONFLICTING_FIELDS",
            "Choose one memory unit representation.",
        ));
    }

    let mut requested = FieldChanges::new();
    let mut shown: BTreeMap<String, String> = BTreeMap::new();

    for (key, value) in changes {
        let Some(field) = fields.get(key) else {
            return Err(VbiosError::new("UNKNOWN_FIELD", format!("Unknown field: {key}")));
        };
        if field.get("editable").and_then(Value::as_bool) != Some(true) {
            let label = field.get("label").and_then(Value::as_str).unwrap_or(key);
            let reason = field.get("reason").and_then(Value::as_str).unwrap_or("Read-only");
            return Err(VbiosError::new("FIELD_READ_ONLY", format!("{label}: {reason}")));
        }
        let field_type = field.get("type").and_then(Value::as_str).unwrap_or("");
        if !matches!(field_type, "number" | "integer") || value.is_boolean() {
            return Err(VbiosError::new(
                "INVALID_VALUE",
                format!("{key} requires a numeric value."),
            ));
        }
        let Some(amount) = parse_finite_decimal(value) else {
            return Err(VbiosError::new(
                "INVALID_VALUE",
                format!("{key} requires a finite number."),
            ));
        };
        if field_type == "integer" && !amount.fract().is_zero() {
            return Err(VbiosError::new(
                "INVALID_VALUE",
                format!("{key} requires a finite {field_type}."),
            ));
        }

        let current_dec = field.get("current").and_then(parse_finite_decimal);
        let amount_str = amount.to_string();
        if current_dec.is_none() || current_dec != Some(amount) {
            requested.insert(key.clone(), Value::String(amount_str));
        } else if field.get("stored_base_maximum").is_some_and(|v| !v.is_null()) {
            shown.insert(key.clone(), amount_str);
        }
    }

    // Ada stored_base_maximum partner rule: carry unchanged ceiling along when a partner in the
    // same ordering group is staged so joint validation checks against the shown ceiling.
    let staged_groups: BTreeSet<&str> = requested
        .keys()
        .filter_map(|k| {
            fields
                .get(k)
                .and_then(|f| f.get("ordering_group"))
                .and_then(Value::as_str)
                .filter(|g| !g.is_empty())
        })
        .collect();

    for (key, val) in shown {
        let group = fields
            .get(&key)
            .and_then(|f| f.get("ordering_group"))
            .and_then(Value::as_str);
        if group.is_some_and(|g| staged_groups.contains(g)) {
            requested.insert(key, Value::String(val));
        }
    }

    let proposal = match registry {
        Some(reg) => plan_with_registry(&doc.original, &requested, reg)?,
        None => plan(&doc.original, &requested)?,
    };

    Ok(Document {
        instance_id: next_id(),
        original_id: doc.original_id,
        original: doc.original.clone(),
        report: doc.report.clone(),
        changes: requested,
        staged: Some(proposal),
        last_saved: None,
        generation: doc.generation,
        input_revision: doc.input_revision,
        pending_inputs: doc.pending_inputs.clone(),
    })
}

/// Converts display-unit input strings (e.g. A -> mA, kHz -> Hz) via [`to_stored`] and stages them.
pub fn stage_display_inputs(
    document: Option<&Document>,
    display_inputs: &BTreeMap<String, String>,
    registry: Option<&FieldRegistry>,
) -> VbiosResult<Document> {
    let Some(doc) = document else {
        return Err(VbiosError::new("INVALID_IMAGE", "Open a ROM first."));
    };
    let fields = fields_by_key(controls(&doc.report));

    let mut stored_changes = BTreeMap::new();
    for (key, raw_text) in display_inputs {
        let stored_text = match fields.get(key) {
            Some(field) => to_stored(field, raw_text.trim()),
            None => raw_text.trim().to_string(),
        };
        stored_changes.insert(key.clone(), Value::String(stored_text));
    }
    stage_document_with_registry(Some(doc), &stored_changes, registry)
}

/// Discards staged changes and returns a clean copy of the immutable original document.
pub fn reset_document(document: &Document) -> Document {
    Document {
        instance_id: next_id(),
        original_id: document.original_id,
        original: document.original.clone(),
        report: document.report.clone(),
        changes: FieldChanges::new(),
        staged: None,
        last_saved: None,
        generation: document.generation + 1,
        input_revision: 0,
        pending_inputs: BTreeMap::new(),
    }
}

/// Read-only memory report of an image with raw bytes included; never stages or writes.
pub fn memory_view(image: &BiosImage) -> Value {
    memory_report(image, true)
}

/// Compare a memory report with another ROM at `path`; never touches document state.
pub fn compare_memory(report: &Value, path: impl AsRef<Path>) -> VbiosResult<Value> {
    let donor = load(path)?;
    let donor_report = memory_report(&donor, true);
    Ok(compare(report, &donor_report))
}

/// Dry-run donor ROM import (`vbios_core::editor::import_fields`); returns the import report
/// without staging or writing anything.
pub fn import_from(
    document: Option<&Document>,
    path: impl AsRef<Path>,
    sections: &[&str],
    include_opt_in: bool,
) -> VbiosResult<Value> {
    import_from_with_registry(document, path, sections, include_opt_in, None)
}

/// Variant of [`import_from`] accepting an explicit [`FieldRegistry`] for synthetic tests.
pub fn import_from_with_registry(
    document: Option<&Document>,
    path: impl AsRef<Path>,
    sections: &[&str],
    include_opt_in: bool,
    registry: Option<&FieldRegistry>,
) -> VbiosResult<Value> {
    let Some(doc) = document else {
        return Err(VbiosError::new("INVALID_IMAGE", "Open a ROM first."));
    };
    let donor = load(path)?;
    let (report, _) = match registry {
        Some(reg) => import_fields_with_registries(
            &doc.original,
            &donor,
            sections,
            include_opt_in,
            true,
            Some(reg),
            Some(reg),
        )?,
        None => import_fields(&doc.original, &donor, sections, include_opt_in, true)?,
    };
    Ok(report)
}

/// Saves a verified staged document together with any applicable loader sidecars (`-loader.bin`,
/// `-loader-e0end.bin`), never overwriting existing files or the source ROM.
pub fn save_document(document: Option<&Document>, path: impl AsRef<Path>) -> VbiosResult<Document> {
    let Some(doc) = document else {
        return Err(VbiosError::new("INVALID_IMAGE", "Open a ROM first."));
    };
    let Some(proposal) = &doc.staged else {
        return Err(VbiosError::new("INVALID_CHANGES", "Preview the copy before saving."));
    };
    let saved = save_with_loaders(proposal, &doc.report, path)?;
    Ok(Document {
        instance_id: next_id(),
        original_id: doc.original_id,
        original: doc.original.clone(),
        report: doc.report.clone(),
        changes: doc.changes.clone(),
        staged: doc.staged.clone(),
        last_saved: Some(saved),
        generation: doc.generation,
        input_revision: doc.input_revision,
        pending_inputs: doc.pending_inputs.clone(),
    })
}

/// `(message_key, args)` status lines for the loader sidecars saved alongside a copy.
pub fn loader_messages(saved: &SaveWithLoadersPublication) -> Vec<(&'static str, Vec<(&'static str, String)>)> {
    let mut loaders: Vec<&LoaderSidecarResult> = saved.loaders.iter().collect();
    if loaders.is_empty() {
        if let Some(single) = &saved.loader {
            loaders.push(single);
        }
    }
    let mut files: Vec<&str> = Vec::new();
    let mut errors: Vec<&str> = Vec::new();
    for item in loaders {
        match item {
            LoaderSidecarResult::Saved { output, .. } => files.push(output.as_str()),
            LoaderSidecarResult::Failed { error } => errors.push(error.as_str()),
        }
    }
    let mut lines = Vec::new();
    for (index, output) in files.iter().enumerate() {
        let key = if index == 0 {
            "saved_loader"
        } else {
            "saved_loader_alternative"
        };
        lines.push((key, vec![("output", (*output).to_string())]));
    }
    let fail_key = if files.is_empty() {
        "saved_loader_failed"
    } else {
        "saved_loader_other_failed"
    };
    for reason in errors {
        lines.push((fail_key, vec![("reason", reason.to_string())]));
    }
    lines
}

/// Synchronous transactional controller with explicit `(generation, input_revision)` stale-result
/// guards for asynchronous GUI tasks.
#[derive(Debug, Clone, Default)]
pub struct Controller {
    pub document: Option<Document>,
    pub generation: u64,
    pub input_revision: u64,
    registry: Option<FieldRegistry>,
}

impl Controller {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a controller backed by an explicit [`FieldRegistry`] (for synthetic tests).
    pub fn with_registry(registry: FieldRegistry) -> Self {
        Self {
            document: None,
            generation: 0,
            input_revision: 0,
            registry: Some(registry),
        }
    }

    pub fn registry(&self) -> Option<&FieldRegistry> {
        self.registry.as_ref()
    }

    /// Advances the document generation (invalidating in-flight open/stage/save tasks).
    pub fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    /// Advances the live-edit input revision (invalidating older debounce/plan tasks).
    pub fn bump_input_revision(&mut self) -> u64 {
        self.input_revision += 1;
        self.input_revision
    }

    /// Installs an open or save result only if its `generation` is still current.
    pub fn accept_document_result(&mut self, generation: u64, mut doc: Document) -> bool {
        if generation != self.generation {
            return false;
        }
        doc.generation = self.generation;
        doc.input_revision = self.input_revision;
        self.document = Some(doc);
        true
    }

    /// Installs a live-verification result only if both `generation` and `input_revision` match.
    pub fn accept_staged_result(&mut self, generation: u64, input_revision: u64, mut doc: Document) -> bool {
        if generation != self.generation || input_revision != self.input_revision {
            return false;
        }
        doc.generation = self.generation;
        doc.input_revision = self.input_revision;
        self.document = Some(doc);
        true
    }

    /// Synchronously opens a ROM file; keeps the previous document on failure.
    pub fn open(&mut self, path: impl AsRef<Path>) -> VbiosResult<&Document> {
        let mut doc = open_document_with_registry(path, self.registry.as_ref())?;
        self.generation += 1;
        self.input_revision = 0;
        doc.generation = self.generation;
        doc.input_revision = 0;
        self.document = Some(doc);
        Ok(self.document.as_ref().expect("document just installed"))
    }

    /// Synchronously installs an in-memory [`BiosImage`] as the active document.
    pub fn open_image(&mut self, image: BiosImage) -> &Document {
        let mut doc = open_image(image, self.registry.as_ref());
        self.generation += 1;
        self.input_revision = 0;
        doc.generation = self.generation;
        doc.input_revision = 0;
        self.document = Some(doc);
        self.document.as_ref().expect("document just installed")
    }

    /// Synchronously stages `changes` (stored units); keeps the previous document on failure.
    pub fn stage(&mut self, changes: &BTreeMap<String, Value>) -> VbiosResult<&Document> {
        let mut doc = stage_document_with_registry(self.document.as_ref(), changes, self.registry.as_ref())?;
        self.input_revision += 1;
        doc.generation = self.generation;
        doc.input_revision = self.input_revision;
        self.document = Some(doc);
        Ok(self.document.as_ref().expect("document just installed"))
    }

    /// Alias for [`Controller::stage`].
    pub fn plan(&mut self, changes: &BTreeMap<String, Value>) -> VbiosResult<&Document> {
        self.stage(changes)
    }

    /// Synchronously resets staged changes back to the immutable original.
    pub fn reset(&mut self) -> Option<&Document> {
        let current = self.document.as_ref()?;
        self.generation += 1;
        self.input_revision = 0;
        let mut next = reset_document(current);
        next.generation = self.generation;
        next.input_revision = 0;
        self.document = Some(next);
        self.document.as_ref()
    }

    /// Synchronously saves the verified staged copy and any applicable loader sidecars.
    pub fn save_with_loaders(&mut self, path: impl AsRef<Path>) -> VbiosResult<&SaveWithLoadersPublication> {
        let doc = save_document(self.document.as_ref(), path)?;
        self.document = Some(doc);
        Ok(self
            .document
            .as_ref()
            .and_then(|d| d.last_saved.as_ref())
            .expect("last_saved populated by save_document"))
    }

    /// Read-only memory report of the open document.
    pub fn memory_view(&self) -> VbiosResult<Value> {
        let Some(doc) = &self.document else {
            return Err(VbiosError::new("INVALID_IMAGE", "Open a ROM first."));
        };
        Ok(memory_view(&doc.original))
    }

    /// Compare a memory report with another ROM file.
    pub fn compare_memory(&self, report: &Value, path: impl AsRef<Path>) -> VbiosResult<Value> {
        compare_memory(report, path)
    }

    /// Dry-run donor ROM import against the active document.
    pub fn import_from(&self, path: impl AsRef<Path>, sections: &[&str], include_opt_in: bool) -> VbiosResult<Value> {
        import_from_with_registry(
            self.document.as_ref(),
            path,
            sections,
            include_opt_in,
            self.registry.as_ref(),
        )
    }
}
