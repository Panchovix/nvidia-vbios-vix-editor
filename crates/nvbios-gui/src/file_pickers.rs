//! Local path normalization, native system file dialogs (`rfd 0.18.0`), and pure-Rust
//! in-process directory browser state for local and SSH/X11-forwarded displays.
//!
//! Pure 1:1 port of `gui/file_pickers.py` extended with an embedded cross-platform file browser
//! so `--file-dialog builtin` (and `--file-dialog auto` over SSH / headless Linux without portal)
//! works entirely in-process without GTK or desktop portals.

use std::cmp::Ordering;
use std::env;
use std::fmt;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Validation error returned by [`parse_local_path`] without touching the filesystem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathValidationError {
    pub message: &'static str,
}

impl PathValidationError {
    const fn new(message: &'static str) -> Self {
        Self { message }
    }
}

impl fmt::Display for PathValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for PathValidationError {}

fn is_windows_drive_or_unc(value: &str, is_windows: bool) -> bool {
    if !is_windows {
        return false;
    }
    let bytes = value.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    value.starts_with("\\\\")
}

fn has_uri_scheme(value: &str) -> Option<(&str, &str)> {
    let colon = value.find(':')?;
    if colon == 0 {
        return None;
    }
    let scheme = &value[..colon];
    let bytes = scheme.as_bytes();
    if !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
    {
        return None;
    }
    Some((scheme, &value[colon + 1..]))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_unquote(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_windows_leading_slash_drive(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 4 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' && bytes[3] == b'/'
}

/// Lexically normalizes a path to an absolute [`PathBuf`] without any filesystem I/O.
fn normalize_lexical(path: &str, is_windows: bool, cwd: &Path) -> PathBuf {
    if is_windows {
        return normalize_windows_lexical(path, cwd);
    }
    let joined = if path.starts_with('/') {
        PathBuf::from(path)
    } else {
        cwd.join(path)
    };
    let mut normalized = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::Prefix(p) => normalized.push(p.as_os_str()),
            Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    if normalized.as_os_str().is_empty() {
        PathBuf::from("/")
    } else {
        normalized
    }
}

fn normalize_windows_lexical(path: &str, cwd: &Path) -> PathBuf {
    // Preserve UNC prefix (`\\server\share\...`) or drive prefix (`C:\...`).
    if let Some(rest) = path.strip_prefix("\\\\") {
        let mut parts = rest.split(['\\', '/']).filter(|s| !s.is_empty());
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        let mut stack: Vec<&str> = Vec::new();
        for part in parts {
            match part {
                "." => {}
                ".." => {
                    stack.pop();
                }
                other => stack.push(other),
            }
        }
        let mut out = format!("\\\\{server}\\{share}");
        for seg in stack {
            out.push('\\');
            out.push_str(seg);
        }
        return PathBuf::from(out);
    }

    let full = if is_windows_drive_or_unc(path, true) {
        path.to_string()
    } else {
        let base = cwd.to_string_lossy();
        if base.ends_with('\\') || base.ends_with('/') {
            format!("{base}{path}")
        } else {
            format!("{base}\\{path}")
        }
    };

    let bytes = full.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let prefix = &full[..2];
        let rest = &full[2..];
        let mut stack: Vec<&str> = Vec::new();
        for part in rest.split(['\\', '/']).filter(|s| !s.is_empty()) {
            match part {
                "." => {}
                ".." => {
                    stack.pop();
                }
                other => stack.push(other),
            }
        }
        let mut out = format!("{prefix}\\");
        out.push_str(&stack.join("\\"));
        return PathBuf::from(out);
    }

    PathBuf::from(full)
}

/// Normalizes a local filesystem path without resolving symlinks or performing any filesystem I/O.
///
/// Supports explicit `is_windows`, `cwd`, and environment lookup for deterministic cross-platform
/// testing.
pub fn parse_local_path_with<F>(
    value: &str,
    is_windows: bool,
    cwd: &Path,
    get_env: F,
) -> Result<PathBuf, PathValidationError>
where
    F: Fn(&str) -> Option<String>,
{
    if value.trim().is_empty() || value.contains('\0') {
        return Err(PathValidationError::new("Empty or invalid path"));
    }

    let mut working = value.to_string();

    if !is_windows_drive_or_unc(&working, is_windows) {
        if let Some((scheme, rest)) = has_uri_scheme(&working) {
            if !scheme.eq_ignore_ascii_case("file") {
                return Err(PathValidationError::new("A local path is required"));
            }
            if rest.contains('?') || rest.contains('#') {
                return Err(PathValidationError::new("A local path is required"));
            }
            let uri_path = if let Some(after_slashes) = rest.strip_prefix("//") {
                let (netloc, path_part) = match after_slashes.find('/') {
                    Some(idx) => (&after_slashes[..idx], &after_slashes[idx..]),
                    None => (after_slashes, ""),
                };
                if !netloc.is_empty() && !netloc.eq_ignore_ascii_case("localhost") {
                    return Err(PathValidationError::new("A local path is required"));
                }
                path_part
            } else {
                rest
            };
            working = percent_unquote(uri_path);
            if is_windows && is_windows_leading_slash_drive(&working) {
                working = working[1..].to_string();
            }
            if !(working.starts_with('/') || is_windows_drive_or_unc(&working, is_windows)) || working.contains('\0') {
                return Err(PathValidationError::new("Invalid local file URI"));
            }
        }
    }

    if working == "~" || working.starts_with("~/") || (is_windows && working.starts_with("~\\")) {
        let home = get_env("HOME")
            .filter(|h| !h.is_empty())
            .or_else(|| {
                if is_windows {
                    get_env("USERPROFILE").filter(|h| !h.is_empty())
                } else {
                    None
                }
            })
            .ok_or_else(|| PathValidationError::new("Home directory is unavailable"))?;
        working = format!("{home}{}", &working[1..]);
    } else if working.starts_with('~') {
        return Err(PathValidationError::new("Use ~ or an explicit local path"));
    }

    Ok(normalize_lexical(&working, is_windows, cwd))
}

/// Normalizes a local filesystem path for the current platform using process `cwd` and `HOME`
/// (`USERPROFILE` on Windows), performing zero filesystem I/O.
pub fn parse_local_path(value: &str) -> Result<PathBuf, PathValidationError> {
    let cwd = env::current_dir().unwrap_or_else(|_| {
        if cfg!(windows) {
            PathBuf::from("C:\\")
        } else {
            PathBuf::from("/")
        }
    });
    parse_local_path_with(value, cfg!(windows), &cwd, |k| env::var(k).ok())
}

/// Returns `true` when `name` ends with `.rom` or `.bin` (ASCII case-insensitive).
pub fn is_rom_filename(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rom") || ext.eq_ignore_ascii_case("bin"))
}

/// Validates a save filename entered into the built-in file browser.
pub fn validate_save_filename(name: &str) -> Result<&str, &'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Enter a file name.");
    }
    if trimmed == "." || trimmed == ".." {
        return Err("Enter a valid file name.");
    }
    if trimmed.contains('\0') || trimmed.contains('/') || trimmed.contains('\\') {
        return Err("Enter a file name without path separators.");
    }
    Ok(trimmed)
}

