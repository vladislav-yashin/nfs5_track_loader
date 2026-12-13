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

### Requirement: Optional sky resources

The package contract SHALL accept the engine's three sky files as one optional group: `sky_textures`
(`.fsh`), `sky_geometry` (`.bin`) and `sky_config` (`.txt`). The group SHALL be all-or-none, and a
package that declares none SHALL stay valid.

#### Scenario: Reject a partial sky group

- **WHEN** a package declares only some of `sky_textures`, `sky_geometry` and `sky_config`
- **THEN** discovery reports the missing field by name and the package is not offered to the engine

#### Scenario: Accept a package without sky resources

- **WHEN** a package declares none of the three sky resources
- **THEN** the package is valid and the loader leaves its sky requests to the installation

### Requirement: Packaged sky served by role

The loader SHALL serve a `GameData\Track\Sky\<id>.<ext>` request of an installed package from the
declared file of the matching role, whatever that file is named, and SHALL leave a stock stem and a
package without a sky group untouched.

#### Scenario: Render the packaged sky

- **WHEN** the engine requests the sky file of a package that declares the sky group
- **THEN** the loader serves the declared file of that role from the package directory and the circuit renders its own sky

#### Scenario: Render the default sky

- **WHEN** the requested sky stem belongs to a stock circuit or to a package without a sky group
- **THEN** the request continues into the installation and the engine renders its default sky

### Requirement: Additive track registration

The loader SHALL list playable custom circuits alongside built-in circuits and start supported events from their packaged resources without editing the built-in catalog or requiring a new profile.

#### Scenario: Install a second circuit

- **WHEN** a player with an existing profile adds a second compatible package
- **THEN** both circuits are available after restart with the same ASI and the original GameData files remain intact

#### Scenario: Restart with previously registered circuits

- **WHEN** a player restarts with a package ID already present in the profile, even with different capitalization or a changed display name
- **THEN** the loader SHALL keep all prior rows and results and SHALL NOT append another row for that ID
- **AND** the circuit remains available once in the selection list

#### Scenario: Open Location Setup without preview artwork

- **WHEN** Location Setup is opened for an installed circuit whose front-end preview artwork is unavailable
- **THEN** the screen opens with usable race settings and omits the unavailable preview
- **AND** artwork that the game can load continues to display normally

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

### Requirement: Transparent file tracing

Resource tracing SHALL preserve the file-open result and Windows last-error status
reported to the game for package and pass-through requests.

#### Scenario: An installed package loses a resource

- **WHEN** a declared file disappears after discovery and the game opens it with tracing enabled
- **THEN** the game receives the same failed open and file-not-found error as with tracing disabled

#### Scenario: A package resource is locked

- **WHEN** an existing handle prevents the game from opening a resource with the requested sharing mode
- **THEN** the game receives the sharing violation at both trace and normal log levels
