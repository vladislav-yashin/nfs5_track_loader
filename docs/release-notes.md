# Release notes

## Large track defaults

The loader and release TOML now enable the 48 MiB track arena and DX11 acceleration
for eligible packages by default. Existing configurations with explicit `false` values
keep those settings. Remove the overrides or set them to `true` to adopt the new defaults.

## TOML loader configuration, 2026-12-20

The loader now reads optional `nfs5_track_loader.toml` next to `Porsche.exe` and no longer reads the
legacy `nfs5_track_loader.ini`. Migrate existing settings manually into the `[loader]` and `[renderer]`
tables using the snake_case keys and TOML value types documented in the
[README configuration](../README.md#configuration). The distribution includes the default TOML file
instead of the legacy INI example.

## Saved catalogue and file tracing fixes, 2026-12-13

The loader now appends only missing package IDs to the loaded catalogue.
It preserves previous duplicates and recorded times. On a copied Enhanced
profile with Brands Hatch Indy and Small Race Track, two menu launches
each loaded 39 saved rows, added zero rows and listed both packages.
All 448 SHA-256 checks matched before and after each launch, with tracing
enabled and disabled. A newly installed circuit can still add its first row.

The staged x86 ASI is 4,675,072 bytes with SHA-256
`433943f18ca86828f35233179259c20de566b8f6362b881f3cfa97cad7eb338c`.
Formatting, host and i686 Clippy, host tests, all 319 i686 tests, release
build, PE checks and both smoke runs passed.

The loader preserves the Windows last-error status across resource tracing
and renderer notifications. The x86 smoke check now attempts a conflicting
open with logging at both levels. The original build returned 183 with
tracing enabled. The fixed build returned 32 for a sharing violation and 2
for a missing file in both modes. All 13 staged package resource roles
returned their expected data.

## Single ASI local build, 2026-12-13

The loader and package renderer now ship in one x86 `nfs5_custom_tracks.asi`.
Enable `accelerate_rendering = true` under `[renderer]` in `nfs5_track_loader.toml` and remove the
standalone prototype ASI from the active plugin set. See [provenance](renderer-provenance.md).

The tested build is 4,673,536 bytes with SHA-256
`c0b2f61604ae4cd8835608f6172cb5e22e344614355a23ebe77293daab8e3247`.
The deployed file matched the staged build. The original DX11 driver hash
was unchanged.

- Formatting, Clippy on the host and i686, host tests, release build, PE import
  and export checks and the passive loader smoke test passed.
- All 317 i686 tests passed including reference game, driver, geometry and HD
  texture cases. The native texture view preserved tile names and stayed within
  its 10 MiB budget.
- A hardware D3D11 harness exercised the release renderer objects with the
  ASI's package selection. At 4x MSAA it switched from Brands Hatch Indy HD
  to Small Race Track, a stock selection and back. The main and mirror
  readbacks matched on return. At 1x it also verified package opt-out.
- An Enhanced staging launch with a copied profile loaded the original DX11
  driver, armed the integrated renderer and registered both tracks.
- The player confirmed a successful live run on Brands Hatch Indy with
  `2acfd63`. The loader registered three packages. The last logged counters
  showed 18,460 main frames and 8,415 GPU mirror passes from 8,415 submissions.
- After another Brands Hatch Indy drive on the installed build, the player
  accepted the frame rate. The session log confirmed main-view compositing
  and 4,361 GPU mirror passes from 4,361 submissions. The optional benchmark
  was skipped. No numerical FPS result is claimed.
- In a separate x86 file-layer check, all 13 resource roles returned the
  expected test data. After removal and restart the scan listed only the 15
  stock test entries. A missing file returned an invalid handle at both log
  levels, but trace logging changed the observed Windows error from 2 to 183.


## nfs5_custom_tracks.asi — orchestration batch `track-batch`

- **Built from**: chain commit `b575101` (`orch/track-batch/chain`), 2026-12-01.
- **Artifact**: `dist/nfs5_custom_tracks.asi`
  - SHA-256: `ad6ad36bc49a3f801fc58e4447a855d076a6bc2babe741459f1ebfae9cc5cd9d`
  - Size: 1 201 152 bytes
- **Checks run on this tree**:
  - `cargo fmt --all -- --check` — pass
  - `cargo clippy -p nfs5-custom-tracks -p nfs5-custom-tracks-core --all-targets --locked -- -D warnings` — pass (host and `--target i686-pc-windows-gnu`)
  - `cargo test -p nfs5-custom-tracks -p nfs5-custom-tracks-core --locked` — pass (54 tests)
  - `build.ps1` with the i686 MinGW-w64 toolchain — pass: format check, workspace clippy, workspace tests, 32-bit release build, passive ASI smoke (`smoke: ok`)
  - `openspec validate <change> --strict` — valid for `load-custom-track-packages`, `accelerate-custom-track-rendering`, `persist-custom-track-records`

In-game verification is intentionally not claimed here: menu label, selector and race-screen checks require a manual game launch (OpenSpec tasks 3.3, 3.4, 3.5, 4.2, 4.3, 5.1–5.3).