/// Purpose of the built-in file browser modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileBrowserMode {
    Open,
    Save,
    CompareMemory,
    ImportRom,
}

impl FileBrowserMode {
    pub const fn is_save(self) -> bool {
        matches!(self, Self::Save)
    }

    pub const fn title_key(self) -> &'static str {
        match self {
            Self::Open => "open_dialog",
            Self::Save => "save_dialog",
            Self::CompareMemory => "memory.compare_dialog",
            Self::ImportRom => "import.dialog",
        }
    }

    pub const fn accept_key(self) -> &'static str {
        match self {
            Self::Save => "save_accept",
            Self::Open | Self::CompareMemory | Self::ImportRom => "open_accept",
        }
    }
}

/// Column used to sort entries in [`FileBrowserState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowserSortColumn {
    #[default]
    Name,
    Modified,
    Size,
}

/// Sort direction for [`FileBrowserState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowserSortDirection {
    #[default]
    Asc,
    Desc,
}

/// Converts days since `1970-01-01` (proleptic Gregorian calendar) into `(year, month, day)`.
///
/// Implements Howard Hinnant's `civil_from_days` algorithm with Euclidean division so negative
/// timestamps never overflow.
pub fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Formats a signed Unix timestamp (seconds since `1970-01-01 00:00:00 UTC`) as
/// `YYYY-MM-DD HH:MM` in UTC using pure Rust.
pub fn format_unix_timestamp_utc(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400) as u32;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn system_time_to_unix_secs(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(err) => {
            let d = err.duration();
            let secs = i64::try_from(d.as_secs()).ok()?;
            if d.subsec_nanos() == 0 {
                secs.checked_neg()
            } else {
                secs.checked_add(1).and_then(i64::checked_neg)
            }
        }
    }
}

