## Why

Custom circuits need records that survive restarts and work with existing profiles.

## What Changes

Preserve custom results independently of the game's existing record table.

## Capabilities

### New Capabilities

- `custom-track-records`

### Modified Capabilities

None.

## Impact

Depends on `load-custom-track-packages`. The stable package ID, profile identity and race variant define record identity. A display-name change preserves identity.
