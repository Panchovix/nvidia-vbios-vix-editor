#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

use std::env;
use std::process::ExitCode;

use nvbios_gui::arguments::{parse_env_arguments, ParseOutcome};

fn has_version_flag() -> bool {
    for arg in env::args().skip(1) {
        if arg == "--" {
            break;
        }
        if arg == "--version" || arg == "-V" {
            return true;
        }
    }
    false
}

fn main() -> ExitCode {
    if has_version_flag() {
        println!("nvbios-editor {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let args = match parse_env_arguments() {
        Ok(ParseOutcome::Help(help)) => {
            print!("{help}");
            return ExitCode::SUCCESS;
        }
        Ok(ParseOutcome::Parsed(args)) => args,
        Err(err) => {
            eprint!("{err}");
            return ExitCode::from(err.exit_code as u8);
        }
    };

    match nvbios_gui::app::run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("nvbios-editor: {err}");
            ExitCode::FAILURE
        }
    }
}
