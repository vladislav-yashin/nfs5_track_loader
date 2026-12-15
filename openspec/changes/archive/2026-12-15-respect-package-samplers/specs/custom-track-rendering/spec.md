## ADDED Requirements

### Requirement: Optional independent material addressing

For an eligible package intentionally opting its exact geometry into material
addressing, the accelerated renderer SHALL respect the declared repeat or
clamp mode on each axis independently in both verified views. The extension
SHALL NOT be required for acceleration, change the original textures, or
affect the sampling of other packages.

#### Scenario: An edge overlays repeating ground

- **WHEN** a material requests clamp across a strip and repeat along it
- **THEN** filtering at the clamped boundary does not pull in the opposite edge
- **AND** the longitudinal texture still repeats
- **AND** another material sharing the image retains its own addressing

#### Scenario: Reversed axes

- **WHEN** an opted-in material requests repeat on U and clamp on V
- **THEN** U repeats and V clamps for both main and selected mirror draws

#### Scenario: Original package or unsupported addressing

- **WHEN** the marker is absent, invalid, stale or not a supported version
- **THEN** the entire package retains repeat on both axes
- **AND** eligibility for acceleration is unchanged

#### Scenario: Unrecognised material pair

- **WHEN** a valid marker accompanies a material with an unknown address word
- **THEN** that material uses repeat on both axes
- **AND** valid pairs in the same package remain effective
