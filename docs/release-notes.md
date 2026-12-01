# Release notes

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
