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
| `nvidia-vbios-vix-editor-<version>-linux-x86_64.tar.gz` | Linux: editor window (`nvbios-gui`) and command line (`nvbios`) |
| `nvbios-<version>-linux-x86_64` | Linux: command line only, one file |
| `nvbios-gui.exe` | Windows: editor window, one file with its own GTK 4 |
| `nvbios.exe` | Windows: command line, one file |
| `SHA256SUMS` | checksums: `sha256sum -c SHA256SUMS`, or `Get-FileHash FILE` in PowerShell |

## Requirements

Windows: Windows 10 or 11, x86_64. Nothing else; `nvbios-gui.exe` carries its own GTK 4.

Linux:

- x86_64 with glibc 2.39 or newer: Ubuntu 24.04+, Debian 13+, Fedora 40+, Arch and
  derivatives.
- Editor window: GTK 4.14+ and the GObject Introspection runtime.
  - Ubuntu / Debian: `sudo apt install libgtk-4-1 libgirepository-1.0-1`
  - Fedora: `sudo dnf install gtk4 gobject-introspection`
  - Arch: `sudo pacman -S gtk4 gobject-introspection-runtime`
- Command line: nothing else.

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
./nvbios-gui                     # editor window (English)
./nvbios-gui --lang es card.rom  # Spanish, with a ROM
./nvbios fields card.rom         # JSON list of the fields
./nvbios memory card.rom         # read-only memory tables (JSON)
./nvbios edit card.rom out.rom --set power_max_w=700
./nvbios import card.rom other.rom out.rom --sections fans
```

Windows: double-click `nvbios-gui.exe`. The first start unpacks its GTK runtime to
`%LOCALAPPDATA%\NVIDIA VBIOS Vix Editor` (a few seconds); later starts reuse it. From a
terminal:

```powershell
.\nvbios-gui.exe --lang es card.rom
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

### Startup environment

The compiled application isolates import search paths and disables site imports.
CPython still reads some startup variables before the application's recovery code
runs. Invalid `PYTHONMALLOC` or `PYTHONHASHSEED` values can therefore stop startup.
If those variables are set by another Python environment, launch with:

```sh
env -u PYTHONMALLOC -u PYTHONDEVMODE -u PYTHONHASHSEED ./nvbios --version
env -u PYTHONMALLOC -u PYTHONDEVMODE -u PYTHONHASHSEED ./nvbios-gui
```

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

Python 3.11 or newer. The command line uses only the standard library; the editor window also
needs PyGObject with GTK 4.10 or newer:

- Ubuntu / Debian: `sudo apt install python3-gi gir1.2-gtk-4.0`
- Fedora: `sudo dnf install python3-gobject gtk4`
- Arch: `sudo pacman -S python-gobject gtk4`
- Windows: in an [MSYS2](https://www.msys2.org) UCRT64 shell,
  `pacman -S mingw-w64-ucrt-x86_64-python mingw-w64-ucrt-x86_64-python-gobject mingw-w64-ucrt-x86_64-gtk4`

```sh
git clone https://github.com/Panchovix/nvidia-vbios-vix-editor
cd nvidia-vbios-vix-editor
./nvbios fields card.rom                 # Windows (MSYS2): python nvbios fields card.rom
./nvbios edit card.rom out.rom --set power_max_w=700 --dry-run
./nvbios gui --lang es card.rom
```

`inspect`, `fields`, `verify`, `edit` and `normalize` print one JSON document,
`{"ok": true, "result": ...}`, or `{"ok": false, "error": {...}}` with exit status 2. On Windows,
start the window with `GSK_RENDERER=cairo python nvbios gui`: GTK's OpenGL renderer aborts on some
NVIDIA desktops, and the release programs choose cairo for the same reason. Over SSH the window
uses its built-in file picker; see `docs/gui.md`.

To install it, give it a virtual environment of its own. The Linux loader installs the same
`nvidia_vbios` package and `nvbios` command, so the two cannot share one:

```sh
python3 -m venv --system-site-packages .venv   # the system site-packages provide PyGObject
.venv/bin/pip install .
.venv/bin/nvbios --version
.venv/bin/nvbios-editor --lang es
```

The tests build small synthetic ROM structures; no VBIOS image is needed:

```sh
PYTHONPATH=src python3 -m unittest discover -s tests
```

The GTK window test is opt-in; see `docs/gui.md`. More documentation: `docs/editor-api.md`
(formats, editor API and limitations), `docs/extended-fields.md` (voltage, OCP, memory and fan
fields) and `docs/gui.md` (the window; in Spanish, `docs/gui_es.md`).

## Build

The release programs are compiled with Nuitka from this tree by the scripts in `tools/release/`.
Their version is `__version__` in `src/nvidia_vbios/__init__.py`.

- Linux: in a clean checkout with podman, `tools/release/build.sh X.Y.Z`. It builds in an
  Ubuntu 24.04 container (the oldest supported glibc and GTK), runs the tests first, and writes
  the archive, the one-file `nvbios` and `SHA256SUMS` to `dist/release-X.Y.Z/`.
- Windows: the *windows-release* GitHub Actions workflow (`.github/workflows/windows.yml`) builds
  `nvbios-gui.exe`, `nvbios.exe` and their third-party notices as a workflow artifact. Only the
  repository owner starts it, with *Run workflow* or by pushing a `vX.Y.Z` tag that matches the
  version. To build locally: an MSYS2 UCRT64 shell with the packages that workflow installs,
  Nuitka 4.2.2 and Zig 0.16.0 on `PATH`, then `VERSION=X.Y.Z tools/release/build-windows.sh`
  (output in `dist-windows/`).

## Contributing

Issues and pull requests are welcome. Run the tests before you open a pull request.
The maintainers port accepted changes into the project themselves, so a merged change
can land as a different commit from your branch. Contributions are licensed under
GPL-3.0-or-later, like the rest of the project.

Pull requests, forks included, run the unit tests on Linux (`.github/workflows/tests.yml`).

## Acknowledgements

Thanks to **@pantsoftime** ([overclock.net](https://www.overclock.net)), whose original GB202 VBIOS
editor and `vbios_override` patch this project builds on. Thanks also to @b00nza.

## License

Copyright (C) 2026 panchovix. GNU General Public License v3.0 or later (`GPL-3.0-or-later`), see
[LICENSE](LICENSE): you can use, study, change and share it, and changed versions you share must stay
under the same license. There is no warranty, to the extent permitted by law.

The source code is at <https://github.com/Panchovix/nvidia-vbios-vix-editor>; the tag `v<version>` matches
each release. The binaries also contain third-party components under their own licenses: see
THIRD_PARTY_NOTICES.md, which also says where to get their source code. Binary releases up to 0.1.13 were
distributed under a freeware license agreement.
