## ADDED Requirements

### Requirement: Stock driver remains installed

The local experimental backend SHALL leave the installed DX11 driver file
and the ordinary game rendering path unchanged. It SHALL only substitute
a view after its stock context, package geometry, and destination validate.

#### Scenario: An unsupported driver or package is encountered

- **WHEN** driver identity, current target, or package identity cannot be verified
- **THEN** the corresponding draw uses native rendering

#### Scenario: An enabled backend sees an eligible custom package

- **WHEN** the loader serves an eligible custom package and the enabled backend verifies the package and draw destination
- **THEN** it starts accelerated rendering automatically for eligible views

### Requirement: Package acceleration preference

The loader SHALL accept an optional top-level schema 1 JSON boolean
`accelerate_rendering`. When omitted it SHALL default to true. A false value
SHALL use native rendering for that package. Non-boolean values SHALL be rejected.

#### Scenario: Switch between installed packages

- **WHEN** the player changes tracks in the same game process
- **THEN** the backend applies the newly selected package's preference
- **AND** acceleration for the previous package cannot affect the new race

#### Scenario: Start a stock race

- **WHEN** the selected track is supplied by the game instead of the loader
- **THEN** the backend leaves its rendering to the game

### Requirement: Single archive for high-resolution track textures

An eligible package SHALL use its declared track FSH as the source for both
the game and the accelerated backend. A supported HD FSH SHALL require no
additional resource declaration or authored fallback file.

#### Scenario: An accelerated package has large or rectangular BGRA textures

- **WHEN** a supported custom package uses an HD FSH and the acceleration backend is armed
- **THEN** the GPU path reads the original textures and mip levels
- **AND** the game receives compatible named textures for loading and native fallback
- **AND** the package archive stays byte-identical

#### Scenario: The package opts out

- **WHEN** a package disables accelerated rendering
- **THEN** the loader serves its declared texture archive unchanged

### Requirement: Independent camera acceptance

The experimental backend SHALL preserve the visible scene and accept the
rear-view mirror only after its own projection and destination validate.

#### Scenario: Accelerated rear-view draw succeeds

- **WHEN** a supported custom circuit is rendered in a verified mirror pass
- **THEN** the result stays upright within the mirror rectangle and preserves the surrounding frame

#### Scenario: An inverted camera is encountered during a transition

- **WHEN** the current mirror projection would draw the track upside down
- **THEN** the backend keeps the game in control of the mirror until a compatible view is verified

#### Scenario: The game is updating the rear-view camera

- **WHEN** the mirror camera changes and its transform has yet to be applied
- **THEN** the early GPU pass waits for the updated view and keeps any native draws already rendered in that pass

#### Scenario: The main camera is in the cockpit or at the bumper

- **WHEN** a supported custom circuit uses a cockpit or bumper camera
- **THEN** the track aligns with the active main view through camera changes, retaining any track geometry already drawn by the game
- **AND** the rear-view mirror continues to use its separately validated view
