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

The loader SHALL offer an opt-in 28 MiB native track arena on the verified executable. It SHALL retain the stock arena when disabled and SHALL NOT modify the executable on disk. It SHALL skip the patch and log the reason if the original initializer cannot be verified or the arena already exists.

#### Scenario: Stock executable with the option enabled

- **WHEN** the loader starts on the verified executable before the arena is initialized and the option is enabled
- **THEN** the game requests the 28 MiB arena using the native allocator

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
