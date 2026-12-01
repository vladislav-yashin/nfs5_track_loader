# Agent instructions

## OpenSpec workflow

- Read the applicable specs and active changes before planning behavior changes. Maintain the proposal, design, delta specs and unchecked tasks for each proposed capability.
- Write artifacts in English. Make specifications describe externally observable behavior, compatibility and acceptance criteria. Record implementation choices separately when approved.
- Validate each change with `openspec validate <change-id> --strict`. Apply and archive changes only when requested and after the relevant checks pass.

## Independent implementation

- Author the loader and renderer independently. Do not copy, port, rewrite, or use Open Unleashed source or derivatives as implementation templates, including earlier experimental integrations.
- Use observable game behavior, independently collected measurements and authorized public documentation as reference material. Record provenance for external material and dependencies.
- Keep private captures, game assets, saves, binaries and machine-specific notes under `.local/references/` when needed. Keep them out of version control. Use project-relative paths or portable placeholders in tracked files.

## Integration

- Coordinate the versioned distribution contract with `nfspu_track_editor`. Verify changes against a clean Enhanced installation, an existing profile and multiple installed custom tracks.
- Use staging for test packages and avoid modifying the fixture installation or stock assets.