#[cfg(unix)]
fn format_unix_timestamp_local(unix_secs: i64) -> String {
    use std::ffi::{c_char, c_int, c_long};
    use std::mem::MaybeUninit;

    #[repr(C)]
    #[allow(dead_code)]
    struct Tm {
        tm_sec: c_int,
        tm_min: c_int,
        tm_hour: c_int,
        tm_mday: c_int,
        tm_mon: c_int,
        tm_year: c_int,
        tm_wday: c_int,
        tm_yday: c_int,
        tm_isdst: c_int,
        tm_gmtoff: c_long,
        tm_zone: *const c_char,
    }

    #[cfg(all(target_pointer_width = "32", not(target_env = "musl")))]
    type TimeT = c_long;
    #[cfg(not(all(target_pointer_width = "32", not(target_env = "musl"))))]
    type TimeT = i64;

    extern "C" {
        fn localtime_r(timep: *const TimeT, result: *mut Tm) -> *mut Tm;
    }

    #[cfg(all(target_pointer_width = "32", not(target_env = "musl")))]
    let Ok(raw_time) = c_long::try_from(unix_secs) else {
        return format_unix_timestamp_utc(unix_secs);
    };
    #[cfg(not(all(target_pointer_width = "32", not(target_env = "musl"))))]
    let raw_time: i64 = unix_secs;

    let mut tm = MaybeUninit::<Tm>::zeroed();
    // SAFETY: `raw_time` and `tm` are valid aligned pointers for the duration of `localtime_r`,
    // and `Tm` matches the glibc/POSIX/BSD `struct tm` layout on x86_64 and aarch64.
    let ptr = unsafe { localtime_r(&raw_time, tm.as_mut_ptr()) };
    if ptr.is_null() {
        return format_unix_timestamp_utc(unix_secs);
    }
    // SAFETY: `localtime_r` returned a non-null pointer indicating `tm` was initialized.
    let tm = unsafe { tm.assume_init() };
    let year = i64::from(tm.tm_year) + 1900;
    let month = tm.tm_mon + 1;
    let day = tm.tm_mday;
    let hour = tm.tm_hour;
    let minute = tm.tm_min;
    if !(0..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
    {
        return format_unix_timestamp_utc(unix_secs);
    }
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

#[cfg(windows)]
fn format_unix_timestamp_local(unix_secs: i64) -> String {
    use std::ffi::c_void;

    const WINDOWS_EPOCH_OFFSET_SECS: i64 = 11_644_473_600;
    const TICKS_PER_SEC: u64 = 10_000_000;

    #[repr(C)]
    #[allow(dead_code)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct SystemTimeWin {
        w_year: u16,
        w_month: u16,
        w_day_of_week: u16,
        w_day: u16,
        w_hour: u16,
        w_minute: u16,
        w_second: u16,
        w_milliseconds: u16,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn FileTimeToSystemTime(lp_file_time: *const FileTime, lp_system_time: *mut SystemTimeWin) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            lp_time_zone_information: *const c_void,
            lp_universal_time: *const SystemTimeWin,
            lp_local_time: *mut SystemTimeWin,
        ) -> i32;
    }

    let Some(win_secs) = unix_secs
        .checked_add(WINDOWS_EPOCH_OFFSET_SECS)
        .and_then(|s| u64::try_from(s).ok())
    else {
        return format_unix_timestamp_utc(unix_secs);
    };
    let Some(ticks) = win_secs.checked_mul(TICKS_PER_SEC) else {
        return format_unix_timestamp_utc(unix_secs);
    };
    let ft = FileTime {
        dw_low_date_time: ticks as u32,
        dw_high_date_time: (ticks >> 32) as u32,
    };
    let mut utc_st = SystemTimeWin::default();
    let mut local_st = SystemTimeWin::default();
    // SAFETY: `ft`, `utc_st`, and `local_st` are valid aligned structs for Win32 `kernel32.dll`
    // calls; a null time zone pointer requests the active local time zone.
    let ok = unsafe {
        FileTimeToSystemTime(&ft, &mut utc_st) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut local_st) != 0
    };
    if !ok
        || local_st.w_year > 9999
        || !(1..=12).contains(&local_st.w_month)
        || !(1..=31).contains(&local_st.w_day)
        || local_st.w_hour > 23
        || local_st.w_minute > 59
    {
        return format_unix_timestamp_utc(unix_secs);
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local_st.w_year, local_st.w_month, local_st.w_day, local_st.w_hour, local_st.w_minute
    )
}

