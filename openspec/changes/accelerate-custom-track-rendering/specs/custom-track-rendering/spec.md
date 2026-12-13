## ADDED Requirements

### Requirement: DX11 acceleration with original driver

The loader SHALL accelerate compatible custom circuits through its single distributable ASI on the Enhanced DX11 configuration with the original dx11z.dll. Eligible packages SHALL use their declared geometry and textures without requiring another ASI, companion renderer DLL, sidecar or per-circuit configuration.

#### Scenario: Play an acceleration-ready package

- **WHEN** Enhanced selects DX11 and an acceleration-ready detailed package is installed
- **THEN** the main view and rear-view mirror render correctly without replacing the driver DLL

### Requirement: Correct rear-view rendering and reference performance

The loader SHALL render geometry and materials correctly in both views while moving through the course. It SHALL sustain at least 60 FPS over two comparable timed laps on the documented reference setup using an authorized Brands Hatch Indy package or a documented representative equivalent.

#### Scenario: Measure a comparable two-lap run

- **WHEN** the player drives the reference route with the mirror enabled and the documented settings
- **THEN** the mirror tracks the rear view with correct orientation and no visible geometry leakage, and the timed laps meet the reference FPS target

### Requirement: Compatibility fallback

The loader SHALL preserve normal race rendering when acceleration is unavailable because of the selected driver or package capabilities.

#### Scenario: Run without DX11 acceleration

- **WHEN** a supported alternate renderer is selected or the package opts out of acceleration
- **THEN** the selected circuit uses game rendering and all installed circuits remain eligible for discovery
