## ADDED Requirements

### Requirement: Visibility through layered translucent scenery

For a compatible custom circuit with partially transparent FullAmbient
textures the accelerated renderer SHALL preserve the visible contribution of
background scenery through translucent foreground samples in each verified view.
It SHALL retain solid occlusion, respect the selected draw set and leave
Opaque-only packages on their existing rendering path.

#### Scenario: A filtered foreground mesh overlaps foliage

- **WHEN** a partially transparent mesh lies in front of visible foliage
- **THEN** the foliage contributes through the mesh regardless of the order of the two materials
- **AND** reverse windings for the same two-sided surface do not double its opacity

#### Scenario: Opaque and cutout samples share a texture

- **WHEN** a texture includes empty, translucent and fully solid regions
- **THEN** a solid sample occludes more distant scenery
- **AND** a rejected sample contributes neither colour nor depth
- **AND** changing mip level does not make a surviving fractional sample a solid occluder

#### Scenario: Independent mirror submission

- **WHEN** the renderer receives a scoped mirror selection
- **THEN** it combines only selected layers inside the mirror rectangle
- **AND** existing nearer native depth continues to occlude them
- **AND** the caller's graphics state is restored

#### Scenario: Additional surfaces are unsupported

- **WHEN** the required graphics capabilities or matching surfaces are unavailable
- **THEN** the package renderer declines the submission before drawing to the destination
- **AND** native rendering remains available
