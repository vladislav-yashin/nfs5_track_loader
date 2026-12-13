## Why

Detailed custom circuits can lose substantial frame rate through the original rendering path, especially in the rear-view mirror.

## What Changes

Provide accelerated custom-track rendering through the loader's single ASI on
Enhanced DX11 with the original driver installed. Honor the selected package's
acceleration preference, use its existing FSH for HD textures and verify each
camera separately before taking over a draw. Keep native rendering available.

## Capabilities

### New Capabilities

- `custom-track-rendering`

### Modified Capabilities

None.

## Impact

Depends on `load-custom-track-packages`. Integrate the proven package renderer from the local prototype into the loader ASI. Retain its license and provenance. Use the player's assessment of smoothness during an accelerated race for performance acceptance. Keep the two-lap comparison as an optional diagnostic with 60 FPS as a reference target.
