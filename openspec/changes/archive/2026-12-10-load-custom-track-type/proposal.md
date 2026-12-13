# Proposal

## Why

The loader registers every custom track as a sprint. A package for a closed track such as Brands Hatch Indy needs a way to enable the game's lap controls.

## What Changes

- Accept optional `track_type` metadata in schema 1 with the values `circuit` and `sprint`.
- Register the declared type in the game catalogue. Manifests that omit the field continue to use sprint mode.
- Share this contract with the editor change `export-enhanced-track-type`.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `custom-track-packages` gains explicit circuit and sprint registration.

## Impact

Manifest validation, both runtime catalogue entries for a package, and package documentation. An older loader requires an upgrade before it can read a manifest with `track_type`.
