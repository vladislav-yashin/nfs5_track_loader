# custom-track-records Specification

## Purpose

Preserve custom circuit results across restarts and package updates while keeping each profile's race variants separate and protecting built-in records.

## Requirements

### Requirement: Persistent records

The loader SHALL persist and retrieve custom-track records by player profile, stable track ID and race variant, independently of the stock record store.

#### Scenario: Finish a race and restart

- **WHEN** a player earns a record on a custom circuit and restarts the game
- **THEN** the same profile sees the record for that circuit and variant

### Requirement: Record identity and profile isolation

The loader SHALL preserve custom records across display-name changes and isolate records between profiles, circuits and variants.

#### Scenario: Rename a custom track

- **WHEN** a package changes its display name while preserving its ID
- **THEN** its previous records remain visible to their original profile and variant

### Requirement: Existing profile compatibility

The loader SHALL support custom records on existing profiles without profile migration or pre-populated records, while preserving built-in records.

#### Scenario: Install a custom circuit with an existing profile

- **WHEN** the player opens the custom circuit's records for the first time
- **THEN** it shows an empty record state and the stock records remain available

### Requirement: Record lifecycle and retention

The loader SHALL create custom-track records from results earned in a race, keep the fastest time per holder and car, and retain those records per player profile, stable track ID, direction and mirror across restarts, package removal and reinstall, within the retention bound recorded in the change design. Deleting a profile SHALL end its custom records.

#### Scenario: Earn and improve a record

- **WHEN** a player finishes two races on a custom circuit with the same holder and car and the second time is faster
- **THEN** the circuit's records show the faster time once, under that holder and car

#### Scenario: Record a second variant

- **WHEN** a player records a result in the forward direction and then races the same circuit backward or mirrored
- **THEN** the new result does not replace the forward entry and the forward entry stays visible

#### Scenario: Remove and reinstall a package

- **WHEN** a package directory is removed and later reinstalled with the same ID
- **THEN** the profile that recorded results on it sees those entries again without racing it

#### Scenario: Delete a profile

- **WHEN** a player deletes a profile that had custom records and starts another one
- **THEN** the new profile shows the empty record state for every custom circuit
