//! Command execution, atomic VFE layout publication, and sibling GUI forwarding.

use crate::args::{parse, Command, ParseOutcome};
use crate::format::dumps_sorted;
use serde_json::{json, Map, Value};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use vbios_core::editor::{
    edit, import_fields, inspect, load, normalize, normalize_manifest, nothing_to_import_error, save, FieldChanges,
};
use vbios_core::errors::VbiosError;
use vbios_core::rom::memory::{compare as memory_compare, memory_report};
use vbios_core::rom::vfe_layout::{layout_bytes, layout_document};

static ATOMIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

enum CliError {
    Usage(String),
    Vbios(VbiosError),
    Io(String),
}

impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        Self::Usage(message.into())
    }

    fn into_parts(self) -> (&'static str, String, Value) {
        match self {
            Self::Usage(msg) => ("INVALID_ARGUMENT", msg, Value::Object(Map::new())),
            Self::Vbios(err) => {
                // VbiosError codes are owned Strings; leak-free static mapping handled in emit_error_parts.
                ("", err.message, err.details)
            }
            Self::Io(msg) => ("IO_ERROR", msg, Value::Object(Map::new())),
        }
    }
}

impl From<VbiosError> for CliError {
    fn from(err: VbiosError) -> Self {
        Self::Vbios(err)
    }
}

