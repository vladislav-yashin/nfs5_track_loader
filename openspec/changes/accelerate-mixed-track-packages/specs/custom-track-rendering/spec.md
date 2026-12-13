## ADDED Requirements

### Requirement: Large mixed-material custom circuits

With acceleration enabled on a verified Enhanced DX11 installation the loader
SHALL support eligible static custom circuits larger than 128 MiB, including
mixed Opaque and FullAmbient circuit primitives, within documented resource
budgets. It SHALL preserve the package's mapped geometry, independent UVs,
texture cutouts and the existing per-view verification rules without requiring
changes to packages or the driver.

#### Scenario: Start a large mixed-material circuit

- **WHEN** a supported package with both material methods is selected
- **THEN** its validated static geometry can be accelerated in both verified views
- **AND** masked pixels do not occlude the road, scenery or vehicles behind them

#### Scenario: Unverifiable layout or inadequate resources

- **WHEN** a package has invalid stream bindings, unsupported materials or exceeds the preparation budget
- **THEN** the renderer leaves the package on the native path without submitting partial geometry

#### Scenario: Switch back to a previously accelerated course

- **WHEN** the player switches from a mixed circuit to an eligible Opaque-only circuit
- **THEN** the original course and its textures render as before without geometry from the mixed circuit
