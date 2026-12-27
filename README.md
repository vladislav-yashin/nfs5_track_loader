# NFS5 Track Loader

[![Windows build and release](https://github.com/vladislav-yashin/nfs5_track_loader/actions/workflows/windows.yml/badge.svg)](https://github.com/vladislav-yashin/nfs5_track_loader/actions/workflows/windows.yml)

An ASI plugin for installing additional tracks in Need for Speed: Porsche Unleashed with NFS5
Enhanced. The Porsche Track Editor distribution profile packages circuits for this loader.

**[Download the latest prerelease for Windows (v0.1.0-beta.1, ZIP)](https://github.com/vladislav-yashin/nfs5_track_loader/releases/download/v0.1.0-beta.1/nfs5_track_loader-v0.1.0-beta.1-win32.zip)** · [Release notes and checksum](https://github.com/vladislav-yashin/nfs5_track_loader/releases/tag/v0.1.0-beta.1)

## Requirements

Use the **USA PC v3.5** version of the game. Install [NFS5 Enhanced](https://github.com/iArtorias/nfs5_enhanced/releases)
and [Ultimate ASI Loader](https://github.com/ThirteenAG/Ultimate-ASI-Loader/releases) first.
Check that `nfs5_enhanced.asi` and `dinput.dll` are both next to `Porsche.exe`.

## Installation for players

1. Close the game and unzip the download. Copy `nfs5_track_loader.asi` and
   `nfs5_track_loader.toml` into the folder containing `Porsche.exe`.
   If upgrading, keep your existing TOML and move any old `nfs5_custom_tracks.asi`
   and `nfs5_external_track.asi` out of the game folder.
2. Download a compatible track separately. Extract it into the game's `CustomTracks`
   folder so the manifest is at `CustomTracks\my_track\manifest.json`, where
   `my_track` is the track's folder name.
3. Start the game and select the new track from the circuit list. If it is missing,
   check `nfs5_track_loader.log` next to `Porsche.exe`.

## Status

- Package contract (schema 1), discovery and validation are implemented and checked by a headless
  command.
- A single 32-bit `nfs5_track_loader.asi` registers package names and catalogue entries,
  serves track resources and optionally accelerates eligible packages on the original DX11 driver.
  See [renderer provenance](docs/renderer-provenance.md) and the
  [acceptance procedure](docs/rendering-acceptance.md).

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/core` | Package contract, discovery, validation, virtual file mapping. |
| `crates/cli` | `nfs5tracks` command line checker. |
| `crates/asi` | 32-bit `cdylib` with `InitializeASI`, executable guard, config and log. |
| `crates/asi-smoke` | 32-bit harness that loads the ASI and calls the export. |
| `docs/package-contract.md` | Manifest fields, limits, finding codes, install layout. |
| `examples/CustomTracks` | Example package layout (placeholder resources, not playable). |
| `openspec/` | Change proposals, designs and delta specs. |

## Checking a package

```text
cargo run -p nfs5-custom-tracks-cli -- check <game>/CustomTracks
cargo run -p nfs5-custom-tracks-cli -- check <game>/CustomTracks --game <game>
cargo run -p nfs5-custom-tracks-cli -- check <game>/CustomTracks --json
cargo test
```

`--game` compares package identities with the installation's `FEData/Data/nfs5.trk`. The checker only
reads files; it never writes to an installation.

## Building the ASI

```powershell
.\build.ps1
```

The script needs a 32-bit MinGW-w64 `bin` directory with GCC and C++20 G++ (POSIX threads) on `PATH` (the GNU host toolchain and the 32-bit
target both use it). It runs formatting, Clippy, the workspace tests, builds the
`i686-pc-windows-gnu` release, checks that the image is 32-bit and exports `InitializeASI`, then
loads the result in a 32-bit process and verifies the discovery log. It never starts the game.

Output: `dist/nfs5_track_loader.asi` and the default `dist/nfs5_track_loader.toml`.

## Packaging a release

Run `./package.ps1` from a Git checkout with the build prerequisites above,
MinGW-w64 14 and the Rust documentation component installed. The script exports
the committed build inputs from HEAD, builds and tests them in a fresh directory
under `.local/references/`, then verifies the unpacked files against SHA-256
checksums. It uses the release documents in `docs/distribution/` from the working
tree. Keep their version in sync with `$version` in the script.

Distribute the versioned Windows ZIP and its matching `.zip.sha256` file from
`dist/`. The ZIP includes the buildable source snapshot, installation guide,
changelog and license notices. The standalone ASI and TOML used by the editor
remain untouched. Staging directories can be removed after verification.

GitHub Actions runs the Windows checks and uploads the ZIP and checksum as
`windows-x86` on pushes to `master`, pull requests to `master` and manual runs.
CI also runs the x86 workspace tests. Tests that require local game files stay
ignored. The workflow pins Rust and verifies the WinLibs archive against its
release SHA-256 before extraction.

To publish a release, push a tag matching the package version with a leading
`v` (for example, `v0.1.0-beta.1`). After the build passes, the release job
checks the ZIP checksum and publishes both files with the packaged changelog.
Tags with a prerelease suffix produce a GitHub prerelease.

## Runtime files

Install `nfs5_track_loader.asi` from this project next to `Porsche.exe`.
Keep Enhanced and the original driver in place. If upgrading from the two-module
prototype or an earlier release, move `nfs5_external_track.asi` and
`nfs5_custom_tracks.asi` out of the game directory before starting.
The original FSH remains the GPU input. Large or rectangular textures can use
a temporary, size-limited view for native rendering.

Optional runtime files live next to the executable.

- `nfs5_track_loader.toml` — loader and renderer settings in the `[loader]` and `[renderer]`
  tables. If the file is absent, the defaults below are used.
- `nfs5_track_loader.log` — one file per session: executable check, catalogue, every installed
  package, the installed file layer and, at `log_level = 0`, every track resource the engine asks for.

The legacy `nfs5_track_loader.ini` is no longer read. An installation with only that file starts
with the documented defaults.

### Configuration

Copy `examples/nfs5_track_loader.toml` next to `Porsche.exe` and edit it as needed. Every supported
key and its default value is listed below.

```toml
[loader]
enabled = true
expanded_track_arena = false
log_level = 1
inject_catalogue = true

[renderer]
accelerate_rendering = false
acceleration_page = "auto"
renderer_plugin = "dx11z.dll"
render_diagnostics = false
material_trace = false
pre_gather_trace = false
native_projection_simd = false
stock_vertex_preview = false
stock_vertex_before_append = false
native_mesh_profile = false
native_append_shadow = false
native_append_fast = false
native_append_ab = false
```

Table and key names are case-sensitive. Omitted keys keep their defaults. Booleans must be TOML
`true` or `false`; `log_level` is an integer clamped to `0`–`4`; `acceleration_page` accepts `"auto"`
or an integer page handle; and `renderer_plugin` must be a non-empty string. A wrong value affects
only its own key, while a malformed TOML document falls back to all defaults.

Accelerated rendering is opt-in: set `accelerate_rendering = true` under `[renderer]` and restart
the game. A package can opt out with `"accelerate_rendering": false` in its manifest.

### File layer

The file layer intercepts the following calls in memory. The executable on disk stays unchanged.

| Import | Effect |
| --- | --- |
| `CreateFileA` | `GameData\Track\<stem>.<ext>` of an installed package is served from `CustomTracks\<id>\`. Every other request is passed through unchanged. |
| `FindFirstFileA` / `FindNextFileA` / `FindClose` | The engine's `GameData\Track\*.crp` scan also lists the packaged circuits, after the installation's own entries. |

Requests outside `GameData\Track`, absolute paths outside the game root and network shares are never
redirected. A missing package file falls back to the installation path.

### Catalogue and circuit list

Two `call rel32` sites are redirected, both checked against the verified build before writing:

| Site | Effect |
| --- | --- |
| after `FUN_004fae20` | one catalogue record per package is appended to the installation table, so lookups by numeric id resolve |
| before `FUN_004fbc10` | the same records are appended to the filtered circuit vector, so the package appears beside the built-in circuits |

Records use the game's allocators and the game's own vector insert, so the engine frees them the way
it frees its own. `SaveData\nfs5.trk` is never redirected or rewritten by the loader. Set
`inject_catalogue = false` under `[loader]` to keep the file layer but leave the catalogue untouched.

The loader validates the executable against the verified USA v3.5 build (timestamp `0x393C2E8F`,
image size `0x002E3000`) and disables itself on any other build instead of patching unknown code.

## OpenSpec specifications

- [Custom track packages](openspec/specs/custom-track-packages/spec.md)
- [Custom track records](openspec/specs/custom-track-records/spec.md)
- [Custom track rendering](openspec/specs/custom-track-rendering/spec.md)

See [AGENTS.md](AGENTS.md) for workflow and provenance rules.

### Large custom tracks

If a large track cannot load with the stock 24 MiB native track arena, set
`expanded_track_arena = true` under `[loader]` in `nfs5_track_loader.toml` and restart the game.
The loader requests 48 MiB on the verified executable before the arena exists.
It does not replace or modify Porsche.exe on disk. The default is off; set the
option back to `false` and restart to restore stock behavior. This is separate from
the accelerated renderer's texture budget.

### Render diagnostics

Detailed renderer profiling is off by default. Set `render_diagnostics = true` under `[renderer]`
and restart the game to collect per-process renderer traces. It does not enable or disable
acceleration. With profiling off, package rejection and fallback still appear in the normal loader
log according to `loader.log_level`.

## License

NFS5 Track Loader is licensed under the [GNU General Public License, version 3 only](LICENSE)
(`GPL-3.0-only`). Third-party components retain their respective licenses and notices.
See [renderer provenance](docs/renderer-provenance.md) for the integrated renderer.
