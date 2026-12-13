## Scope of the prototype

The separate ASI was a test configuration. The single-ASI integration
and release acceptance belong to `accelerate-custom-track-rendering`.

## Why

The working local renderer proved that early custom-track dispatch can avoid
the original CPU preparation. Its old test setup relied on a modified
DX11 driver file. The owner authorized an isolated direct port but requested
that the installed stock driver stay intact.

## What Changes

- Prototype a separately enabled ASI and companion backend against the
  original DX11 driver, preserving native rendering as the fallback.
- Bind acceleration data to the selected custom-track package, rather than
  compiling a circuit name, digest, or primitive catalogue into the hook.
- Enable acceleration by default for custom packages and allow a package to
  opt out through its manifest.
- Use a single package FSH for high-resolution GPU rendering and supply the
  game with compatible textures when that archive requires conversion.
- Validate the main camera and rear-view mirror independently, including
  cockpit and bumper views during camera changes.

## Out of Scope

Distribution, license integration, integrating this prototype into the
shipping loader, changing stock game assets, and replacing the driver
file are out of scope.
