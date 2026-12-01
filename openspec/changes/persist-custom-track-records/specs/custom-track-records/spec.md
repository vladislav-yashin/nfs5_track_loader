## ADDED Requirements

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
