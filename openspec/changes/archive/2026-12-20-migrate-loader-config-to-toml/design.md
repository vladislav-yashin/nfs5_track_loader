# Design

## Context

See `proposal.md` for motivation and `specs/loader-configuration/spec.md` for the behavioral contract. Today `crates/asi/src/config.rs` reads `nfs5_track_loader.ini` line by line, ignores bracketed sections, lowercases keys, and accepts permissive boolean spellings. The ASI builds for `i686-pc-windows-gnu` and must remain a single self-contained DLL with no extra runtime files beyond the optional configuration and log.

## Goals / Non-Goals

**Goals:**

- Read the same set of settings and defaults from `nfs5_track_loader.toml`.
- Use standard TOML tables and typed values with per-setting fallback to defaults.
- Keep the 32-bit ASI build and smoke test working with the new file and default example.
- Remove all runtime and documentation references to the INI file.

**Non-Goals:**

- Automatic migration or reading of the legacy `nfs5_track_loader.ini`.
- New configuration switches beyond the existing settings.
- Command-line tools for validating or editing the configuration file.
- Changing behavior of the settings themselves after they are parsed.

## Decisions

### Use the `toml` crate and parse into an untyped table

Add the `toml` crate to the workspace and the ASI crate, using only its parser (`parse`/`Table`). Parse the text into a `toml::Table`, then read `[loader]` and `[renderer]` tables and validate each known key individually.

A serde-derived struct was considered, but it would either reject the whole document on a single mistyped field or require custom deserializers for the per-key fallback required by the spec. Reading an untyped table keeps the fallback behavior explicit and naturally ignores unknown keys and tables for forward compatibility. The existing `Config::parse(&str) -> Config` signature stays, with TOML text as input; `Config::load` reads `nfs5_track_loader.toml`.

### Schema mapping

| TOML key | Type | Default | Legacy INI key |
| --- | --- | --- | --- |
| `loader.enabled` | boolean | `true` | `Enabled` |
| `loader.expanded_track_arena` | boolean | `false` | `ExpandedTrackArena` |
| `loader.log_level` | integer `0`–`4` | `1` | `LogLevel` |
| `loader.inject_catalogue` | boolean | `true` | `InjectCatalogue` |
| `renderer.accelerate_rendering` | boolean | `false` | `AccelerateRendering` |
| `renderer.acceleration_page` | `"auto"` or integer | `"auto"` | `AccelerationPage` |
| `renderer.renderer_plugin` | string | `"dx11z.dll"` | `RendererPlugin` |
| `renderer.render_diagnostics` | boolean | `false` | `RenderDiagnostics` |
| `renderer.material_trace` | boolean | `false` | `MaterialTrace` |
| `renderer.pre_gather_trace` | boolean | `false` | `PreGatherTrace` |
| `renderer.native_projection_simd` | boolean | `false` | `NativeProjectionSimd` |
| `renderer.stock_vertex_preview` | boolean | `false` | `StockVertexPreview` |
| `renderer.stock_vertex_before_append` | boolean | `false` | `StockVertexBeforeAppend` |
| `renderer.native_mesh_profile` | boolean | `false` | `NativeMeshProfile` |
| `renderer.native_append_shadow` | boolean | `false` | `NativeAppendShadow` |
| `renderer.native_append_fast` | boolean | `false` | `NativeAppendFast` |
| `renderer.native_append_ab` | boolean | `false` | `NativeAppendAB` |

### Per-key validation rules

- Booleans must be TOML booleans; no string or integer coercion. Wrong types keep the default.
- `log_level` must be a TOML integer and is clamped to `0..=4`; wrong types keep the default.
- `acceleration_page` accepts the string `"auto"` (reusing `Selection::parse` semantics, case-insensitive) or an integer fitting `u32`. Other strings, out-of-range integers and wrong types keep `auto`.
- `renderer_plugin` accepts a non-empty TOML string; empty strings and wrong types keep `dx11z.dll`.
- A TOML parse error returns `Config::default()`.
- Table and key names are case-sensitive; `[Loader]`, PascalCase keys and top-level keys are ignored.

### Distribution and tests

Replace `examples/nfs5_track_loader.ini` with `examples/nfs5_track_loader.toml` containing every key with its default value and concise comments. `build.ps1` copies it to `dist/nfs5_track_loader.toml`; the smoke test writes a small `[loader]` table with `log_level = 0` into the sandbox. Rewrite `config.rs` tests around TOML inputs, including malformed syntax, wrong types, clamping, invalid pages, unknown keys/tables and example-vs-default equality. Update `package_renderer.rs` tests and README/acceptance documentation references and examples.

## Risks / Trade-offs

- **Breaking change for existing installs**: an INI-only install silently gets defaults. Mitigation: document the new file and key mapping in README and release notes; shipped `dist/nfs5_track_loader.toml` shows every key.
- **Toml parse errors discard the whole file**: a syntax error falls back to all defaults rather than partially applying keys. Mitigation: ship a commented valid example and keep syntax simple.
- **Binary size/dependency growth in the 32-bit ASI**: the `toml` parser adds code to the DLL. Mitigation: use parser-only features, verify the existing `i686-pc-windows-gnu` clippy/release/smoke pipeline still passes.
- **MSRV compatibility**: the selected `toml` version must build with the workspace Rust 1.88 toolchain. Mitigation: pin a compatible version in the lockfile during implementation and verify with `--locked`.

## Migration Plan

1. Add the TOML dependency, implement the parser and unit tests.
2. Replace the example file, build script copy/smoke configuration and docs.
3. Users rename `nfs5_track_loader.ini` to `nfs5_track_loader.toml`, move keys into `[loader]`/`[renderer]` and use snake_case names with TOML types. There is no automatic conversion.
4. Rollback: restore the previous ASI release and its `nfs5_track_loader.ini`.

## Open Questions

None.
