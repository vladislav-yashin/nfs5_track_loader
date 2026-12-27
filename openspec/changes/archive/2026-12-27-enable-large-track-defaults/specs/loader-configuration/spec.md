## MODIFIED Requirements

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

### Requirement: Shipped default configuration

The distribution SHALL include `nfs5_track_loader.toml` with `expanded_track_arena` and `accelerate_rendering` explicitly set to `true` and all other values matching the documented defaults, in place of `nfs5_track_loader.ini`. The build script and passive smoke test SHALL use the TOML file.

#### Scenario: Build distribution

- **WHEN** the build script completes successfully
- **THEN** `dist/nfs5_track_loader.toml` is the default TOML configuration and the parser treats its values as equal to the default settings

#### Scenario: Smoke test configures tracing

- **WHEN** the smoke test writes `log_level = 0` to the sandbox TOML file and restarts the loader
- **THEN** the loader emits trace entries for package resources
