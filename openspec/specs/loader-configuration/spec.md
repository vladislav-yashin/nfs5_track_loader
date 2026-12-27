# loader-configuration Specification

## Purpose

Define the TOML configuration contract that controls the track loader, including the configuration file location, supported keys, defaults and fallback behavior when the file is missing or invalid.

## Requirements

### Requirement: TOML configuration file

The loader SHALL read its optional configuration from `nfs5_track_loader.toml` next to `Porsche.exe`. When the file is absent, the loader SHALL use the documented defaults. The loader SHALL NOT read the legacy `nfs5_track_loader.ini` file, even when it is the only configuration file present.

#### Scenario: TOML file present

- **WHEN** a valid `nfs5_track_loader.toml` exists next to `Porsche.exe`
- **THEN** the loader applies the settings from that file

#### Scenario: No configuration file

- **WHEN** `nfs5_track_loader.toml` does not exist
- **THEN** the loader starts with the documented default settings

#### Scenario: Legacy INI file only

- **WHEN** only `nfs5_track_loader.ini` exists next to `Porsche.exe`
- **THEN** the loader ignores it and starts with the documented default settings

### Requirement: Loader settings table

The optional `[loader]` table SHALL accept boolean `enabled` (default `true`), boolean `expanded_track_arena` (default `true`), integer `log_level` (default `1`, clamped to the range `0` to `4`) and boolean `inject_catalogue` (default `true`). Omitted keys SHALL keep their defaults.

#### Scenario: Apply loader settings

- **WHEN** the file sets `enabled = true`, `expanded_track_arena = false`, `log_level = 3` and `inject_catalogue = false`
- **THEN** the loader stays enabled, retains the stock arena, logs at warning level and does not inject catalogue records

#### Scenario: Clamp log level

- **WHEN** `log_level` is set to `9`
- **THEN** the loader uses log level `4` (silent)

#### Scenario: Partial table

- **WHEN** the `[loader]` table sets only `log_level = 0`
- **THEN** all other loader settings keep their defaults

### Requirement: Renderer activation settings

The optional `[renderer]` table SHALL accept boolean `accelerate_rendering` (default `true`), `acceleration_page` (either the string `"auto"` or an integer page handle, default `"auto"`) and string `renderer_plugin` (default `"dx11z.dll"`). Omitted keys SHALL keep their defaults.

#### Scenario: Enable acceleration

- **WHEN** `[renderer]` sets `accelerate_rendering = true`, `acceleration_page = 42` and `renderer_plugin = "dx11z.dll"`
- **THEN** the accelerated renderer is enabled for page handle `42` with the DX11 driver

#### Scenario: Automatic acceleration page

- **WHEN** `acceleration_page = "auto"` or the key is omitted
- **THEN** the loader selects the acceleration page automatically

#### Scenario: Explicitly disable acceleration

- **WHEN** the renderer table sets `accelerate_rendering = false`
- **THEN** acceleration stays disabled even for eligible packages

### Requirement: Renderer diagnostic switches

The optional `[renderer]` table SHALL accept boolean settings `render_diagnostics`, `material_trace`, `pre_gather_trace`, `native_projection_simd`, `stock_vertex_preview`, `stock_vertex_before_append`, `native_mesh_profile`, `native_append_shadow`, `native_append_fast` and `native_append_ab`, each defaulting to `false`. Omitted keys SHALL keep their defaults.

#### Scenario: Enable diagnostic switches

- **WHEN** `[renderer]` sets `render_diagnostics = true` and `material_trace = true`
- **THEN** renderer diagnostics and the material trace are enabled while the remaining diagnostic switches stay disabled

### Requirement: Invalid TOML document fallback

When `nfs5_track_loader.toml` cannot be parsed as TOML, the loader SHALL use all documented defaults and still start. The loader SHALL NOT treat configuration content as executable or abort startup because of a parse error.

#### Scenario: Malformed TOML

- **WHEN** `nfs5_track_loader.toml` contains invalid TOML syntax
- **THEN** the loader starts with all default settings

### Requirement: Invalid setting values and unknown keys

When a known setting has the wrong TOML type or an unsupported value, the loader SHALL keep that setting's default and continue applying the other valid settings. Keys, tables and old INI-style names that are not part of the schema SHALL be ignored.

#### Scenario: Wrong type or unsupported value

- **WHEN** `enabled = "yes"`, `acceleration_page = "nonsense"` and `renderer_plugin = ""` are set
- **THEN** each of those settings keeps its default while valid settings in the same file still apply

#### Scenario: Unknown keys and tables

- **WHEN** the file contains an unknown key or an unknown table such as `[Loader]`
- **THEN** the loader ignores it without affecting valid settings

### Requirement: Shipped default configuration

The distribution SHALL include `nfs5_track_loader.toml` with `expanded_track_arena` and `accelerate_rendering` explicitly set to `true` and all other values matching the documented defaults, in place of `nfs5_track_loader.ini`. The build script and passive smoke test SHALL use the TOML file.

#### Scenario: Build distribution

- **WHEN** the build script completes successfully
- **THEN** `dist/nfs5_track_loader.toml` is the default TOML configuration and the parser treats its values as equal to the default settings

#### Scenario: Smoke test configures tracing

- **WHEN** the smoke test writes `log_level = 0` to the sandbox TOML file and restarts the loader
- **THEN** the loader emits trace entries for package resources
