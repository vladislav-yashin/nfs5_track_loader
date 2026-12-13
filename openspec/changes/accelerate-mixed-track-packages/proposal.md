## Why

Valid, detailed custom circuits can fall back to native drawing even on Enhanced
DX11. Large geometry and a mix of opaque and cutout materials both trigger the
fallback. A loader that supports only the reference course's stream layout is
not enough.

## What Changes

- Accept bounded, large static circuits with verified Opaque and FullAmbient
  primitives from their existing CRP and FSH files.
- Preserve alpha, independent position/UV indices, fallback and switching.
- Exercise the real 32-bit preparation path and add format regressions.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `custom-track-rendering`: extend eligible packages to large mixed-material circuits.

## Impact

The integrated renderer changes; the package contract, editor, game files and
driver stay unchanged. No new dependencies or per-circuit configuration.
