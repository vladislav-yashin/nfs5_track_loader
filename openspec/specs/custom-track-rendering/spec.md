# custom-track-rendering Specification

## Purpose

Define how the loader accelerates custom circuits on Enhanced DX11, keeps the main view and mirror aligned, and falls back to native rendering when needed.

## Requirements

### Requirement: DX11 acceleration with original driver

The loader SHALL accelerate compatible custom circuits through its single distributable ASI on the Enhanced DX11 configuration with the original dx11z.dll. Eligible packages SHALL use their declared geometry and textures without requiring another ASI, companion renderer DLL, sidecar or per-circuit configuration.

#### Scenario: Play an acceleration-ready package

- **WHEN** acceleration is enabled, Enhanced selects the original DX11 driver and the player starts an eligible package
- **THEN** the main view and rear-view mirror render correctly without replacing the driver DLL
- **AND** acceleration starts automatically for each verified view

### Requirement: Package acceleration preference

The loader SHALL accept an optional schema 1 top-level JSON boolean `accelerate_rendering`.
Omitting the field SHALL permit acceleration when enabled in the loader. A false value
SHALL keep the package on the native path. The loader SHALL reject non-boolean values.

#### Scenario: Switch between installed packages

- **WHEN** the player changes tracks in one game process
- **THEN** only the current package's preference, geometry and textures apply
- **AND** returning to an eligible package restores acceleration after verification

#### Scenario: Start a stock race

- **WHEN** the player selects a built-in circuit after an accelerated race
- **THEN** the game renders it natively without any draws from the previous package

### Requirement: Single archive for high-resolution track textures

The loader SHALL use the package's declared track FSH for both GPU rendering
and native loading without requiring an additional texture archive or editing the package.

#### Scenario: An accelerated package has large or rectangular BGRA textures

- **WHEN** the integrated renderer is armed and an eligible package uses a supported HD FSH
- **THEN** the GPU path reads the original textures and mip levels
- **AND** the game receives compatible named textures for loading and native fallback
- **AND** the original FSH remains byte-identical

#### Scenario: The package opts out

- **WHEN** the package disables acceleration or the renderer is inactive
- **THEN** the loader serves the original FSH unchanged

### Requirement: Independent camera acceptance

The renderer SHALL verify the projection and destination separately for the main
view and the mirror. It SHALL preserve native geometry already drawn in each view.

#### Scenario: Accelerated rear-view draw succeeds

- **WHEN** a verified mirror pass draws the circuit
- **THEN** the image stays upright inside the mirror rectangle and preserves the surrounding frame

#### Scenario: The mirror camera changes during a transition

- **WHEN** the new transform is pending or the mirror would appear inverted
- **THEN** native drawing continues until the updated view is verified
- **AND** accelerated rendering preserves the native draws already completed in that pass

#### Scenario: Switch between cockpit and bumper cameras

- **WHEN** the player changes the main camera between cockpit and bumper views
- **THEN** the track stays aligned with the active camera while the mirror uses its own verified view

### Requirement: Correct rear-view rendering and smooth gameplay

The loader SHALL render geometry and materials correctly in both views while moving through the course. The player SHALL be able to drive an accelerated race smoothly on an authorized Brands Hatch Indy package or a documented representative equivalent. The player's assessment of smoothness determines performance acceptance. A mean of 60 FPS is a reference target for optional measurements.

#### Scenario: Drive an accelerated race with the mirror enabled

- **WHEN** the player drives the reference circuit with acceleration and the mirror enabled
- **THEN** the mirror tracks the rear view with correct orientation and no visible geometry leakage
- **AND** the player confirms that the frame rate is satisfactory during driving without needing a timed run or a comparison with native rendering

### Requirement: Compatibility fallback

The loader SHALL keep the installed DX11 driver file unchanged. It SHALL preserve
native drawing whenever it cannot verify driver identity, the current rendering
context, the selected package's geometry or the destination of a draw.

#### Scenario: A draw cannot be verified

- **WHEN** a view fails verification or package preparation is pending
- **THEN** the game handles the affected draw and the renderer does not suppress it

#### Scenario: Run without DX11 acceleration

