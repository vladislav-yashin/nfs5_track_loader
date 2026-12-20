## Why

Nord Eifel can crash on a second race after returning to the menu with the expanded arena enabled.

## What Changes

Increase the optional arena to 48 MiB to accommodate repeated spatial index construction.

## Capabilities

### Modified Capabilities

- `custom-track-rendering` supports repeated large circuit loads.

## Impact

Opted-in processes request 20 MiB more than before. No package or configuration format changes.
