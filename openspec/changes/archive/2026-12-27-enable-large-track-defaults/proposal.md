## Why

Large circuits can fail to load when a fresh installation uses the stock arena or passes full HD textures to the native engine.

## What Changes

Enable the expanded arena and acceleration by default, including in the release TOML.

## Capabilities

### Modified Capabilities

- `loader-configuration` changes the runtime and shipped defaults.
- `custom-track-rendering` requests the expanded arena on verified builds by default.

## Impact

Existing explicit preferences and the package schema remain unchanged.