#[cfg(not(any(unix, windows)))]
fn format_unix_timestamp_local(unix_secs: i64) -> String {
    format_unix_timestamp_utc(unix_secs)
}

/// Formats a filesystem modification timestamp as `YYYY-MM-DD HH:MM` in local time without
/// external crates (`localtime_r` on Unix, `kernel32.dll` on Windows, pure-Rust UTC fallback).
pub fn format_modified_local(time: SystemTime) -> String {
    let Some(unix_secs) = system_time_to_unix_secs(time) else {
        return String::new();
    };
    format_unix_timestamp_local(unix_secs)
}

/// One entry listed inside [`FileBrowserState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
}

fn default_browser_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE")) {
        let p = PathBuf::from(home);
        if p.is_dir() {
            return p;
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

/// Pure-Rust in-process directory browser state (no GTK, no desktop portal).
#[derive(Debug, Clone)]
pub struct FileBrowserState {
    pub mode: FileBrowserMode,
    pub current_dir: PathBuf,
    pub path_bar: String,
    pub entries: Vec<BrowserEntry>,
    pub selected_index: Option<usize>,
    pub filename: String,
    pub rom_filter_only: bool,
    pub show_hidden: bool,
    pub sort_column: BrowserSortColumn,
    pub sort_direction: BrowserSortDirection,
    pub error: Option<String>,
    pub expected_doc_id: Option<u64>,
}

impl FileBrowserState {
    /// Initializes the directory browser starting near `initial_path` (gracefully handling vanished
    /// folders without preventing selection).
    pub fn new(mode: FileBrowserMode, initial_path: Option<&Path>, expected_doc_id: Option<u64>) -> Self {
        let mut filename = String::new();
        let mut start_dir = default_browser_dir();

        if let Some(init) = initial_path {
            if mode.is_save() {
                if let Some(name) = init.file_name().and_then(|n| n.to_str()) {
                    filename = name.to_string();
                }
                if let Some(parent) = init.parent() {
                    if parent.is_dir() {
                        start_dir = parent.to_path_buf();
                    }
                }
            } else if init.is_dir() {
                start_dir = init.to_path_buf();
            } else {
                if let Some(parent) = init.parent() {
                    if parent.is_dir() {
                        start_dir = parent.to_path_buf();
                    }
                }
                if let Some(name) = init.file_name().and_then(|n| n.to_str()) {
                    filename = name.to_string();
                }
            }
        }

        let path_bar = start_dir.to_string_lossy().into_owned();
        let mut state = Self {
            mode,
            current_dir: start_dir,
            path_bar,
            entries: Vec::new(),
            selected_index: None,
            filename,
            rom_filter_only: true,
            show_hidden: false,
            sort_column: BrowserSortColumn::Name,
            sort_direction: BrowserSortDirection::Asc,
            error: None,
            expected_doc_id,
        };
        state.refresh();
        if !state.filename.is_empty() && !mode.is_save() {
            state.selected_index = state.entries.iter().position(|e| !e.is_dir && e.name == state.filename);
        }
        state
    }

    /// Toggles sorting by `column`.
    ///
    /// Clicking the active column flips ascending/descending; clicking a new column picks its
    /// natural default (`Name -> Asc`, `Modified -> Desc`, `Size -> Desc`).
    pub fn toggle_sort(&mut self, column: BrowserSortColumn) {
        if self.sort_column == column {
            self.sort_direction = match self.sort_direction {
                BrowserSortDirection::Asc => BrowserSortDirection::Desc,
                BrowserSortDirection::Desc => BrowserSortDirection::Asc,
            };
        } else {
            self.sort_column = column;
            self.sort_direction = match column {
                BrowserSortColumn::Name => BrowserSortDirection::Asc,
                BrowserSortColumn::Modified | BrowserSortColumn::Size => BrowserSortDirection::Desc,
            };
        }
        self.sort_entries();
    }

    /// Sorts `entries` according to `sort_column` and `sort_direction`, keeping directories
    /// grouped above files and preserving any selected entry by path.
    pub fn sort_entries(&mut self) {
        let selected_path = self
            .selected_index
            .and_then(|idx| self.entries.get(idx))
            .map(|e| e.path.clone());

        let column = self.sort_column;
        let direction = self.sort_direction;
        let name_cmp = |a: &BrowserEntry, b: &BrowserEntry| -> Ordering {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        };

        self.entries.sort_by(|a, b| {
            match (a.is_dir, b.is_dir) {
                (true, false) => return Ordering::Less,
                (false, true) => return Ordering::Greater,
                _ => {}
            }
            match column {
                BrowserSortColumn::Name => {
                    let ord = name_cmp(a, b);
                    match direction {
                        BrowserSortDirection::Asc => ord,
                        BrowserSortDirection::Desc => ord.reverse(),
                    }
                }
                BrowserSortColumn::Modified => {
                    let primary = match (a.modified, b.modified) {
                        (Some(ta), Some(tb)) => match direction {
                            BrowserSortDirection::Asc => ta.cmp(&tb),
                            BrowserSortDirection::Desc => tb.cmp(&ta),
                        },
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (None, None) => Ordering::Equal,
                    };
                    primary.then_with(|| name_cmp(a, b))
                }
                BrowserSortColumn::Size => {
                    let primary = match (a.size, b.size) {
                        (Some(sa), Some(sb)) => match direction {
                            BrowserSortDirection::Asc => sa.cmp(&sb),
                            BrowserSortDirection::Desc => sb.cmp(&sa),
                        },
                        (Some(_), None) => Ordering::Less,
                        (None, Some(_)) => Ordering::Greater,
                        (None, None) => Ordering::Equal,
                    };
                    primary.then_with(|| name_cmp(a, b))
                }
            }
        });

        if let Some(path) = selected_path {
            self.selected_index = self.entries.iter().position(|e| e.path == path);
        }
    }

    /// Reads `current_dir` and sorts entries with directories grouped above files.
    pub fn refresh(&mut self) {
        self.entries.clear();
        self.selected_index = None;
        self.error = None;
        let read_dir = match fs::read_dir(&self.current_dir) {
            Ok(rd) => rd,
            Err(err) => {
                self.error = Some(err.to_string());
                return;
            }
        };

        let mut items = Vec::new();
        for entry in read_dir.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !self.show_hidden && name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let meta = fs::metadata(&path).ok();
            let is_dir = meta
                .as_ref()
                .map(|m| m.is_dir())
                .unwrap_or_else(|| entry.file_type().map(|t| t.is_dir()).unwrap_or(false));
            if !is_dir && self.rom_filter_only && !is_rom_filename(&name) {
                continue;
            }
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let size = if is_dir { None } else { meta.as_ref().map(|m| m.len()) };
            items.push(BrowserEntry {
                name,
                path,
                is_dir,
                size,
                modified,
            });
        }

        self.entries = items;
        self.sort_entries();
    }

    /// Navigates into `dir` if it exists and is readable.
    pub fn navigate_to(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.current_dir = dir;
            self.path_bar = self.current_dir.to_string_lossy().into_owned();
            if !self.mode.is_save() {
                self.filename.clear();
            }
            self.refresh();
        } else {
            self.error = Some("Directory not found.".to_string());
        }
    }

    /// Navigates to the parent directory (`..`) if one exists.
    pub fn go_up(&mut self) {
        if let Some(parent) = self.current_dir.parent() {
            let next = parent.to_path_buf();
            self.navigate_to(next);
        }
    }

    /// Jumps to the directory typed in `path_bar`.
    pub fn submit_path_bar(&mut self) {
        match parse_local_path(&self.path_bar) {
            Ok(path) if path.is_dir() => self.navigate_to(path),
            Ok(_) => self.error = Some("Directory not found.".to_string()),
            Err(err) => self.error = Some(err.message.to_string()),
        }
    }

    /// Selects an entry by index; clicking a directory navigates into it immediately.
    pub fn select_entry(&mut self, index: usize) {
        let Some(entry) = self.entries.get(index).cloned() else {
            return;
        };
        if entry.is_dir {
            self.navigate_to(entry.path);
        } else {
            self.selected_index = Some(index);
            self.filename = entry.name;
            self.error = None;
        }
    }

    pub fn set_rom_filter(&mut self, enabled: bool) {
        if self.rom_filter_only != enabled {
            self.rom_filter_only = enabled;
            self.refresh();
        }
    }

    pub fn set_show_hidden(&mut self, enabled: bool) {
        if self.show_hidden != enabled {
            self.show_hidden = enabled;
            self.refresh();
        }
    }

    /// Validates the current selection and produces the chosen local path without performing any
    /// write or overwrite check (publication safety belongs to `vbios_core::editor::save`).
    pub fn accept(&mut self) -> Result<PathBuf, &'static str> {
        if self.mode.is_save() {
            let trimmed = self.filename.trim();
            if trimmed.contains('/') || trimmed.contains('\\') {
                return parse_local_path(trimmed).map_err(|e| {
                    self.error = Some(e.message.to_string());
                    e.message
                });
            }
            let valid_name = match validate_save_filename(trimmed) {
                Ok(n) => n,
                Err(msg) => {
                    self.error = Some(msg.to_string());
                    return Err(msg);
                }
            };
            self.error = None;
            return Ok(self.current_dir.join(valid_name));
        }

        if let Some(idx) = self.selected_index {
            if let Some(entry) = self.entries.get(idx) {
                if !entry.is_dir {
                    self.error = None;
                    return Ok(entry.path.clone());
                }
            }
        }
        let trimmed = self.filename.trim();
        if trimmed.is_empty() {
            let msg = "Choose a local file.";
            self.error = Some(msg.to_string());
            return Err(msg);
        }
        let candidate = if trimmed.contains('/') || trimmed.contains('\\') || trimmed.starts_with('~') {
            match parse_local_path(trimmed) {
                Ok(p) => p,
                Err(err) => {
                    self.error = Some(err.message.to_string());
                    return Err(err.message);
                }
            }
        } else {
            self.current_dir.join(trimmed)
        };
        if candidate.is_dir() {
            self.navigate_to(candidate);
            return Err("Choose a file, not a directory.");
        }
        self.error = None;
        Ok(candidate)
    }
}

