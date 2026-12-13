# Design

## Context

Schema 1 packages receive synthetic records in the game catalogue and the front-end list. The USA v3.5 executable compares the word at record offset `0x6E` with `1` when enabling lap selection and reading the configured lap count. The stock Monaco and working Brands Hatch Indy records carry `1` at that offset. Package records currently leave the word zero.

## Goals / Non-Goals

Carry the author's track type through validation and both catalogue paths. The advertised type is package metadata. Track geometry and the racing lines are authored separately.

## Decisions

- Use a typed optional-on-disk `track_type` field in schema 1. Its absence decodes as `sprint`, keeping existing archives compatible and avoiding guesses from track names or geometry.
- Map `circuit` to `1` and `sprint` to `0` in the catalogue record. Use the same encoded record for race settings and selector rows.
- Refresh the type word in loaded records for the same package stem before publishing the expanded catalogue. An existing profile can contain several earlier registrations, so a newly appended record alone cannot make the game use the new type. Keep every other byte of each loaded record.
- Reject malformed or unknown values through the normal manifest error path.

## Risks / Trade-offs

Older loaders reject the new field under their strict parser. Distribute the updated loader with installation instructions that name this contract extension. Existing packages can opt in by updating the manifest.
