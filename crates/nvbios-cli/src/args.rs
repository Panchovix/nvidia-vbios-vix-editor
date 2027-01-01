//! Command-line argument parser matching the offline `nvbios` editor CLI grammar.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use vbios_core::editor::KNOWN_REPRESENTATIONS;

/// Package version printed by `--version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// GPLv3 notice printed by `--version`.
pub const LICENSE_NOTICE: &str = concat!(
    "Copyright (C) 2026-2027 panchovix\n",
    "License GPL-3.0-or-later <https://www.gnu.org/licenses/gpl-3.0.html>\n",
    "This is free software: you are free to change and redistribute it.\n",
    "There is NO WARRANTY, to the extent permitted by law."
);

const EDITOR_COMMANDS: [&str; 9] = [
    "inspect",
    "fields",
    "verify",
    "memory",
    "edit",
    "import",
    "vfe-layout",
    "normalize",
    "gui",
];

/// Top-level result of parsing CLI arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    Version(String),
    Help(String),
    Gui(Vec<OsString>),
    Command(Command),
}

/// Parsed offline editor command ready for execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Inspect {
        input: PathBuf,
    },
    Fields {
        input: PathBuf,
    },
    Verify {
        input: PathBuf,
    },
    Memory {
        input: PathBuf,
        compare: Option<PathBuf>,
        raw: bool,
    },
    Edit {
        input: PathBuf,
        output: Option<PathBuf>,
        set_values: Vec<String>,
        changes: Option<PathBuf>,
        expect_sha256: Option<String>,
        dry_run: bool,
    },
    Import {
        input: PathBuf,
        donor: PathBuf,
        output: Option<PathBuf>,
        sections: String,
        include_opt_in: bool,
        dry_run: bool,
    },
    VfeLayout {
        input: PathBuf,
        output: Option<PathBuf>,
    },
    Normalize {
        input: PathBuf,
        output: PathBuf,
        representation: Option<String>,
    },
}

impl Command {
    /// Canonical operation name emitted in schema-v1 JSON envelopes.
    pub const fn operation(&self) -> &'static str {
        match self {
            Self::Inspect { .. } => "inspect",
            Self::Fields { .. } => "fields",
            Self::Verify { .. } => "verify",
            Self::Memory { .. } => "memory",
            Self::Edit { .. } => "edit",
            Self::Import { .. } => "import",
            Self::VfeLayout { .. } => "vfe-layout",
            Self::Normalize { .. } => "normalize",
        }
    }
}

/// Parses `argv` (excluding argv[0]) according to the offline `nvbios` CLI grammar.
pub fn parse(argv: &[OsString]) -> Result<ParseOutcome, String> {
    if argv.first().and_then(|s| s.to_str()) == Some("gui") {
        return Ok(ParseOutcome::Gui(argv[1..].to_vec()));
    }

    let mut i = 0usize;
    while i < argv.len() {
        let tok = &argv[i];
        match tok.to_str() {
            Some("--version") => {
                return Ok(ParseOutcome::Version(format!("nvbios {VERSION}\n{LICENSE_NOTICE}\n")));
            }
            Some("-h" | "--help") => {
                return Ok(ParseOutcome::Help(root_help()));
            }
            Some("--json") => {
                i += 1;
            }
            Some("--") => {
                i += 1;
                break;
            }
            Some(s) if is_option_like_str(s) => {
                return Err(format!("unrecognized arguments: {s}"));
            }
            _ => break,
        }
    }

    if i >= argv.len() {
        return Err("the following arguments are required: command".to_string());
    }

    let cmd_token = &argv[i];
    let rest = &argv[i + 1..];
    match cmd_token.to_str() {
        Some("inspect") => parse_single_input("inspect", rest),
        Some("fields") => parse_single_input("fields", rest),
        Some("verify") => parse_single_input("verify", rest),
        Some("memory") => parse_memory(rest),
        Some("edit") => parse_edit(rest),
        Some("import") => parse_import(rest),
        Some("vfe-layout") => parse_vfe_layout(rest),
        Some("normalize") => parse_normalize(rest),
        Some("gui") => Ok(ParseOutcome::Gui(rest.to_vec())),
        _ => {
            let shown = cmd_token.to_string_lossy();
            let choices = EDITOR_COMMANDS
                .iter()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            Err(format!(
                "argument command: invalid choice: '{shown}' (choose from {choices})"
            ))
        }
    }
}