/// Purpose of the explicit local-path entry modal (`Ctrl+Shift+O` / `Ctrl+Shift+S`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathModalMode {
    Open,
    Save,
}

impl PathModalMode {
    pub const fn is_save(self) -> bool {
        matches!(self, Self::Save)
    }

    pub const fn title_key(self) -> &'static str {
        match self {
            Self::Open => "open_path",
            Self::Save => "save_path",
        }
    }

    pub const fn accept_key(self) -> &'static str {
        match self {
            Self::Open => "open_accept",
            Self::Save => "save_accept",
        }
    }
}

/// State for the explicit local-path dialog (no filesystem I/O on validation).
#[derive(Debug, Clone)]
pub struct PathModalState {
    pub mode: PathModalMode,
    pub input: String,
    pub error: bool,
    pub expected_doc_id: Option<u64>,
}

impl PathModalState {
    pub fn new(mode: PathModalMode, initial_path: Option<&Path>, expected_doc_id: Option<u64>) -> Self {
        Self {
            mode,
            input: initial_path
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            error: false,
            expected_doc_id,
        }
    }

    pub fn validate(&mut self) -> Result<PathBuf, PathValidationError> {
        match parse_local_path(&self.input) {
            Ok(path) => {
                self.error = false;
                Ok(path)
            }
            Err(err) => {
                self.error = true;
                Err(err)
            }
        }
    }
}

