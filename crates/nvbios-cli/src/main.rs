//! Versioned JSON command line for offline VBIOS editing.

mod args;
mod format;
mod run;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<OsString> = std::env::args_os().skip(1).collect();
    let code = run::run(&argv);
    match u8::try_from(code) {
        Ok(byte) => ExitCode::from(byte),
        Err(_) => std::process::exit(code),
    }
}
