## Why

Filtered wire meshes and foliage cover one another in different orders across a
large custom circuit. Solid depth writes for partially transparent texels make
whole silhouettes disappear at certain distances. Paired reverse windings can
also apply transparency twice.

## What Changes

- Composite overlapping partially transparent static surfaces in both verified
  DX11 views without allowing a faint foreground sample to hide the background.
- Respect the existing material thresholds and native depth, recognise verified
  two-sided pairs within independently selectable draws, and fail before any
  submission if required surfaces cannot be prepared.
- Keep the established Opaque-only and native rendering paths unchanged.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `custom-track-rendering`: Visibility through layered transparent scenery.

## Impact

Only the integrated package renderer and synthetic offline checks. The layered
path adds temporary GPU surfaces and requires D3D feature level 10.1 or later.
No package, executable, driver or sidecar format changes.