- **WHEN** a supported alternate renderer is selected or the package opts out of acceleration
- **THEN** the selected circuit uses game rendering and all installed circuits remain eligible for discovery

### Requirement: Optional expanded native track arena

The loader SHALL request a 48 MiB native track arena by default on the verified executable. It SHALL retain the stock arena when disabled and SHALL NOT modify the executable on disk. It SHALL skip the patch and log the reason if the original initializer cannot be verified or the arena already exists.

#### Scenario: Stock executable with the option enabled

- **WHEN** the loader starts on the verified executable before the arena is initialized and the option is omitted or enabled
- **THEN** the game requests the 48 MiB arena using the native allocator

#### Scenario: Return to menu and race again

- **WHEN** the player exits a Nord Eifel race to the menu and starts it again with the expanded arena enabled
- **THEN** the next race reaches gameplay in the same process

#### Scenario: Option disabled or unsafe to apply

- **WHEN** the option is disabled, an initializer signature differs, or the arena already exists
- **THEN** the loader leaves the initializer operand unchanged

### Requirement: Optional independent material addressing

For an eligible package intentionally opting its exact geometry into material
addressing, the accelerated renderer SHALL respect the declared repeat or
clamp mode on each axis independently in both verified views. The extension
SHALL NOT be required for acceleration, change the original textures, or
affect the sampling of other packages.

#### Scenario: An edge overlays repeating ground

- **WHEN** a material requests clamp across a strip and repeat along it
- **THEN** filtering at the clamped boundary does not pull in the opposite edge
- **AND** the longitudinal texture still repeats
- **AND** another material sharing the image retains its own addressing

#### Scenario: Reversed axes

- **WHEN** an opted-in material requests repeat on U and clamp on V
- **THEN** U repeats and V clamps for both main and selected mirror draws

#### Scenario: Original package or unsupported addressing

- **WHEN** the marker is absent, invalid, stale or not a supported version
- **THEN** the entire package retains repeat on both axes
- **AND** eligibility for acceleration is unchanged

#### Scenario: Unrecognised material pair

- **WHEN** a valid marker accompanies a material with an unknown address word
- **THEN** that material uses repeat on both axes
- **AND** valid pairs in the same package remain effective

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

### Requirement: Visibility through layered translucent scenery

For a compatible custom circuit with partially transparent FullAmbient
textures the accelerated renderer SHALL preserve the visible contribution of
background scenery through translucent foreground samples in each verified view.
It SHALL retain solid occlusion, respect the selected draw set and leave
Opaque-only packages on their existing rendering path.

#### Scenario: A filtered foreground mesh overlaps foliage

- **WHEN** a partially transparent mesh lies in front of visible foliage
- **THEN** the foliage contributes through the mesh regardless of the order of the two materials
- **AND** reverse windings for the same two-sided surface do not double its opacity

#### Scenario: Opaque and cutout samples share a texture

- **WHEN** a texture includes empty, translucent and fully solid regions
- **THEN** a solid sample occludes more distant scenery
- **AND** a rejected sample contributes neither colour nor depth
- **AND** changing mip level does not make a surviving fractional sample a solid occluder

#### Scenario: Independent mirror submission

- **WHEN** the renderer receives a scoped mirror selection
- **THEN** it combines only selected layers inside the mirror rectangle
- **AND** existing nearer native depth continues to occlude them
- **AND** the caller's graphics state is restored

#### Scenario: Additional surfaces are unsupported

- **WHEN** the required graphics capabilities or matching surfaces are unavailable
- **THEN** the package renderer declines the submission before drawing to the destination
- **AND** native rendering remains available

### Requirement: Preserve presentation-time overlay compatibility

Accelerated custom-track rendering SHALL use the same presentation path and
restore the host's output and raster bindings after its main and mirror
passes. It SHALL NOT require disabling the monitor or changing the installed
graphics driver to use a presentation-time FPS overlay.

#### Scenario: An overlay follows accelerated drawing

- **WHEN** a compatible FPS overlay is visible in a stock race and the player
  loads a custom circuit with supported accelerated main and mirror rendering
- **THEN** the overlay stays visible and reports in-race frames on the existing
  presentation path, without disabling the accelerated renderer