fn is_option_like_str(s: &str) -> bool {
    s.starts_with('-') && s.len() > 1
}

fn is_option_like(s: &OsStr) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = s.as_bytes();
        bytes.len() > 1 && bytes[0] == b'-'
    }
    #[cfg(not(unix))]
    {
        s.to_str().is_some_and(is_option_like_str)
    }
}

/// Splits an option token `--name=value` into `("--name", Some(value))`, or returns `(flag, None)`.
fn split_option(token: &OsStr) -> Option<(String, Option<OsString>)> {
    if !is_option_like(token) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let bytes = token.as_bytes();
        if let Some(eq) = bytes.iter().position(|&b| b == b'=') {
            let name = String::from_utf8_lossy(&bytes[..eq]).into_owned();
            let val = OsString::from_vec(bytes[eq + 1..].to_vec());
            Some((name, Some(val)))
        } else {
            let name = String::from_utf8_lossy(bytes).into_owned();
            Some((name, None))
        }
    }
    #[cfg(not(unix))]
    {
        let s = token.to_str()?;
        if let Some((name, val)) = s.split_once('=') {
            Some((name.to_string(), Some(OsString::from(val))))
        } else {
            Some((s.to_string(), None))
        }
    }
}

fn reject_flag_value(flag: &str, inline: Option<OsString>) -> Result<(), String> {
    if let Some(val) = inline {
        return Err(format!(
            "argument {flag}: ignored explicit argument '{}'",
            val.to_string_lossy()
        ));
    }
    Ok(())
}

fn take_option_value(
    flag: &str,
    inline: Option<OsString>,
    rest: &[OsString],
    index: &mut usize,
) -> Result<OsString, String> {
    if let Some(val) = inline {
        *index += 1;
        return Ok(val);
    }
    if *index + 1 >= rest.len() {
        return Err(format!("argument {flag}: expected one argument"));
    }
    let next = &rest[*index + 1];
    if next == "--" || is_option_like(next) {
        return Err(format!("argument {flag}: expected one argument"));
    }
    *index += 2;
    Ok(next.clone())
}

fn os_to_string(flag: &str, value: OsString) -> Result<String, String> {
    value
        .into_string()
        .map_err(|_| format!("argument {flag}: value must be valid UTF-8"))
}

fn parse_single_input(cmd: &'static str, rest: &[OsString]) -> Result<ParseOutcome, String> {
    let mut positionals: Vec<PathBuf> = Vec::new();
    let mut after_sep = false;
    let mut i = 0usize;

    while i < rest.len() {
        let tok = &rest[i];
        if after_sep {
            positionals.push(PathBuf::from(tok));
            i += 1;
            continue;
        }
        if tok == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if let Some((flag, inline)) = split_option(tok) {
            match flag.as_str() {
                "-h" | "--help" => {
                    reject_flag_value(&flag, inline)?;
                    return Ok(ParseOutcome::Help(subcommand_help(cmd)));
                }
                "--json" => {
                    reject_flag_value(&flag, inline)?;
                    i += 1;
                }
                _ => return Err(format!("unrecognized arguments: {}", tok.to_string_lossy())),
            }
        } else {
            positionals.push(PathBuf::from(tok));
            i += 1;
        }
    }

    if positionals.is_empty() {
        return Err("the following arguments are required: input".to_string());
    }
    if positionals.len() > 1 {
        return Err(format!("unrecognized arguments: {}", positionals[1].to_string_lossy()));
    }
    let input = positionals.remove(0);
    let parsed = match cmd {
        "inspect" => Command::Inspect { input },
        "fields" => Command::Fields { input },
        "verify" => Command::Verify { input },
        _ => unreachable!(),
    };
    Ok(ParseOutcome::Command(parsed))
}

