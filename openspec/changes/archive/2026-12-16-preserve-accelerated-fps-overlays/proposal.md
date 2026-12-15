## Why

The FPS overlay works in the menu and stock tracks but is not visible during
accelerated custom-track races. The renderer must remain composable with a
presentation-time overlay, without changing the configured renderer or FPS
monitor.

## What Changes

- Keep the stock DXGI presentation path during accelerated main and mirror
  rendering.
- Restore observable stock render target and raster bounds after an accelerated
  submission.
- Verify that the overlay and accelerated track rendering coexist in a live A/B.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `custom-track-rendering`: preserve the presentation path and overlay
  compatibility while composing accelerated track draws.

## Impact

Native D3D11 context state handling and the synthetic WARP regression fixture.
No external DLL, runtime configuration, or package format changes.
