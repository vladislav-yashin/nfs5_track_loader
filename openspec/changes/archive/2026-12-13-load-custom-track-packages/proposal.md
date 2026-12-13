## Why

Players need to install multiple circuits on NFS5 Enhanced without editing the built-in track catalog.

## What Changes

Define the shared package contract and register playable custom circuits from `CustomTracks/`.
Keep Location Setup usable for packages without front-end artwork.
Preserve the game's file-open results and Windows error codes when resource tracing is enabled.
Reuse saved package registrations on restart and preserve all existing rows and results.

## Capabilities

### New Capabilities

- `custom-track-packages`

### Modified Capabilities

None.

## Impact

The package layout and its manifest are the interface shared with `nfspu_track_editor`. Specify the versioned schema before implementing the importer or exporter. Record persistence and DX11 acceleration are covered by separate changes.
