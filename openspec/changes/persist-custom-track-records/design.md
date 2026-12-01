## Context

Custom circuits need records that survive restarts and work with existing profiles.

## Goals / Non-Goals

- Preserve custom results independently of the game's existing record table.
- This change covers the capability defined in its delta spec.

## Decisions

Depends on `load-custom-track-packages`. The stable package ID, profile identity and race variant define record identity. A display-name change preserves identity.
