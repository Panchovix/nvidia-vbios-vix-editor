# NVIDIA VBIOS Vix Editor

Offline VBIOS Editor for Blackwell 2.0 (GB2XX) cards, Ada (AD1XX), Ampere (GA1XX) and Turing (TU1XX) GPUs.

Use them via a loader, [NVIDIA Linux VBIOS Vix Loader](https://github.com/Panchovix/nvidia-linux-vbios-vix-loader) for Linux.

On Windows, [NVIDIA Windows VBIOS Vix Loader](https://github.com/Panchovix/nvidia-windows-vbios-vix-loader) or mVolt+ (Blackwell only) with BIOS override.

**Not affiliated with, endorsed by or sponsored by NVIDIA Corporation.** NVIDIA and
GeForce are trademarks of NVIDIA Corporation.

> [!CAUTION]
> **You use this software entirely at your own risk.** Any modification you make with it,
> anything derived from it or from its output, and any damage that results, is solely your
> responsibility. See [Read before using an edited image](#read-before-using-an-edited-image).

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

- Edited images keep the original cryptographic signature, which no longer matches.
  **Do not flash them with nvflash.** Load them through a firmware override method
  that accepts unsigned images. On Linux, the open
  [NVIDIA Linux VBIOS Vix Loader](https://github.com/Panchovix/nvidia-linux-vbios-vix-loader) loads them at
  boot; on Windows, the open
  [NVIDIA Windows VBIOS Vix Loader](https://github.com/Panchovix/nvidia-windows-vbios-vix-loader) loads them
  through the driver's registry override. Ada and Ampere GPUs read at most 512 KiB of the image, so they
  need a relocated payload: saving an edited Ada or Ampere copy in the editor window also saves it as
  `<name>-loader.bin`. From the command line:
  `nvbios normalize edited.rom payload.bin --representation ada-relocated-v2` (Ada, laptops included:
  their tables go into the unused FWSEC_DBG firmware slot) or `--representation ampere-relocated-v1`
  (Ampere GA102–GA107). Both are experimental; so far they have been loaded on an RTX 4090 and an RTX
  A2000, and an Ada laptop payload with the same layout on an RTX 4070 Laptop GPU through another override
  tool. Turing payloads fit without relocation:
  saving an edited Turing copy saves `<name>-loader.bin` (load it first) and `<name>-loader-e0end.bin`
  (`--representation turing-e0-end-v1`, to try if the first does not apply the edit); both have loaded
  on an RTX 2080 Ti through the Windows loader.
- **YOU ARE SOLELY RESPONSIBLE FOR WHAT YOU DO WITH THIS SOFTWARE.** Every modification
  you make, and any damage, malfunction, data loss or other harm to your hardware,
  your system or anything else that results from using this software or the images it
  produces, is entirely your own responsibility. The same applies to anything derived
  from the software or its output, such as edited images, files, tools or other works,
  whoever makes, shares or uses them. The author accepts no responsibility or liability
  of any kind for any of it. If you do not accept this, do not use the software.
- Fields marked *experimental* have not been tested on hardware on that GPU family, or only
  in part (their notes say what ran). A field without the mark was tested on some cards of
  the family (named in its notes), not on every card. Raising power, current or voltage
  limits can damage hardware.
- Recognized images: GB20x object-directory v3 (GB202, GB203, GB205, GB206, GB207). Ada (AD10x),
  Ampere (GA10x) and Turing (TU10x/TU11x) images are supported with the same restriction as any other
  image: they can be inspected, and only the fields validated for them can be edited.
- Laptops: RTX 50 laptop images with the notebook layout (among the reviewed ROMs the RTX 5050,
  5080 and 5090 Laptop GPU) are recognized by their tables, not by the device ID, so another RTX 50
  laptop image that shares that layout gets the same power fields. The output current limits
  are recognized by their rows the same way: NVVDD and MSVDD on the RTX 5080 and 5090 Laptop
  GPU, NVVDD alone on the single-rail RTX 5050 Laptop GPU. They are not tested on a laptop,
  the laptop's VRM was sized for the stock current, and raising them alone may not raise the
  power. On a laptop,
  Dynamic Boost (the NVIDIA platform framework on Windows, nvidia-powerd on Linux)
  requests the running power limit at runtime, and the power ceiling in the image only
  caps it. Monitoring tools show the stored ceiling, so raising **Board power ceiling**
  alone usually does not raise the running limit. On these laptops **Notebook base
  TGP** (under **Show advanced XOC-style fields**) edits a stored value. On
  one RTX 5090 Laptop GPU it acted as the base Dynamic Boost adds its boost to: the
  ceiling alone, or with only one of **Boot default board power** and **Notebook base
  TGP**, left the GPU at about 175 W, while all three raised together (190, 110 and 165 W, from
  175, 95 and 150 W) took it to about 185 W. To raise the running limit, raise the three
  together, the boot default by as many watts as you raise the base TGP, and keep the base
  TGP at or below the ceiling, which stays the cap. The RTX 5080 Laptop GPU and other laptops
  are not tested. The laptop's VRM, cooling and power adapter were sized for the stock
  limit, and a battery that drains while plugged in under full CPU and GPU load means the
  adapter falls short. The fans belong to the laptop, not to the image.
  On some RTX 40 and RTX Ada laptop ROMs the advanced **Notebook base TGP** field is experimental.
  It requires the reviewed 91-byte policy layout and stays between the boot default and the ceiling
  when edited. The Windows loader verified a ceiling-only edit on one RTX 4090 Laptop. Changing the base
  itself has not been tested on Ada.
  On one RTX 3050 6GB Laptop GPU (Ampere, on
  Windows) a lowered power ceiling applied, and raising the boot default together with the
  ceiling let it draw above its stock limit; on one RTX 3050 Ti Laptop GPU the same change
  gained only a few watts. Its ROM stores a low NVVDD output current limit (45 A, where an 80 W
  ROM of the same GPU stores 90 A), the likely cause, though not proven. **NVVDD output current
  limit ceiling** and **NVVDD output current limit, rated** (experimental, under **Show advanced
  XOC-style fields**) edit it; the limit likely protects the core VRM, which was sized for the
  stock value. On Turing, Ampere and RTX 50 laptops, **Expose runtime power limit** (experimental
  on Ampere and RTX 50, under **Show advanced XOC-style fields**) fills in the TGP entry that
  laptop images leave empty, so current drivers accept power limit changes from `nvidia-smi -pl`
  and MSI Afterburner, as drivers up to R525 did by themselves on Turing and Ampere laptops. On
  one RTX 2070 Laptop GPU on Windows the Afterburner slider then worked, with the limits at stock;
  other Turing laptops and the Ampere and RTX 50 laptops are not tested yet. The slider's 100 % is
  **Boot default board power** and its top is **Board power ceiling**, so to allow more, raise
  only the ceiling; nothing above the stock limit has been tried yet. While Dynamic Boost or the
  laptop's own power mode holds a request, it overrides the slider, and a raised ceiling may let
  it go above the stock limit by itself.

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

More documentation: `docs/editor-api.md` (formats, editor API and limitations),
`docs/extended-fields.md` (voltage, OCP, memory and fan fields) and `docs/gui.md` (the window;
in Spanish, `docs/gui_es.md`).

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

Copyright (C) 2026 panchovix. GNU General Public License v3.0 or later (`GPL-3.0-or-later`), see
[LICENSE](LICENSE): you can use, study, change and share it, and changed versions you share must stay
under the same license. There is no warranty, to the extent permitted by law.

The source code is at <https://github.com/Panchovix/nvidia-vbios-vix-editor>; the tag `v<version>` matches
each release. The binaries also contain third-party components under their own licenses: see
[NOTICE.md](NOTICE.md). Binary releases up to 0.1.13 were distributed under a freeware license
agreement.
