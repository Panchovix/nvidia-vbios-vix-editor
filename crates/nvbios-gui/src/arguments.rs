//! Framework-free language, theme, file-dialog, and ROM argument routing for GUI launchers.

use std::collections::BTreeMap;
use std::env;
use std::fmt;
use std::str::FromStr;

use crate::i18n::{Language, Messages};

pub const THEMES: &[&str] = &["auto", "light", "dark"];
pub const FILE_DIALOG_MODES: &[&str] = &["auto", "builtin", "system"];
pub const LANGUAGES: &[&str] = &["en", "es"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FileDialogMode {
    #[default]
    Auto,
    Builtin,
    System,
}

impl FileDialogMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Builtin => "builtin",
            Self::System => "system",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "builtin" => Ok(Self::Builtin),
            "system" => Ok(Self::System),
            _ => Err("unknown file dialog mode".to_string()),
        }
    }
}

impl fmt::Display for FileDialogMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FileDialogMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeMode {
    #[default]
    Auto,
    Light,
    Dark,
}

impl ThemeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            _ => Err("unknown theme".to_string()),
        }
    }
}

impl fmt::Display for ThemeMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ThemeMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiArgs {
    pub lang: Language,
    pub file_dialog: FileDialogMode,
    pub theme: ThemeMode,
    pub rom: Option<String>,
}