fn parse_memory(rest: &[OsString]) -> Result<ParseOutcome, String> {
    let mut positionals: Vec<PathBuf> = Vec::new();
    let mut compare: Option<PathBuf> = None;
    let mut raw = false;
    let mut after_sep = false;
    let mut i = 0usize;

    while i < rest.len() {
        let tok = &rest[i];
        if after_sep {
            positionals.push(PathBuf::from(tok));
            i += 1;
            continue;
        }
        if tok == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if let Some((flag, inline)) = split_option(tok) {
            match flag.as_str() {
                "-h" | "--help" => {
                    reject_flag_value(&flag, inline)?;
                    return Ok(ParseOutcome::Help(subcommand_help("memory")));
                }
                "--json" => {
                    reject_flag_value(&flag, inline)?;
                    i += 1;
                }
                "--raw" => {
                    reject_flag_value(&flag, inline)?;
                    raw = true;
                    i += 1;
                }
                "--compare" => {
                    let val = take_option_value("--compare", inline, rest, &mut i)?;
                    compare = Some(PathBuf::from(val));
                }
                _ => return Err(format!("unrecognized arguments: {}", tok.to_string_lossy())),
            }
        } else {
            positionals.push(PathBuf::from(tok));
            i += 1;
        }
    }

    if positionals.is_empty() {
        return Err("the following arguments are required: input".to_string());
    }
    if positionals.len() > 1 {
        return Err(format!("unrecognized arguments: {}", positionals[1].to_string_lossy()));
    }
    Ok(ParseOutcome::Command(Command::Memory {
        input: positionals.remove(0),
        compare,
        raw,
    }))
}

fn parse_edit(rest: &[OsString]) -> Result<ParseOutcome, String> {
    let mut positionals: Vec<PathBuf> = Vec::new();
    let mut set_values: Vec<String> = Vec::new();
    let mut changes: Option<PathBuf> = None;
    let mut expect_sha256: Option<String> = None;
    let mut dry_run = false;
    let mut after_sep = false;
    let mut i = 0usize;

    while i < rest.len() {
        let tok = &rest[i];
        if after_sep {
            positionals.push(PathBuf::from(tok));
            i += 1;
            continue;
        }
        if tok == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if let Some((flag, inline)) = split_option(tok) {
            match flag.as_str() {
                "-h" | "--help" => {
                    reject_flag_value(&flag, inline)?;
                    return Ok(ParseOutcome::Help(subcommand_help("edit")));
                }
                "--json" => {
                    reject_flag_value(&flag, inline)?;
                    i += 1;
                }
                "--dry-run" => {
                    reject_flag_value(&flag, inline)?;
                    dry_run = true;
                    i += 1;
                }
                "--set" => {
                    let val = take_option_value("--set", inline, rest, &mut i)?;
                    set_values.push(os_to_string("--set", val)?);
                }
                "--changes" => {
                    let val = take_option_value("--changes", inline, rest, &mut i)?;
                    changes = Some(PathBuf::from(val));
                }
                "--expect-sha256" => {
                    let val = take_option_value("--expect-sha256", inline, rest, &mut i)?;
                    expect_sha256 = Some(os_to_string("--expect-sha256", val)?);
                }
                _ => return Err(format!("unrecognized arguments: {}", tok.to_string_lossy())),
            }
        } else {
            positionals.push(PathBuf::from(tok));
            i += 1;
        }
    }

    if positionals.is_empty() {
        return Err("the following arguments are required: input".to_string());
    }
    if positionals.len() > 2 {
        return Err(format!("unrecognized arguments: {}", positionals[2].to_string_lossy()));
    }
    let mut iter = positionals.into_iter();
    let input = iter.next().expect("checked non-empty");
    let output = iter.next();
    Ok(ParseOutcome::Command(Command::Edit {
        input,
        output,
        set_values,
        changes,
        expect_sha256,
        dry_run,
    }))
}