/// Outcome of a native system dialog call via `rfd 0.18.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemDialogOutcome {
    Selected(PathBuf),
    Cancelled,
    Unavailable(String),
}

/// Fast non-blocking preflight check for whether a native system dialog backend is reachable.
///
/// On Linux, `rfd` with `xdg-portal` uses D-Bus (`DBUS_SESSION_BUS_ADDRESS` or
/// `$XDG_RUNTIME_DIR/bus`) with a `zenity`/`kdialog` fallback. When none of those are present
/// (for example headless or minimal X11 sessions), reporting unavailable lets the GUI fall back
/// immediately to the pure-Rust built-in picker.
pub fn system_dialog_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        if env::var("DBUS_SESSION_BUS_ADDRESS").is_ok_and(|v| !v.is_empty()) {
            return true;
        }
        if let Ok(runtime_dir) = env::var("XDG_RUNTIME_DIR") {
            if Path::new(&runtime_dir).join("bus").exists() {
                return true;
            }
        }
        if let Ok(path_var) = env::var("PATH") {
            for dir in env::split_paths(&path_var) {
                if dir.join("zenity").is_file() || dir.join("kdialog").is_file() {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Opens a native system ROM open dialog via `rfd 0.18.0`.
pub fn pick_open_system(title: &str, all_files_label: &str, initial_path: Option<&Path>) -> SystemDialogOutcome {
    if !system_dialog_available() {
        return SystemDialogOutcome::Unavailable("System file dialog portal unavailable".to_string());
    }
    let title = title.to_string();
    let all_files = all_files_label.to_string();
    let start_dir = initial_path.and_then(|p| {
        if p.is_dir() {
            Some(p.to_path_buf())
        } else {
            p.parent().filter(|d| d.is_dir()).map(Path::to_path_buf)
        }
    });

    match catch_unwind(AssertUnwindSafe(move || {
        let mut dialog = rfd::FileDialog::new()
            .set_title(&title)
            .add_filter("ROM / BIN", &["rom", "bin", "ROM", "BIN"])
            .add_filter(&all_files, &["*"]);
        if let Some(dir) = start_dir {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_file()
    })) {
        Ok(Some(path)) => SystemDialogOutcome::Selected(path),
        Ok(None) => SystemDialogOutcome::Cancelled,
        Err(_) => SystemDialogOutcome::Unavailable("System file dialog failed".to_string()),
    }
}

/// Opens a native system ROM save dialog via `rfd 0.18.0`.
pub fn pick_save_system(title: &str, all_files_label: &str, initial_path: Option<&Path>) -> SystemDialogOutcome {
    if !system_dialog_available() {
        return SystemDialogOutcome::Unavailable("System file dialog portal unavailable".to_string());
    }
    let title = title.to_string();
    let all_files = all_files_label.to_string();
    let start_dir = initial_path
        .and_then(|p| p.parent())
        .filter(|d| d.is_dir())
        .map(Path::to_path_buf);
    let file_name = initial_path
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(ToString::to_string);

    match catch_unwind(AssertUnwindSafe(move || {
        let mut dialog = rfd::FileDialog::new()
            .set_title(&title)
            .add_filter("ROM / BIN", &["rom", "bin", "ROM", "BIN"])
            .add_filter(&all_files, &["*"]);
        if let Some(dir) = start_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(name) = file_name {
            dialog = dialog.set_file_name(&name);
        }
        dialog.save_file()
    })) {
        Ok(Some(path)) => SystemDialogOutcome::Selected(path),
        Ok(None) => SystemDialogOutcome::Cancelled,
        Err(_) => SystemDialogOutcome::Unavailable("System file dialog failed".to_string()),
    }
}
