# custom-track-packages Specification

## Purpose

Define how a custom track package declares its race format and how the loader registers that format in the game catalogue.

## Requirements

### Requirement: Declared custom track type

A schema 1 package SHALL accept an optional `track_type` with the exact string value `circuit` or `sprint`. The loader SHALL register the declared type in both the front-end and race catalogue. A package that omits `track_type` SHALL retain sprint behavior.

#### Scenario: Enable lap selection for a circuit

- **WHEN** a player selects a valid package with `track_type` set to `circuit` in a mode that supports lap selection
- **THEN** the game offers its native lap controls and uses the selected number of laps

#### Scenario: Keep sprint behavior

- **WHEN** a valid package declares `sprint` or omits `track_type`
- **THEN** the game treats that package as a sprint

#### Scenario: Update the type in an existing profile

- **WHEN** an existing profile has previously saved catalogue entries for a package and the author changes its declared type
- **THEN** the game uses the newly declared type while retaining its saved results

#### Scenario: Reject an invalid track type

- **WHEN** a package supplies a `track_type` outside the supported string values
- **THEN** discovery reports the invalid field and keeps other valid packages and stock tracks available
