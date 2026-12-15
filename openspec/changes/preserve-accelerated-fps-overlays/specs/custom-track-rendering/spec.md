## ADDED Requirements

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