fn parse_import(rest: &[OsString]) -> Result<ParseOutcome, String> {
    let mut positionals: Vec<PathBuf> = Vec::new();
    let mut sections: Option<String> = None;
    let mut include_opt_in = false;
    let mut dry_run = false;
    let mut after_sep = false;
    let mut i = 0usize;

    while i < rest.len() {
        let tok = &rest[i];
        if after_sep {
            positionals.push(PathBuf::from(tok));
            i += 1;
            continue;
        }
        if tok == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if let Some((flag, inline)) = split_option(tok) {
            match flag.as_str() {
                "-h" | "--help" => {
                    reject_flag_value(&flag, inline)?;
                    return Ok(ParseOutcome::Help(subcommand_help("import")));
                }
                "--json" => {
                    reject_flag_value(&flag, inline)?;
                    i += 1;
                }
                "--include-opt-in" => {
                    reject_flag_value(&flag, inline)?;
                    include_opt_in = true;
                    i += 1;
                }
                "--dry-run" => {
                    reject_flag_value(&flag, inline)?;
                    dry_run = true;
                    i += 1;
                }
                "--sections" => {
                    let val = take_option_value("--sections", inline, rest, &mut i)?;
                    sections = Some(os_to_string("--sections", val)?);
                }
                _ => return Err(format!("unrecognized arguments: {}", tok.to_string_lossy())),
            }
        } else {
            positionals.push(PathBuf::from(tok));
            i += 1;
        }
    }

    let mut missing: Vec<&str> = Vec::new();
    if positionals.is_empty() {
        missing.push("input");
    }
    if positionals.len() < 2 {
        missing.push("donor");
    }
    if sections.is_none() {
        missing.push("--sections");
    }
    if !missing.is_empty() {
        return Err(format!("the following arguments are required: {}", missing.join(", ")));
    }
    if positionals.len() > 3 {
        return Err(format!("unrecognized arguments: {}", positionals[3].to_string_lossy()));
    }
    let mut iter = positionals.into_iter();
    let input = iter.next().expect("checked >= 2");
    let donor = iter.next().expect("checked >= 2");
    let output = iter.next();
    Ok(ParseOutcome::Command(Command::Import {
        input,
        donor,
        output,
        sections: sections.expect("checked Some"),
        include_opt_in,
        dry_run,
    }))
}

fn parse_vfe_layout(rest: &[OsString]) -> Result<ParseOutcome, String> {
    let mut positionals: Vec<PathBuf> = Vec::new();
    let mut output: Option<PathBuf> = None;
    let mut after_sep = false;
    let mut i = 0usize;

    while i < rest.len() {
        let tok = &rest[i];
        if after_sep {
            positionals.push(PathBuf::from(tok));
            i += 1;
            continue;
        }
        if tok == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if let Some((flag, inline)) = split_option(tok) {
            match flag.as_str() {
                "-h" | "--help" => {
                    reject_flag_value(&flag, inline)?;
                    return Ok(ParseOutcome::Help(subcommand_help("vfe-layout")));
                }
                "--json" => {
                    reject_flag_value(&flag, inline)?;
                    i += 1;
                }
                "--output" => {
                    let val = take_option_value("--output", inline, rest, &mut i)?;
                    output = Some(PathBuf::from(val));
                }
                _ => return Err(format!("unrecognized arguments: {}", tok.to_string_lossy())),
            }
        } else {
            positionals.push(PathBuf::from(tok));
            i += 1;
        }
    }

    if positionals.is_empty() {
        return Err("the following arguments are required: PAYLOAD".to_string());
    }
    if positionals.len() > 1 {
        return Err(format!("unrecognized arguments: {}", positionals[1].to_string_lossy()));
    }
    Ok(ParseOutcome::Command(Command::VfeLayout {
        input: positionals.remove(0),
        output,
    }))
}

