//! Windows resources for `nvbios-editor.exe`: Win32 VERSIONINFO and the single `asInvoker`
//! DPI-aware application manifest (`../../windows/nvbios-editor.{rc,manifest}`), compiled with
//! the Windows SDK `rc.exe` and linked into the `nvbios-editor` binary only.
//!
//! Zero build-dependencies: uses the Rust standard library only and runs on Windows MSVC builds
//! (`CARGO_CFG_WINDOWS`). On non-Windows hosts or targets the resources are skipped (with a cargo
//! warning when targeting Windows). Setting `NVBIOS_REQUIRE_RESOURCES=1` (used by release CI)
//! turns a skipped resource into a build error so a release binary never ships without its
//! manifest and version metadata.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

const PROGRAM: &str = "nvbios-editor";
const RC_TEMPLATE: &str = "nvbios-editor.rc";
const MANIFEST: &str = "nvbios-editor.manifest";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../windows/{RC_TEMPLATE}");
    println!("cargo:rerun-if-changed=../../windows/{MANIFEST}");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=NVBIOS_REQUIRE_RESOURCES");

    if let Err(message) = run() {
        eprintln!("error: {message}");
        process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let required = env::var("NVBIOS_REQUIRE_RESOURCES").is_ok_and(|value| value == "1");
    let target_windows = env::var_os("CARGO_CFG_WINDOWS").is_some();
    let target_msvc = env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|abi| abi == "msvc");

    // cfg!(windows) checks the host running this build script, not the compilation target.
    let skipped = if !target_windows {
        Some("the target is not Windows")
    } else if !target_msvc {
        Some("the target is not MSVC")
    } else if !cfg!(windows) {
        Some("rc.exe and link.exe require a build on Windows")
    } else {
        None
    };
    if let Some(reason) = skipped {
        return skip(reason, required, target_windows);
    }

    let Some(rc) = find_rc() else {
        return skip(
            "rc.exe was not found (set RC, or install the Windows SDK)",
            required,
            true,
        );
    };

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR is not set")?);
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let windows_dir = manifest_dir.join("..").join("..").join("windows");

    let template = read_text(&windows_dir.join(RC_TEMPLATE))?;
    if !template.contains("@VERSION@") || !template.contains("@VERSION_NUMBERS@") {
        return Err(format!(
            "windows/{RC_TEMPLATE} is missing @VERSION@ or @VERSION_NUMBERS@ placeholders"
        ));
    }

    let version = env::var("CARGO_PKG_VERSION").map_err(|_| "CARGO_PKG_VERSION is not set")?;
    let numbers = version_numbers()?;

    fs::copy(windows_dir.join(MANIFEST), out_dir.join(MANIFEST))
        .map_err(|error| format!("cannot copy windows/{MANIFEST}: {error}"))?;

    let script = template
        .replace("@VERSION_NUMBERS@", &numbers)
        .replace("@VERSION@", &rc_string(&version));
    let script_name = format!("{PROGRAM}.rc");
    let res_name = format!("{PROGRAM}.res");
    fs::write(out_dir.join(&script_name), script).map_err(|error| format!("cannot write {script_name}: {error}"))?;

    // rc.exe resolves the quoted manifest filename relative to its working directory.
    let status = Command::new(&rc)
        .current_dir(&out_dir)
        .args(["/nologo", "/fo", &res_name, &script_name])
        .status()
        .map_err(|error| format!("cannot run {}: {error}", rc.display()))?;
    if !status.success() {
        return Err(format!("{} failed on {script_name} ({status})", rc.display()));
    }

    // Link the compiled .res into the binary target only and pass /MANIFEST:NO so link.exe
    // does not synthesize a second manifest alongside the embedded resource.
    println!(
        "cargo:rustc-link-arg-bin={PROGRAM}={}",
        out_dir.join(&res_name).display()
    );
    println!("cargo:rustc-link-arg-bin={PROGRAM}=/MANIFEST:NO");
    Ok(())
}

/// Skip resource compilation: fatal when `NVBIOS_REQUIRE_RESOURCES=1`, warning on Windows targets.
fn skip(reason: &str, required: bool, warn: bool) -> Result<(), String> {
    if required {
        return Err(format!(
            "NVBIOS_REQUIRE_RESOURCES=1 but the Windows resources cannot be built: {reason}"
        ));
    }
    if warn {
        println!("cargo:warning=Windows resources (version information, manifest) skipped: {reason}");
    }
    Ok(())
}

/// Build the 4-component Win32 VERSIONINFO quad `major,minor,patch,0` from Cargo metadata.
fn version_numbers() -> Result<String, String> {
    let mut parts = Vec::with_capacity(4);
    for name in [
        "CARGO_PKG_VERSION_MAJOR",
        "CARGO_PKG_VERSION_MINOR",
        "CARGO_PKG_VERSION_PATCH",
    ] {
        let raw = env::var(name).map_err(|_| format!("{name} is not set"))?;
        let num: u16 = raw
            .parse()
            .map_err(|_| format!("{name}={raw:?} is not a valid u16 for VERSIONINFO"))?;
        parts.push(num.to_string());
    }
    parts.push("0".to_string());
    Ok(parts.join(","))
}

/// Locate `rc.exe`: `RC` env var first, then newest Windows Kits 10 x64 SDK, then `PATH`.
fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = env::var_os("RC").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(rc));
    }

    let program_files = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    let mut newest: Option<(Vec<u32>, PathBuf)> = None;
    if let Ok(entries) = fs::read_dir(program_files.join(r"Windows Kits\10\bin")) {
        for entry in entries.flatten() {
            let Some(version) = entry.file_name().to_str().and_then(kit_version) else {
                continue;
            };
            let rc = entry.path().join(r"x64\rc.exe");
            if rc.is_file() && newest.as_ref().is_none_or(|(best, _)| version > *best) {
                newest = Some((version, rc));
            }
        }
    }
    if let Some((_, rc)) = newest {
        return Some(rc);
    }

    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Parse `"10.0.22621.0"` into `[10, 0, 22621, 0]`; returns `None` for non-version entries.
fn kit_version(name: &str) -> Option<Vec<u32>> {
    let parts = name
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<Vec<u32>>>()?;
    (parts.len() == 4).then_some(parts)
}

/// Escape double quotes for a quoted `rc.exe` string literal.
fn rc_string(text: &str) -> String {
    text.replace('"', "\"\"")
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}