impl Default for GuiArgs {
    fn default() -> Self {
        Self {
            lang: Language::En,
            file_dialog: FileDialogMode::Auto,
            theme: ThemeMode::Auto,
            rom: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    Parsed(GuiArgs),
    Help(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgParseError {
    pub message: String,
    pub exit_code: i32,
}

impl ArgParseError {
    fn usage_error(usage: &str, prog: &str, detail: &str) -> Self {
        Self {
            message: format!("{usage}{prog}: error: {detail}\n"),
            exit_code: 2,
        }
    }
}

impl fmt::Display for ArgParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ArgParseError {}

const HELP_WIDTH: usize = 78;
const HELP_POSITION: usize = 24;

fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
        } else if current.chars().count() + 1 + word.chars().count() <= width {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(current);
            current = word.to_string();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn format_usage_block(prefix: &str, prog: &str, optionals: &[&str], positionals: &[&str]) -> String {
    let lead = format!("{prefix}{prog}");
    let indent_len = lead.chars().count() + 1;
    let indent = " ".repeat(indent_len);

    let mut out = lead;
    let mut line_len = indent_len - 1;
    let mut first_on_line = false;

    for part in optionals {
        let part_len = part.chars().count();
        if !first_on_line && line_len + 1 + part_len <= HELP_WIDTH {
            out.push(' ');
            out.push_str(part);
            line_len += 1 + part_len;
        } else if first_on_line {
            out.push_str(part);
            line_len += part_len;
            first_on_line = false;
        } else {
            out.push('\n');
            out.push_str(&indent);
            out.push_str(part);
            line_len = indent_len + part_len;
        }
    }

    if !positionals.is_empty() {
        out.push('\n');
        out.push_str(&indent);
        let mut pos_len = indent_len;
        for (i, part) in positionals.iter().enumerate() {
            let part_len = part.chars().count();
            if i == 0 {
                out.push_str(part);
                pos_len += part_len;
            } else if pos_len + 1 + part_len <= HELP_WIDTH {
                out.push(' ');
                out.push_str(part);
                pos_len += 1 + part_len;
            } else {
                out.push('\n');
                out.push_str(&indent);
                out.push_str(part);
                pos_len = indent_len + part_len;
            }
        }
    }
    out.push('\n');
    out
}

fn format_action_item(invocation: &str, help: &str) -> String {
    let help_width = HELP_WIDTH.saturating_sub(HELP_POSITION).max(11);
    let wrapped = wrap_words(help, help_width);
    let mut out = String::new();
    let header = format!("  {invocation}");
    let header_len = header.chars().count();
    if header_len <= HELP_POSITION - 2 {
        out.push_str(&header);
        if let Some((first, rest)) = wrapped.split_first() {
            out.push_str(&" ".repeat(HELP_POSITION - header_len));
            out.push_str(first);
            out.push('\n');
            let indent = " ".repeat(HELP_POSITION);
            for line in rest {
                out.push_str(&indent);
                out.push_str(line);
                out.push('\n');
            }
        } else {
            out.push('\n');
        }
    } else {
        out.push_str(&header);
        out.push('\n');
        let indent = " ".repeat(HELP_POSITION);
        for line in &wrapped {
            out.push_str(&indent);
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Format localized `--help` output matching Python's `argparse` layout.
pub fn format_help(prog: &str, lang: Language) -> String {
    let text = Messages::new(lang);
    let mut out = format_usage_block(
        text.text("cli_usage"),
        prog,
        &[
            "[-h]",
            "[--lang {en,es}]",
            "[--file-dialog {auto,builtin,system}]",
            "[--theme {auto,light,dark}]",
        ],
        &["[rom]"],
    );
    out.push('\n');
    for line in wrap_words(text.text("cli_description"), HELP_WIDTH) {
        out.push_str(&line);
        out.push('\n');
    }
    out.push('\n');
    out.push_str(text.text("cli_positionals"));
    out.push_str(":\n");
    out.push_str(&format_action_item("rom", text.text("cli_rom")));
    out.push('\n');
    out.push_str(text.text("cli_options"));
    out.push_str(":\n");
    out.push_str(&format_action_item("-h, --help", text.text("cli_help")));
    out.push_str(&format_action_item("--lang {en,es}", text.text("cli_language")));
    out.push_str(&format_action_item(
        "--file-dialog {auto,builtin,system}",
        text.text("cli_file_dialog"),
    ));
    out.push_str(&format_action_item("--theme {auto,light,dark}", text.text("cli_theme")));
    out
}

fn is_option_like(arg: &str) -> bool {
    arg.starts_with('-') && arg != "-"
}

/// Parse GUI launch arguments using a custom program name (excluding `argv[0]`).
///
/// The default language is always English (`Language::En`), independent of `LANG` or `LC_ALL`.
/// `--lang` is resolved first so `--help` is rendered in the requested language even when `-h`
/// precedes `--lang`.
pub fn parse_arguments_with_prog<I, S>(prog: &str, argv: I) -> Result<ParseOutcome, ArgParseError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = argv.into_iter().map(|s| s.as_ref().to_string()).collect();

    // Pass 1: resolve --lang before constructing localized help, matching language_parser.parse_known_args.
    let lang_usage = format!("usage: {prog} [--lang {{en,es}}]\n");
    let mut initial_lang = Language::En;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            break;
        }
        if arg == "--lang" {
            match args.get(i + 1) {
                Some(val) if !is_option_like(val) => {
                    initial_lang = Language::parse(val).map_err(|_| {
                        ArgParseError::usage_error(
                            &lang_usage,
                            prog,
                            &format!("argument --lang: invalid choice: '{val}' (choose from 'en', 'es')"),
                        )
                    })?;
                    i += 2;
                    continue;
                }
                _ => {
                    return Err(ArgParseError::usage_error(
                        &lang_usage,
                        prog,
                        "argument --lang: expected one argument",
                    ));
                }
            }
        } else if let Some(val) = arg.strip_prefix("--lang=") {
            initial_lang = Language::parse(val).map_err(|_| {
                ArgParseError::usage_error(
                    &lang_usage,
                    prog,
                    &format!("argument --lang: invalid choice: '{val}' (choose from 'en', 'es')"),
                )
            })?;
        }
        i += 1;
    }

    // Pass 2: check for -h / --help before `--`.
    for arg in &args {
        if arg == "--" {
            break;
        }
        if arg == "-h" || arg == "--help" {
            return Ok(ParseOutcome::Help(format_help(prog, initial_lang)));
        }
    }

    // Pass 3: full argument parse.
    let text = Messages::new(initial_lang);
    let full_usage = format_usage_block(
        text.text("cli_usage"),
        prog,
        &[
            "[-h]",
            "[--lang {en,es}]",
            "[--file-dialog {auto,builtin,system}]",
            "[--theme {auto,light,dark}]",
        ],
        &["[rom]"],
    );

    let mut parsed = GuiArgs {
        lang: initial_lang,
        ..GuiArgs::default()
    };
    let mut extras: Vec<String> = Vec::new();
    let mut after_double_dash = false;
    let mut idx = 0;

    while idx < args.len() {
        let arg = &args[idx];
        if !after_double_dash && arg == "--" {
            after_double_dash = true;
            idx += 1;
            continue;
        }

        if !after_double_dash && is_option_like(arg) {
            if arg == "--lang" {
                idx += 2; // Already validated in pass 1.
                continue;
            }
            if arg.starts_with("--lang=") {
                idx += 1; // Already validated in pass 1.
                continue;
            }
            if arg == "--file-dialog" {
                match args.get(idx + 1) {
                    Some(val) if !is_option_like(val) => {
                        parsed.file_dialog = FileDialogMode::parse(val).map_err(|_| {
                            ArgParseError::usage_error(
                                &full_usage,
                                prog,
                                &format!(
                                    "argument --file-dialog: invalid choice: '{val}' (choose from 'auto', 'builtin', 'system')"
                                ),
                            )
                        })?;
                        idx += 2;
                        continue;
                    }
                    _ => {
                        return Err(ArgParseError::usage_error(
                            &full_usage,
                            prog,
                            "argument --file-dialog: expected one argument",
                        ));
                    }
                }
            }
            if let Some(val) = arg.strip_prefix("--file-dialog=") {
                parsed.file_dialog = FileDialogMode::parse(val).map_err(|_| {
                    ArgParseError::usage_error(
                        &full_usage,
                        prog,
                        &format!(
                            "argument --file-dialog: invalid choice: '{val}' (choose from 'auto', 'builtin', 'system')"
                        ),
                    )
                })?;
                idx += 1;
                continue;
            }
            if arg == "--theme" {
                match args.get(idx + 1) {
                    Some(val) if !is_option_like(val) => {
                        parsed.theme = ThemeMode::parse(val).map_err(|_| {
                            ArgParseError::usage_error(
                                &full_usage,
                                prog,
                                &format!(
                                    "argument --theme: invalid choice: '{val}' (choose from 'auto', 'light', 'dark')"
                                ),
                            )
                        })?;
                        idx += 2;
                        continue;
                    }
                    _ => {
                        return Err(ArgParseError::usage_error(
                            &full_usage,
                            prog,
                            "argument --theme: expected one argument",
                        ));
                    }
                }
            }
            if let Some(val) = arg.strip_prefix("--theme=") {
                parsed.theme = ThemeMode::parse(val).map_err(|_| {
                    ArgParseError::usage_error(
                        &full_usage,
                        prog,
                        &format!("argument --theme: invalid choice: '{val}' (choose from 'auto', 'light', 'dark')"),
                    )
                })?;
                idx += 1;
                continue;
            }
            extras.push(arg.clone());
            idx += 1;
            continue;
        }

        if parsed.rom.is_none() {
            parsed.rom = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
        idx += 1;
    }

    if !extras.is_empty() {
        return Err(ArgParseError::usage_error(
            &full_usage,
            prog,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }

    Ok(ParseOutcome::Parsed(parsed))
}

/// Parse GUI launch arguments using `"nvbios-editor"` as the program name.
pub fn parse_arguments<I, S>(argv: I) -> Result<ParseOutcome, ArgParseError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    parse_arguments_with_prog("nvbios-editor", argv)
}

/// Parse GUI launch arguments from `std::env::args()`.
pub fn parse_env_arguments() -> Result<ParseOutcome, ArgParseError> {
    let mut iter = env::args();
    let prog = iter
        .next()
        .as_deref()
        .and_then(|p| std::path::Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("nvbios-editor")
        .to_string();
    parse_arguments_with_prog(&prog, iter)
}

/// Choose the in-process picker for SSH without changing desktop settings.
pub fn resolve_file_dialog_with<F>(mode: &str, get_env: F) -> Result<&'static str, String>
where
    F: Fn(&str) -> Option<String>,
{
    let parsed = FileDialogMode::parse(mode)?;
    match parsed {
        FileDialogMode::Builtin => Ok("builtin"),
        FileDialogMode::System => Ok("system"),
        FileDialogMode::Auto => {
            let over_ssh = ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
                .iter()
                .any(|key| get_env(key).is_some_and(|v| !v.is_empty()));
            Ok(if over_ssh { "builtin" } else { "system" })
        }
    }
}

/// Resolve file dialog mode against an explicit environment map (or the process environment if `None`).
pub fn resolve_file_dialog(mode: &str, environment: Option<&BTreeMap<String, String>>) -> Result<&'static str, String> {
    match environment {
        Some(map) => resolve_file_dialog_with(mode, |key| map.get(key).cloned()),
        None => resolve_file_dialog_with(mode, |key| env::var(key).ok()),
    }
}

/// Default Windows dark-mode probe (returns `false` on non-Windows platforms).
pub fn windows_dark_mode() -> bool {
    false
}

fn current_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

/// `'light'` or `'dark'` for the window, or `None` to keep the desktop's theme.
///
/// `auto` follows the Windows app mode on `win32`; on other systems returns `None`.
pub fn resolve_theme_with<F>(mode: &str, platform: Option<&str>, dark_mode: F) -> Result<Option<&'static str>, String>
where
    F: FnOnce() -> bool,
{
    let parsed = ThemeMode::parse(mode)?;
    match parsed {
        ThemeMode::Light => Ok(Some("light")),
        ThemeMode::Dark => Ok(Some("dark")),
        ThemeMode::Auto => {
            let plat = platform.unwrap_or(current_platform());
            if plat == "win32" {
                Ok(Some(if dark_mode() { "dark" } else { "light" }))
            } else {
                Ok(None)
            }
        }
    }
}

/// Resolve theme mode against the current platform using [`windows_dark_mode`].
pub fn resolve_theme(mode: &str) -> Result<Option<&'static str>, String> {
    resolve_theme_with(mode, None, windows_dark_mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_english_and_parses_all_options() {
        let out = parse_arguments(["source.rom"]).unwrap();
        assert_eq!(
            out,
            ParseOutcome::Parsed(GuiArgs {
                lang: Language::En,
                file_dialog: FileDialogMode::Auto,
                theme: ThemeMode::Auto,
                rom: Some("source.rom".to_string()),
            })
        );

        for mode in ["auto", "builtin", "system"] {
            let out = parse_arguments(["--lang", "es", "--file-dialog", mode, "source with spaces.rom"]).unwrap();
            assert_eq!(
                out,
                ParseOutcome::Parsed(GuiArgs {
                    lang: Language::Es,
                    file_dialog: FileDialogMode::parse(mode).unwrap(),
                    theme: ThemeMode::Auto,
                    rom: Some("source with spaces.rom".to_string()),
                })
            );
        }

        let out = parse_arguments(["file.rom", "--lang", "es", "--theme=dark"]).unwrap();
        assert_eq!(
            out,
            ParseOutcome::Parsed(GuiArgs {
                lang: Language::Es,
                file_dialog: FileDialogMode::Auto,
                theme: ThemeMode::Dark,
                rom: Some("file.rom".to_string()),
            })
        );
    }

    #[test]
    fn rejects_invalid_languages_and_unknown_args() {
        for bad in ["fr", "es_CL", "EN", ""] {
            let err = parse_arguments(["--lang", bad]).unwrap_err();
            assert_eq!(err.exit_code, 2);
        }
        assert_eq!(parse_arguments(["--lang", "bad", "--help"]).unwrap_err().exit_code, 2);
        assert_eq!(parse_arguments(["--unknown"]).unwrap_err().exit_code, 2);
        assert_eq!(parse_arguments(["a.rom", "b.rom"]).unwrap_err().exit_code, 2);
    }

    #[test]
    fn help_is_localized_en_and_es() {
        let en = match parse_arguments(["--help"]).unwrap() {
            ParseOutcome::Help(text) => text,
            other => panic!("expected help, got {other:?}"),
        };
        assert!(en.starts_with("usage: nvbios-editor "));
        assert!(en.contains("Offline NVIDIA VBIOS graphical editor"));
        assert!(en.contains("--lang {en,es}"));

        let es = match parse_arguments(["-h", "--lang", "es"]).unwrap() {
            ParseOutcome::Help(text) => text,
            other => panic!("expected help, got {other:?}"),
        };
        let messages_es = Messages::spanish();
        assert!(es.starts_with(messages_es.text("cli_usage")));
        assert!(es.contains(messages_es.text("cli_description")));
        assert!(es.contains(messages_es.text("cli_help")));
        assert!(es.contains(&format!("{}:", messages_es.text("cli_options"))));
        assert!(!es.contains("Show this help message"));
    }

    #[test]
    fn file_dialog_and_theme_resolution() {
        let empty = BTreeMap::new();
        assert_eq!(resolve_file_dialog("auto", Some(&empty)).unwrap(), "system");
        assert_eq!(resolve_file_dialog("builtin", Some(&empty)).unwrap(), "builtin");
        for key in ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"] {
            let env = BTreeMap::from([(key.to_string(), "present".to_string())]);
            assert_eq!(resolve_file_dialog("auto", Some(&env)).unwrap(), "builtin");
            assert_eq!(resolve_file_dialog("system", Some(&env)).unwrap(), "system");
        }
        assert!(resolve_file_dialog("portal-ish", Some(&empty)).is_err());

        assert_eq!(
            resolve_theme_with("auto", Some("win32"), || true).unwrap(),
            Some("dark")
        );
        assert_eq!(
            resolve_theme_with("auto", Some("win32"), || false).unwrap(),
            Some("light")
        );
        assert_eq!(resolve_theme_with("auto", Some("linux"), || true).unwrap(), None);
        for mode in ["light", "dark"] {
            assert_eq!(resolve_theme_with(mode, Some("linux"), || true).unwrap(), Some(mode));
            assert_eq!(
                resolve_theme_with(mode, Some("win32"), || mode == "light").unwrap(),
                Some(mode)
            );
        }
        assert!(resolve_theme_with("blue", Some("linux"), || false).is_err());
    }
}