impl From<io::Error> for CliError {
    fn from(err: io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

enum ExecOutput {
    Json(Value),
    RawBytes(Vec<u8>),
}

/// Runs the CLI against `argv` (excluding argv[0]) and returns the process exit code.
pub fn run(argv: &[OsString]) -> i32 {
    let parsed = match parse(argv) {
        Ok(outcome) => outcome,
        Err(msg) => {
            emit_error(None, "INVALID_ARGUMENT", &msg, Value::Object(Map::new()));
            return 2;
        }
    };

    match parsed {
        ParseOutcome::Version(text) | ParseOutcome::Help(text) => {
            let _ = write_stdout_bytes(text.as_bytes());
            0
        }
        ParseOutcome::Gui(args) => run_gui(&args),
        ParseOutcome::Command(cmd) => {
            let operation = cmd.operation();
            match execute(cmd) {
                Ok(ExecOutput::RawBytes(bytes)) => {
                    let _ = write_stdout_bytes(&bytes);
                    0
                }
                Ok(ExecOutput::Json(result)) => {
                    let envelope = json!({
                        "schema_version": 1,
                        "ok": true,
                        "operation": operation,
                        "result": result,
                    });
                    let _ = write_stdout_bytes(dumps_sorted(envelope).as_bytes());
                    0
                }
                Err(err) => {
                    match err {
                        CliError::Vbios(verr) => {
                            emit_error(Some(operation), &verr.code, &verr.message, verr.details);
                        }
                        other => {
                            let (code, message, details) = other.into_parts();
                            emit_error(Some(operation), code, &message, details);
                        }
                    }
                    2
                }
            }
        }
    }
}

fn write_stdout_bytes(bytes: &[u8]) -> io::Result<()> {
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    handle.write_all(bytes)?;
    handle.flush()
}

fn emit_error(operation: Option<&str>, code: &str, message: &str, details: Value) {
    let envelope = json!({
        "schema_version": 1,
        "ok": false,
        "operation": operation,
        "error": {
            "code": code,
            "message": message,
            "details": details,
        },
    });
    let _ = write_stdout_bytes(dumps_sorted(envelope).as_bytes());
}

fn execute(cmd: Command) -> Result<ExecOutput, CliError> {
    match cmd {
        Command::Inspect { input } => {
            let report = inspect(&input)?;
            Ok(ExecOutput::Json(report))
        }
        Command::Fields { input } => {
            let report = inspect(&input)?;
            let mut filtered = Map::new();
            for key in [
                "schema_version",
                "sha256",
                "architecture",
                "format",
                "capabilities",
                "fields",
                "diagnostics",
            ] {
                if let Some(val) = report.get(key) {
                    filtered.insert(key.to_string(), val.clone());
                }
            }
            Ok(ExecOutput::Json(Value::Object(filtered)))
        }
        Command::Verify { input } => {
            let report = inspect(&input)?;
            let valid = report
                .get("integrity")
                .and_then(|v| v.get("valid"))
                .and_then(Value::as_bool);
            if valid != Some(true) {
                return Err(CliError::Vbios(VbiosError::with_details(
                    "INTEGRITY_NOT_VERIFIED",
                    "full known-format integrity could not be verified",
                    report,
                )));
            }
            Ok(ExecOutput::Json(report))
        }
        Command::Memory { input, compare, raw } => {
            let source = load(&input)?;
            let report = memory_report(&source, raw || compare.is_some());
            let Some(other_path) = compare else {
                return Ok(ExecOutput::Json(report));
            };
            let other_image = load(&other_path)?;
            let other_report = memory_report(&other_image, true);
            let mut compared = memory_compare(&report, &other_report);
            if raw {
                if let Some(obj) = compared.as_object_mut() {
                    obj.insert("reports".to_string(), Value::Array(vec![report, other_report]));
                }
            }
            Ok(ExecOutput::Json(compared))
        }
        Command::VfeLayout { input, output } => {
            let source = load(&input)?;
            let document = layout_document(&source)?;
            let bytes = layout_bytes(&document);
            let Some(out_path) = output else {
                return Ok(ExecOutput::RawBytes(bytes));
            };
            if out_path.exists() && is_same_file(&out_path, &input).unwrap_or(false) {
                return Err(CliError::usage("--output must not be the payload itself"));
            }
            write_atomic(&out_path, &bytes)?;
            Ok(ExecOutput::Json(json!({
                "output": out_path.to_string_lossy(),
                "image_sha256": document.image_sha256,
                "slots": document.slots.len(),
            })))
        }
        Command::Normalize {
            input,
            output,
            representation,
        } => {
            let source = load(&input)?;
            let result = normalize(&source, representation.as_deref())?;
            let source_label = input.to_string_lossy();
            let manifest = normalize_manifest(&source, &result, representation.as_deref(), &source_label);
            let publication = save(&result, &output, Some(&manifest))?;
            Ok(ExecOutput::Json(publication.to_value()))
        }
        Command::Import {
            input,
            donor,
            output,
            sections,
            include_opt_in,
            dry_run,
        } => {
            let source = load(&input)?;
            if !dry_run && output.is_none() {
                return Err(CliError::usage("provide an output path or --dry-run"));
            }
            let donor_image = load(&donor)?;
            let section_list: Vec<&str> = sections.split(',').map(str::trim).collect();
            let (mut report, result) = import_fields(&source, &donor_image, &section_list, include_opt_in, dry_run)?;
            let manifest_val = match &result {
                None => Value::Null,
                Some(res) => res.to_dict(),
            };
            if let Some(obj) = report.as_object_mut() {
                obj.insert("manifest".to_string(), manifest_val);
            }
            if !dry_run {
                let Some(res) = result else {
                    return Err(CliError::Vbios(nothing_to_import_error(report)));
                };
                let out_path = output.as_ref().expect("checked Some when !dry_run");
                let publication = save(&res, out_path, None)?;
                if let Some(obj) = report.as_object_mut() {
                    obj.insert("publication".to_string(), publication.to_value());
                }
            }
            Ok(ExecOutput::Json(report))
        }
        Command::Edit {
            input,
            output,
            set_values,
            changes,
            expect_sha256,
            dry_run,
        } => {
            let source = load(&input)?;
            if let Some(expected) = expect_sha256.as_deref().filter(|s| !s.is_empty()) {
                if source.sha256() != expected.to_ascii_lowercase() {
                    return Err(CliError::Vbios(VbiosError::new(
                        "SOURCE_HASH_MISMATCH",
                        "source SHA-256 differs from --expect-sha256",
                    )));
                }
            }
            if !dry_run && output.is_none() {
                return Err(CliError::usage("provide an output path or --dry-run"));
            }
            let requested = changes_from_args(changes.as_deref(), &set_values)?;
            let result = edit(&source, &requested, dry_run)?;
            let mut report = result.to_dict();
            if !dry_run {
                let out_path = output.as_ref().expect("checked Some when !dry_run");
                let publication = save(&result, out_path, None)?;
                if let Some(obj) = report.as_object_mut() {
                    obj.insert("publication".to_string(), publication.to_value());
                }
            }
            Ok(ExecOutput::Json(report))
        }
    }
}

fn changes_from_args(changes_path: Option<&Path>, set_values: &[String]) -> Result<FieldChanges, CliError> {
    let mut changes: FieldChanges = Map::new();
    if let Some(path) = changes_path {
        let text =
            fs::read_to_string(path).map_err(|err| CliError::usage(format!("cannot read changes JSON: {err}")))?;
        let parsed: Value =
            serde_json::from_str(&text).map_err(|err| CliError::usage(format!("cannot read changes JSON: {err}")))?;
        match parsed {
            Value::Object(map) => changes = map,
            _ => {
                return Err(CliError::usage(
                    "changes JSON must be an object mapping field keys to values",
                ));
            }
        }
    }
    for assignment in set_values {
        let Some((key, text)) = assignment.split_once('=') else {
            return Err(CliError::usage("--set requires FIELD=VALUE"));
        };
        if key.is_empty() || text.is_empty() {
            return Err(CliError::usage("--set requires FIELD=VALUE"));
        }
        if changes.contains_key(key) {
            return Err(CliError::usage(format!("field supplied more than once: {key}")));
        }
        let value = serde_json::from_str::<Value>(text).unwrap_or_else(|_| Value::String(text.to_string()));
        changes.insert(key.to_string(), value);
    }
    if changes.is_empty() {
        return Err(CliError::usage("provide at least one --set or a changes JSON object"));
    }
    Ok(changes)
}

fn is_same_file(a: &Path, b: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ma = fs::metadata(a)?;
        let mb = fs::metadata(b)?;
        Ok(ma.dev() == mb.dev() && ma.ino() == mb.ino())
    }
    #[cfg(not(unix))]
    {
        Ok(fs::canonicalize(a)? == fs::canonicalize(b)?)
    }
}

/// Writes `data` to `path` via an fsynced temporary file in the same directory, sets mode `0644`,
/// and atomically replaces `path`.
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let base_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("layout");
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    let mut created_path: Option<PathBuf> = None;
    let mut created_file: Option<File> = None;
    for attempt in 0..1024u64 {
        let seq = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{base_name}.{pid}-{nanos}-{seq}-{attempt}"));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(file) => {
                created_path = Some(candidate);
                created_file = Some(file);
                break;
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    let tmp_path =
        created_path.ok_or_else(|| io::Error::new(ErrorKind::AlreadyExists, "could not allocate temporary file"))?;
    let mut file = created_file.expect("file opened when path set");

    struct TempFileGuard {
        path: PathBuf,
        armed: bool,
    }
    impl Drop for TempFileGuard {
        fn drop(&mut self) {
            if self.armed {
                let _ = fs::remove_file(&self.path);
            }
        }
    }

    let mut guard = TempFileGuard {
        path: tmp_path.clone(),
        armed: true,
    };

    file.write_all(data)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o644))?;
    }

    fs::rename(&tmp_path, path)?;
    guard.armed = false;
    Ok(())
}

fn run_gui(args: &[OsString]) -> i32 {
    let gui_name = if cfg!(windows) {
        "nvbios-editor.exe"
    } else {
        "nvbios-editor"
    };
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(err) => {
            emit_error(
                Some("gui"),
                "IO_ERROR",
                &format!("cannot locate executable: {err}"),
                Value::Object(Map::new()),
            );
            return 2;
        }
    };
    let gui_path = exe.with_file_name(gui_name);
    match ProcessCommand::new(&gui_path).args(args).status() {
        Ok(status) => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                status
                    .code()
                    .unwrap_or_else(|| status.signal().map_or(1, |sig| 128 + sig))
            }
            #[cfg(not(unix))]
            {
                status.code().unwrap_or(1)
            }
        }
        Err(err) => {
            emit_error(
                Some("gui"),
                "IO_ERROR",
                &format!("cannot launch {}: {err}", gui_path.display()),
                Value::Object(Map::new()),
            );
            2
        }
    }
}
