---
name: find-mingw-toolchain
description: Locate a 32-bit MinGW-w64 toolchain (i686-w64-mingw32-gcc, dlltool, dllwrap) on Windows for ModHook's i686-pc-windows-gnu build using explicit paths, environment hints, PATH and bounded portable-directory search.
---

# Find an i686 MinGW-w64 toolchain

Use this skill when `build.ps1` reports
`linker i686-w64-mingw32-gcc.exe not found`, when `Get-Command
i686-w64-mingw32-gcc.exe` fails in a fresh shell, or before any manual
`cargo build` for the repository's default `i686-pc-windows-gnu` target.

Run the read-only helper from the repository root. Windows clients commonly
default to a `Restricted` execution policy, so invoke it through PowerShell with
`-ExecutionPolicy Bypass` for this process:

```powershell
$json = & powershell -NoProfile -ExecutionPolicy Bypass -File .agents/skills/find-mingw-toolchain/scripts/find-mingw-toolchain.ps1
$json | ConvertFrom-Json
# Explicit bin directory, compiler file or toolchain root; invalid paths never fall back.
& powershell -NoProfile -ExecutionPolicy Bypass -File .agents/skills/find-mingw-toolchain/scripts/find-mingw-toolchain.ps1 -BinPath '<toolchain>\mingw32\bin'
# Extend discovery for portable WinLibs/MSYS2 trees without scanning entire disks.
& powershell -NoProfile -ExecutionPolicy Bypass -File .agents/skills/find-mingw-toolchain/scripts/find-mingw-toolchain.ps1 -SearchRoot '<software-directory>' -MaxDepth 3
# Execute the selected gcc with -dumpmachine and reject a wrong target.
& powershell -NoProfile -ExecutionPolicy Bypass -File .agents/skills/find-mingw-toolchain/scripts/find-mingw-toolchain.ps1 -Verify
```

When the current session already allows local scripts, the shorter
`& .agents/skills/find-mingw-toolchain/scripts/find-mingw-toolchain.ps1` form is
equivalent.

The JSON result contains `status`, `candidates` (`bin_dir`, `gcc`, `dlltool`,
`dllwrap`, `sources`) and `diagnostics`.

- `found`: one validated `bin` directory. Use it.
- `ambiguous`: multiple candidates. Select using task context; ask if versions
  or origins conflict. Do not silently choose the first one.
- `not_found`: inspect diagnostics and local notes, then ask for a path. This
  does not prove that MinGW is absent.

A validated directory must contain all three required files:
`i686-w64-mingw32-gcc.exe`, `dlltool.exe` and `dllwrap.exe`. Discovery checks an
explicit path, `MODHOOK_MINGW_BIN`, `PATH`, MSYS2/MinGW containers and common
portable software directories. Search skips directory reparse points and caps
depth and directory count. `-SearchOnly` restricts discovery to `-SearchRoot` and
ignores environment/PATH/common locations, which keeps isolated tests honest.
The environment hint is a discovery convention, not a variable consumed by
`build.ps1`; do not persist environment changes.

## Build with the selected toolchain

`PATH` belongs to one process. Set it and run the build in the same command;
setting it in an earlier tool call does not affect the next shell:

```powershell
$json = & powershell -NoProfile -ExecutionPolicy Bypass -File .agents/skills/find-mingw-toolchain/scripts/find-mingw-toolchain.ps1 -Verify
$tool = $json | ConvertFrom-Json
if ($tool.status -ne 'found') { throw "MinGW not found: $($tool | ConvertTo-Json -Depth 5)" }
$bin = $tool.candidates[0].bin_dir
$env:PATH = "$bin;$env:PATH"
& $tool.candidates[0].gcc -dumpmachine
powershell -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
```

`-dumpmachine` must print `i686-w64-mingw32`. Confirm that
`rustup target list --installed` contains `i686-pc-windows-gnu`; install it with
`rustup target add i686-pc-windows-gnu` only if missing. Do not edit
`.cargo/config.toml`: it already selects `i686-w64-mingw32-gcc.exe`, so adding
the resolved `bin` directory to `PATH` is sufficient.

Distinguish common look-alikes:

- `%USERPROFILE%\.rustup\toolchains\*\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\x86_64-w64-mingw32-gcc.exe`
  is a host x86_64 compiler, not an i686 toolchain.
- MSYS2 `ucrt64` and `mingw64` environments are normally x86_64; the i686
  environment is `msys64\mingw32`.
- WinLibs portable archives may unpack to arbitrary directories such as
  `...\mingw32` or `...\mingw64`; use the target name and the three required
  files, not the directory name alone.
- `dlltool.exe` and `dllwrap.exe` are usually unprefixed wrappers in the same
  `bin` directory as the i686 compiler.

Do not hardcode a machine-specific toolchain path in tracked files, copy MinGW
into the repository, or persist `PATH` changes. Keep personal paths in the
session or ignored local notes.

After changing discovery, run its isolated checks:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .agents/skills/find-mingw-toolchain/scripts/test-find-mingw-toolchain.ps1
```
