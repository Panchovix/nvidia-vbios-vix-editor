# Notice

NVIDIA VBIOS Vix Editor. Copyright (C) 2026-2027 panchovix.

This program is free software: you can redistribute it and/or modify it under the
terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later version.
It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY;
without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR
PURPOSE. The full license text is in `LICENSE`.

## NVIDIA format references

No NVIDIA source file is included. These NVIDIA publications were used only as
references for data layouts:

- Field locations for the recognized power, rail and VFE tables follow the
  NVIDIA-authored nvgpu `bios.h` structure definitions (MIT)
  (`https://github.com/OE4T/linux-nvgpu/blob/patches-rel-36/drivers/gpu/nvgpu/include/nvgpu/bios.h`),
  as cited in `crates/vbios-core/src/rom/tables/`.
- The BIT pointer and token structure follows NVIDIA's BIOS Information Table
  specification
  (`https://nvidia.github.io/open-gpu-doc/BIOS-Information-Table/BIOS-Information-Table.html`).
- The PCI device to architecture table in `crates/vbios-core/src/families.rs` lists
  IDs and product names from the supported GPU table of NVIDIA's open GPU kernel
  modules
  (`https://github.com/NVIDIA/open-gpu-kernel-modules/blob/615.71.09/README.md`, MIT).
  Its `EDITOR_ONLY` entry (10de:2501) comes from the PCI ID Repository (pci.ids).

NVIDIA and GeForce are trademarks of NVIDIA Corporation. This project is not
affiliated with or endorsed by NVIDIA.

## Rust toolchain and crates

The native `nvbios` and `nvbios-editor` binaries are compiled directly from Rust
source with zero bundled Python, GTK, MSYS2 or self-extracting runtimes. Besides
this project's code (GPL-3.0-or-later, `LICENSE`), released binaries link the
following permissively licensed components (exact crate versions are locked in
`Cargo.lock`):

| Component | License | Notes |
| --- | --- | --- |
| Rust standard library (`core`, `alloc`, `std`) | MIT OR Apache-2.0 (Unicode tables: Unicode-3.0) | Provided by the Rust toolchain |
| `serde`, `serde_json`, `sha2` | MIT OR Apache-2.0 | JSON serialization and SHA-256/SHA-384 hashing |
| `rust_decimal` | MIT | Exact fixed-point decimal formatting and rounding |
| `iced` (`tiny-skia` software renderer, `softbuffer`, `winit`, `cosmic-text`) | MIT / MIT OR Apache-2.0 / BSD-3-Clause / Apache-2.0 OR Zlib | Pure-Rust CPU software GUI; no OpenGL, Vulkan or `wgpu` dependency |
| `rfd` | MIT | Native OS file dialogs (Win32 `IFileDialog` on Windows; xdg-desktop-portal on Linux) |
| `windows-sys` / `windows-link` (Windows only) | MIT OR Apache-2.0 | Win32 API bindings for GUI, theme detection and file dialogs |
| Microsoft C runtime (`libcmt`, `libvcruntime`, `libucrt`, Windows only) | Microsoft Visual Studio license terms | Linked statically (`+crt-static`); Windows binaries import System32 DLLs only |

Linux binaries link only standard system libraries (`libc.so.6`, `libm.so.6`,
`libgcc_s.so.1`, `ld-linux-x86-64.so.2`). Windows binaries import only standard
Windows System32 DLLs with zero C runtime DLLs, zero networking DLLs and zero
bundled runtime packages.

## Acknowledgements

Thanks to @pantsoftime (overclock.net), whose original GB202 VBIOS editor and
`vbios_override` work this project builds on.

## What is not included

This repository contains no ROM, firmware, driver, kernel module or installer. The
tests generate small synthetic images.
