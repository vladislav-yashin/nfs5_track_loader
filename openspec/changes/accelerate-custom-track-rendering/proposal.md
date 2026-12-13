## Why

Detailed custom circuits can lose substantial frame rate through the original rendering path, especially in the rear-view mirror.

## What Changes

Provide accelerated custom-track rendering on Enhanced DX11 with the original driver installed.

## Capabilities

### New Capabilities

- `custom-track-rendering`

### Modified Capabilities

None.

## Impact

Depends on `load-custom-track-packages`. Integrate the proven package renderer from the local prototype into the loader ASI. Retain its license and provenance. Use observed output and measured frame rates as acceptance references. Document the supported settings and repeatable benchmark procedure.