fn parse_normalize(rest: &[OsString]) -> Result<ParseOutcome, String> {
    let mut positionals: Vec<PathBuf> = Vec::new();
    let mut representation: Option<String> = None;
    let mut after_sep = false;
    let mut i = 0usize;

    while i < rest.len() {
        let tok = &rest[i];
        if after_sep {
            positionals.push(PathBuf::from(tok));
            i += 1;
            continue;
        }
        if tok == "--" {
            after_sep = true;
            i += 1;
            continue;
        }
        if let Some((flag, inline)) = split_option(tok) {
            match flag.as_str() {
                "-h" | "--help" => {
                    reject_flag_value(&flag, inline)?;
                    return Ok(ParseOutcome::Help(subcommand_help("normalize")));
                }
                "--json" => {
                    reject_flag_value(&flag, inline)?;
                    i += 1;
                }
                "--representation" => {
                    let val = take_option_value("--representation", inline, rest, &mut i)?;
                    let rep = os_to_string("--representation", val)?;
                    if !KNOWN_REPRESENTATIONS.contains(&rep.as_str()) {
                        let choices = KNOWN_REPRESENTATIONS
                            .iter()
                            .map(|c| format!("'{c}'"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(format!(
                            "argument --representation: invalid choice: '{rep}' (choose from {choices})"
                        ));
                    }
                    representation = Some(rep);
                }
                _ => return Err(format!("unrecognized arguments: {}", tok.to_string_lossy())),
            }
        } else {
            positionals.push(PathBuf::from(tok));
            i += 1;
        }
    }

    let mut missing: Vec<&str> = Vec::new();
    if positionals.is_empty() {
        missing.push("input");
    }
    if positionals.len() < 2 {
        missing.push("output");
    }
    if !missing.is_empty() {
        return Err(format!("the following arguments are required: {}", missing.join(", ")));
    }
    if positionals.len() > 2 {
        return Err(format!("unrecognized arguments: {}", positionals[2].to_string_lossy()));
    }
    let mut iter = positionals.into_iter();
    let input = iter.next().expect("checked len == 2");
    let output = iter.next().expect("checked len == 2");
    Ok(ParseOutcome::Command(Command::Normalize {
        input,
        output,
        representation,
    }))
}

fn root_help() -> String {
    concat!(
        "usage: nvbios [-h] [--version] [--json]\n",
        "              {inspect,fields,verify,memory,edit,import,vfe-layout,normalize,gui} ...\n\n",
        "Versioned JSON command line for offline VBIOS editing.\n\n",
        "positional arguments:\n",
        "  {inspect,fields,verify,memory,edit,import,vfe-layout,normalize,gui}\n",
        "    inspect             inspect identity, format, integrity and capabilities\n",
        "    fields              list typed editable and read-only fields\n",
        "    verify              validate all integrity checks known for this format\n",
        "    memory              read-only memory configurations, clock bands, timings and board profile\n",
        "    edit                stage changes and save a new archival ROM\n",
        "    import              copy the editable values of chosen sections from another ROM of the same family and save a new archival ROM\n",
        "    vfe-layout          print the runtime VFE layout document of a GB20x payload with runtime voltage-offset hooks (for runtime offset tools): the document itself, not the result envelope\n",
        "    normalize           export a validated single-chain driver payload\n",
        "    gui                 open the standalone graphical VBIOS editor\n\n",
        "options:\n",
        "  -h, --help            show this help message and exit\n",
        "  --version             show program's version number and exit\n",
        "  --json                JSON is the default command output\n",
    )
    .to_string()
}

fn subcommand_help(cmd: &str) -> String {
    match cmd {
        "inspect" => "usage: nvbios inspect [-h] [--json] input\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n".to_string(),
        "fields" => "usage: nvbios fields [-h] [--json] input\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n".to_string(),
        "verify" => "usage: nvbios verify [-h] [--json] input\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n".to_string(),
        "memory" => concat!(
            "usage: nvbios memory [-h] [--compare ROM] [--raw] [--json] input\n\n",
            "options:\n",
            "  -h, --help     show this help message and exit\n",
            "  --compare ROM  report per section whether ROM is identical or differs\n",
            "  --raw          add the undecoded board profile bytes (with --compare: both reports)\n",
            "  --json\n",
        ).to_string(),
        "edit" => concat!(
            "usage: nvbios edit [-h] [--set FIELD=VALUE] [--changes CHANGES]\n",
            "                   [--expect-sha256 EXPECT_SHA256] [--dry-run] [--json]\n",
            "                   input [output]\n\n",
            "options:\n",
            "  -h, --help            show this help message and exit\n",
            "  --set FIELD=VALUE\n",
            "  --changes CHANGES     JSON object containing field values\n",
            "  --expect-sha256 EXPECT_SHA256\n",
            "                        require this source SHA-256\n",
            "  --dry-run             validate and show the manifest without writing\n",
            "  --json\n",
        ).to_string(),
        "import" => concat!(
            "usage: nvbios import [-h] --sections LIST [--include-opt-in] [--dry-run]\n",
            "                     [--json]\n",
            "                     input donor [output]\n\n",
            "positional arguments:\n",
            "  input             ROM to change\n",
            "  donor             ROM to copy the values from\n",
            "  output            new ROM to write (not needed with --dry-run)\n\n",
            "options:\n",
            "  -h, --help        show this help message and exit\n",
            "  --sections LIST   comma-separated: power, voltage, clocks, current, fans\n",
            "  --include-opt-in  also import opt-in (advanced) fields; fan curve levels come with their curve without it\n",
            "  --dry-run         report what would be imported without writing\n",
            "  --json\n",
        ).to_string(),
        "vfe-layout" => concat!(
            "usage: nvbios vfe-layout [-h] [--output FILE] [--json] PAYLOAD\n\n",
            "options:\n",
            "  -h, --help     show this help message and exit\n",
            "  --output FILE  write the document to FILE instead of printing it (an existing FILE is replaced atomically); the result envelope reports it\n",
            "  --json         changes nothing: the document is JSON\n",
        ).to_string(),
        "normalize" => concat!(
            "usage: nvbios normalize [-h]\n",
            "                        [--representation {ada-relocated-v1,ada-relocated-v2,ampere-relocated-v1,turing-e0-end-v1}]\n",
            "                        [--json]\n",
            "                        input output\n\n",
            "options:\n",
            "  -h, --help            show this help message and exit\n",
            "  --representation {ada-relocated-v1,ada-relocated-v2,ampere-relocated-v1,turing-e0-end-v1}\n",
            "                        Ada: relocate tables so the loaded image fits the 512 KiB GSP limit; v1: reviewed layouts only; v2: experimental, layout derived from the ROM, refused unless verified. ampere-relocated-v1: experimental GA102-GA107 export without the EFI image. turing-e0-end-v1: experimental Turing export whose chain ends at its last data image\n",
            "  --json\n",
        ).to_string(),
        _ => root_help(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os_args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn accepts_repeated_leading_json_and_intermixed_edit_import() {
        let parsed = parse(&os_args(&[
            "--json",
            "--json",
            "edit",
            "in.rom",
            "--set",
            "power_max_w=850",
            "--set=gpc_offset_min_mhz=-1500",
            "out.rom",
            "--json",
        ]))
        .unwrap();
        assert_eq!(
            parsed,
            ParseOutcome::Command(Command::Edit {
                input: PathBuf::from("in.rom"),
                output: Some(PathBuf::from("out.rom")),
                set_values: vec!["power_max_w=850".to_string(), "gpc_offset_min_mhz=-1500".to_string(),],
                changes: None,
                expect_sha256: None,
                dry_run: false,
            })
        );

        let imp = parse(&os_args(&[
            "--json",
            "import",
            "target.rom",
            "donor.rom",
            "--sections",
            "power,fans",
            "out.rom",
        ]))
        .unwrap();
        assert_eq!(
            imp,
            ParseOutcome::Command(Command::Import {
                input: PathBuf::from("target.rom"),
                donor: PathBuf::from("donor.rom"),
                output: Some(PathBuf::from("out.rom")),
                sections: "power,fans".to_string(),
                include_opt_in: false,
                dry_run: false,
            })
        );
    }

    #[test]
    fn preserves_double_dash_for_dash_prefixed_filenames() {
        let parsed = parse(&os_args(&[
            "edit",
            "--set",
            "power_max_w=850",
            "--",
            "-input.rom",
            "-output.rom",
        ]))
        .unwrap();
        assert_eq!(
            parsed,
            ParseOutcome::Command(Command::Edit {
                input: PathBuf::from("-input.rom"),
                output: Some(PathBuf::from("-output.rom")),
                set_values: vec!["power_max_w=850".to_string()],
                changes: None,
                expect_sha256: None,
                dry_run: false,
            })
        );
    }

    #[test]
    fn gui_forwards_all_args_verbatim() {
        let parsed = parse(&os_args(&["gui", "--help", "--lang", "es", "source with spaces.rom"])).unwrap();
        assert_eq!(
            parsed,
            ParseOutcome::Gui(os_args(&["--help", "--lang", "es", "source with spaces.rom"]))
        );
    }

    #[test]
    fn rejects_invalid_representation_and_removed_commands() {
        assert!(parse(&os_args(&[
            "normalize",
            "a.rom",
            "b.rom",
            "--representation",
            "bogus-v9"
        ]))
        .is_err());
        assert!(parse(&os_args(&["driver", "inspect", "tree"])).is_err());
        assert!(parse(&os_args(&["system", "status"])).is_err());
        assert!(parse(&os_args(&[])).is_err());
    }
}
