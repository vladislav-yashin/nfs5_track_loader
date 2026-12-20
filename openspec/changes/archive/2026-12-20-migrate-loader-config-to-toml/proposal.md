# Proposal

## Why

The loader settings live in a hand-rolled `nfs5_track_loader.ini` format that tolerates arbitrary lines, ignores sections and accepts loosely typed values. Replacing it with TOML gives users a standard, strictly typed configuration format with clear nesting and predictable syntax, while keeping the same switches and defaults.

## What Changes

- **BREAKING** Replace `nfs5_track_loader.ini` with `nfs5_track_loader.toml` next to `Porsche.exe`; the loader no longer reads the INI file.
- Use a TOML schema with `[loader]` and `[renderer]` tables and `snake_case` keys for every existing setting:
  - `[loader]`: `enabled`, `expanded_track_arena`, `log_level`, `inject_catalogue`.
  - `[renderer]`: `accelerate_rendering`, `acceleration_page`, `renderer_plugin`, `render_diagnostics`, `material_trace`, `pre_gather_trace`, `native_projection_simd`, `stock_vertex_preview`, `stock_vertex_before_append`, `native_mesh_profile`, `native_append_shadow`, `native_append_fast`, `native_append_ab`.
- Ship `examples/nfs5_track_loader.toml` and `dist/nfs5_track_loader.toml` with default values instead of the INI example.
- Update the build script, smoke test, tests, README and acceptance documentation to use the TOML file.

## Capabilities

### New Capabilities

- `loader-configuration`: TOML configuration file contract for the loader, including file location, keys, types, defaults, value handling and resilience to missing or invalid files.

### Modified Capabilities

<!-- None: existing specs do not define loader configuration behavior. -->

## Impact

- `crates/asi/src/config.rs`: replace the line-based INI parser with TOML parsing and update unit tests.
- `crates/asi/src/package_renderer.rs`: update tests that construct configuration text.
- `examples/`, `build.ps1`: ship and exercise the TOML default file and configure the smoke test in TOML.
- `README.md`, `docs/rendering-acceptance.md`: document TOML keys and file name.
- Adds a TOML parser dependency to the 32-bit ASI build.
