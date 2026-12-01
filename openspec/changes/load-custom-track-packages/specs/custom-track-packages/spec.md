## ADDED Requirements

### Requirement: Versioned package contract

The loader SHALL accept packages installed in `CustomTracks/<track-id>/` with a versioned manifest containing a stable track ID, display metadata, the declared playable directions and package-relative resource references. The contract SHALL define required resources and compatibility requirements.

#### Scenario: Install a complete package

- **WHEN** a supported package is present at startup
- **THEN** the loader discovers its declared directions and resolves their resources within the package

### Requirement: Engine-defined directions and mirroring

The loader SHALL expose the circuit with the game's own direction and mirror settings instead of package-defined race modes. A package SHALL declare the resources for each supported direction, and mirroring SHALL NOT require additional package data.

#### Scenario: Race a package in both directions

- **WHEN** the player selects the forward or the backward direction for an installed package
- **THEN** the race starts from the packaged start scene for that direction

#### Scenario: Mirror an installed package

- **WHEN** the player enables the mirrored variant of an installed package
- **THEN** the circuit loads from the same package resources

### Requirement: Racing lines for both directions

The package contract SHALL require a racing line for each direction, `racing_line_forward`
(`<id>0.lsp`) and `racing_line_backward` (`<id>1.lsp`), because the engine loads
`GameData\Track\racer\work\<id><0|1>.lsp` before it starts a race. The loader SHALL serve the
declared file of the requested direction from the package and SHALL reject a package that lacks
either racing line.

#### Scenario: Race with the packaged racing line

- **WHEN** the engine requests the racing line of the forward or the backward direction of an installed package
- **THEN** the loader serves the declared file of that direction from the package directory instead of the installation copy

#### Scenario: Reject a package without a racing line

- **WHEN** a package does not ship both declared racing lines
- **THEN** discovery reports the missing resource by field name and the package is not offered to the engine

### Requirement: Additive track registration

The loader SHALL list playable custom circuits alongside built-in circuits and start supported events from their packaged resources without editing the built-in catalog or requiring a new profile.

#### Scenario: Install a second circuit

- **WHEN** a player with an existing profile adds a second compatible package
- **THEN** both circuits are available after restart with the same ASI and the original GameData files remain intact

### Requirement: Package-provided circuit names

The loader SHALL show the display name from the package manifest for the circuit's reserved label ids, including the selector label, without editing locale files or any built-in string. If the name cannot be provided, the loader SHALL report the condition and SHALL NOT show another circuit's name.

#### Scenario: Show a package name in the circuit list

- **WHEN** a valid package is installed and the circuit list is opened
- **THEN** the circuit appears under its manifest display name beside the built-in circuits

#### Scenario: Show the same name in the circuit selector

- **WHEN** the front end requests the selector label of an installed package
- **THEN** the selector resolves to the same manifest display name

#### Scenario: Name unavailable

- **WHEN** the loader cannot provide the display name
- **THEN** it logs the affected package and leaves every built-in circuit name unchanged

### Requirement: Package isolation and diagnostics

The loader SHALL reject unsupported versions, missing required resources, duplicate custom identities and resource references outside the package. It SHALL identify affected packages and preserve access to built-in and unrelated valid circuits.

#### Scenario: Discover invalid packages alongside a valid circuit

- **WHEN** one package is incomplete or two packages claim the same ID
- **THEN** the affected packages are reported and the unrelated valid circuit remains playable
