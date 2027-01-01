# NVIDIA VBIOS Vix Editor

Offline VBIOS Editor for Blackwell 2.0 (GB2XX) cards, Ada (AD1XX), Ampere (GA1XX) and Turing (TU1XX) GPUs.

Use them via a loader, [NVIDIA Linux VBIOS Vix Loader](https://github.com/Panchovix/nvidia-linux-vbios-vix-loader) for Linux.

On Windows, [NVIDIA Windows VBIOS Vix Loader](https://github.com/Panchovix/nvidia-windows-vbios-vix-loader) or mVolt+ (Blackwell only) with BIOS override.

**Not affiliated with, endorsed by or sponsored by NVIDIA Corporation.** NVIDIA and
GeForce are trademarks of NVIDIA Corporation.

> [!CAUTION]
> **You use this software entirely at your own risk.** Any modification you make with it,
> anything derived from it or from its output, and any damage that results, is solely your
> responsibility. See [Read before using an edited image](docs/edited-images.md).

## Download

From the Releases page:

| File | Contents |
|---|---|
| `nvidia-vbios-vix-editor-<version>-linux-x86_64.tar.gz` | Linux: editor window (`nvbios-editor`), command line (`nvbios`) and docs |
| `nvbios-editor-<version>-linux-x86_64` | Linux: editor window only, one standalone binary |
| `nvbios-<version>-linux-x86_64` | Linux: command line only, one standalone binary |
| `nvidia-vbios-vix-editor-<version>-windows-x86_64.zip` | Windows: editor window (`nvbios-editor.exe`), command line (`nvbios.exe`) and docs |
| `nvbios-editor.exe` | Windows: editor window, one standalone binary |
| `nvbios.exe` | Windows: command line, one standalone binary |
| `SHA256SUMS.txt` | checksums: `sha256sum -c SHA256SUMS.txt`, or `Get-FileHash FILE` in PowerShell |

## Requirements

Windows: Windows 10 or 11, x86_64. Nothing else: both binaries statically link the C runtime,
import standard System32 DLLs only and run directly with zero unpacking.

Linux: x86_64 with glibc 2.39 or newer (Ubuntu 24.04+, Debian 13+, Fedora 40+, Arch and
derivatives). Nothing else is required for the command line or the editor window: no GTK 4
or Python is needed.

## Your VBIOS image

The editor does not include any VBIOS. You provide the image of your own card, for
example:

- Windows: GPU-Z, with the arrow next to the BIOS version and *Save to file…*.
- Linux: `nvflash --save card.rom` (reading only; never write an edited image with
  nvflash).

Keep the original file: the editor never modifies it and always saves a new copy.

## Use

Linux:

```sh
tar xf nvidia-vbios-vix-editor-<version>-linux-x86_64.tar.gz
cd nvidia-vbios-vix-editor-<version>
./nvbios-editor                     # editor window (English)
./nvbios-editor --lang es card.rom  # Spanish, with a ROM
./nvbios fields card.rom            # JSON list of the fields
./nvbios memory card.rom            # read-only memory tables (JSON)
./nvbios edit card.rom out.rom --set power_max_w=700
./nvbios import card.rom other.rom out.rom --sections fans
```

Windows: double-click `nvbios-editor.exe`. From a terminal:

```powershell
.\nvbios-editor.exe --lang es card.rom
.\nvbios.exe fields card.rom
.\nvbios.exe edit card.rom out.rom --set power_max_w=700
```

## Screenshots

<table>
<tr>
<td align="center"><a href="https://github.com/Panchovix/nvidia-vbios-vix-editor/raw/main/docs/screenshots/gb202-rtx5090.png"><img src="https://github.com/Panchovix/nvidia-vbios-vix-editor/raw/main/docs/screenshots/gb202-rtx5090.png" width="280" alt="RTX 5090 (GB202)"></a><br>RTX 5090 (GB202): changes verified while typing</td>
<td align="center"><a href="https://github.com/Panchovix/nvidia-vbios-vix-editor/raw/main/docs/screenshots/gb203-rtx5080.png"><img src="https://github.com/Panchovix/nvidia-vbios-vix-editor/raw/main/docs/screenshots/gb203-rtx5080.png" width="280" alt="RTX 5080 (GB203)"></a><br>RTX 5080 (GB203): image just opened</td>
<td align="center"><a href="https://github.com/Panchovix/nvidia-vbios-vix-editor/raw/main/docs/screenshots/gb205-rtx5070.png"><img src="https://github.com/Panchovix/nvidia-vbios-vix-editor/raw/main/docs/screenshots/gb205-rtx5070.png" width="280" alt="RTX 5070 (GB205)"></a><br>RTX 5070 (GB205): single rail, current in A, fans</td>
</tr>
</table>

The programs are not code-signed, so Windows SmartScreen may warn the first time:
choose *More info*, then *Run anyway*.

The editor window verifies each change while you type and saves a new ROM plus a JSON
manifest. The original file is never modified. On Windows it follows the light or dark app
mode; *File options > Theme* (or `--theme light` / `--theme dark`) changes it.

**Shunt multiplier (x)**: on a shunt-modded card, type the shunt factor (for example 2) and
the board power, PCIe slot and 12 V input current rows also show about the real limit, the
value times the factor. It is display only: the saved ROM keeps the values in the fields. It
assumes the same factor on every 12 V input shunt; NVVDD/MSVDD output current limits are
measured by the VRM and are not scaled.

## Detailed Description

Offline editor for NVIDIA Blackwell (GB20x), Ada (AD10x), Ampere (GA10x) and Turing (TU10x/TU11x) VBIOS images.
It edits when applicable: power limits, voltage ceilings, the minimum voltage
(VMIN), clock offset ranges, 12 V input current and output OCP limits, fan PWM frequency, fan channels,
per-channel fan speed limits, the stored fan curves, zero RPM and, on Blackwell, the fan RPM control.
A read-only **Memory** section (all four families) shows the memory configurations, the memory clock bands and
their timing entries with decoded values and, on Blackwell, an undecoded board memory-training profile, and tells
whether another ROM's tables are identical or differ. **Import from ROM…** copies the values of chosen sections
(for example the fan settings; Blackwell board power and Turing VMIN often need the advanced fields too, as does a
fan curve that starts below this ROM's zero RPM threshold) from another ROM of the same family as pending changes;
they are copied as stored numbers, so check that this board's hardware can take them.

## Read before using an edited image

Edited images keep the original cryptographic signature, which no longer matches. **Do not flash them
with `nvflash`.** Load them through a firmware override loader that accepts unsigned images. All
modifications and any resulting damage are strictly at your own risk. See
[Read before using an edited image](docs/edited-images.md) for the full disclaimer, Ada/Ampere/Turing
relocated loader payloads, experimental fields, recognized GPUs and laptop Dynamic Boost / TGP behavior.

## Run from source

Rust 1.92 or newer (Cargo and `rustc`, with Visual Studio MSVC build tools on Windows). No
Python, GTK or MSYS2 runtime is needed:

```sh
git clone https://github.com/Panchovix/nvidia-vbios-vix-editor
cd nvidia-vbios-vix-editor
cargo build --release --locked
./target/release/nvbios fields card.rom
./target/release/nvbios edit card.rom out.rom --set power_max_w=700 --dry-run
./target/release/nvbios-editor --lang es card.rom
```

On Windows, run `.\target\release\nvbios.exe` and `.\target\release\nvbios-editor.exe`.
`nvbios gui` also launches the sibling `nvbios-editor` binary with the same options.

`inspect`, `fields`, `verify`, `memory`, `edit`, `import` and `normalize` print one JSON
document, `{"ok": true, "result": ...}`, or `{"ok": false, "error": {...}}` with exit status 2
(`vfe-layout` prints the raw layout JSON document). The editor window renders on the CPU
(`iced` + `tiny-skia`) with no OpenGL or Vulkan dependency. Over SSH or without a desktop
portal, it uses its built-in file browser; see `docs/gui.md`.

The test suite builds small synthetic ROM structures and runs headless GUI tests with no VBIOS
image or display server needed:

```sh
cargo test --locked
```

More documentation: `docs/edited-images.md` (safety, loaders, relocated payloads and laptops),
`docs/editor-api.md` (formats, editor API and limitations), `docs/extended-fields.md` (voltage,
OCP, memory and fan fields) and `docs/gui.md` (the window; in Spanish, `docs/gui_es.md`).

## Build

The release binaries are compiled directly from the Cargo workspace in this repository. Their
version is `workspace.package.version` in `Cargo.toml`, and the Windows manifests and
`VERSIONINFO` resource templates are in `windows/`.

- Local release build: `cargo build --release --locked` produces `target/release/nvbios` and
  `target/release/nvbios-editor` (`.exe` on Windows; `.cargo/config.toml` applies `+crt-static`,
  Control Flow Guard, `/DEPENDENTLOADFLAG:0x800` and `/CETCOMPAT` on `x86_64-pc-windows-msvc`,
  and setting `NVBIOS_REQUIRE_RESOURCES=1` requires `rc.exe` to embed the manifests and version
  info from `windows/`).
- GitHub Actions: `.github/workflows/ci.yml` runs formatting, clippy, locked workspace tests,
  headless GUI tests and dependency checks on Linux (`ubuntu-24.04`) and Windows
  (`windows-latest`). `.github/workflows/release.yml` builds Linux and Windows release binaries,
  checks shared-library / System32 DLL allowlists, PE hardening flags, embedded manifests,
  `VERSIONINFO` and baseline x86-64 ISA (zero AVX-512 `zmm` instructions), and publishes a
  GitHub Release with `SHA256SUMS.txt` when the repository owner runs the workflow or pushes a
  `vX.Y.Z` tag matching `Cargo.toml`.

## Contributing

Issues and pull requests are welcome. Run `cargo test --locked` before you open a pull request.
The maintainers port accepted changes into the project themselves, so a merged change
can land as a different commit from your branch. Contributions are licensed under
GPL-3.0-or-later, like the rest of the project.

Pull requests, forks included, run formatting, clippy, unit tests and headless GUI tests on
Linux and Windows (`.github/workflows/ci.yml`).

## Acknowledgements

Thanks to **@pantsoftime** ([overclock.net](https://www.overclock.net)), whose original GB202 VBIOS
editor and `vbios_override` patch this project builds on. Thanks also to @b00nza.

## License

Copyright (C) 2026-2027 panchovix. GNU General Public License v3.0 or later (`GPL-3.0-or-later`), see
[LICENSE](LICENSE): you can use, study, change and share it, and changed versions you share must stay
under the same license. There is no warranty, to the extent permitted by law.

The source code is at <https://github.com/Panchovix/nvidia-vbios-vix-editor>; the tag `v<version>` matches
each release. The binaries also contain third-party components under their own licenses: see
[NOTICE.md](NOTICE.md). Binary releases up to 0.1.13 were distributed under a freeware license
agreement.
