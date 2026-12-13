## Context

Custom circuits need records that survive restarts and work with existing profiles.

## Goals / Non-Goals

- Preserve custom results independently of the game's existing record table.
- This change covers the capability defined in its delta spec.

## Decisions

Depends on `load-custom-track-packages`. The stable package ID, profile identity and race variant define record identity. A display-name change preserves identity.

### Identity: profile, stable package ID and engine race variant

Three identity questions are resolved for this capability.

- **Race variant.** A variant is the engine race setup: direction (forward or backward) and mirror
  (on or off). The dependency already treats both as engine features rather than package data, so a
  package declares no variants. A custom record is keyed by profile, package ID, direction and
  mirror: a backward or mirrored result never changes a forward, unmirrored entry, and each variant
  shows its own entries.
- **Profile identity.** The profile is the one currently loaded, as selected in the game front end.
  Its display name is not part of identity, so renaming a profile preserves its records and deleting
  a profile ends them.
- **Package identity.** The manifest `id` is the whole package identity. Display name, version and
  resource content are not part of it, so a rename, a version bump or a resource update keeps every
  record earned under that ID.

The presentation of the variant dimension is unverified: the stock record screen may show a single
result list per circuit that cannot tell a forward record from a backward or mirrored one. Task 1.2
includes a manual in-game check of that screen. If it cannot distinguish variants, the observable
surface of variant-keyed records must be revisited before implementation.

### Observable record lifecycle

- **Creation.** Finishing a race on a custom circuit with a result the game records (holder, car,
  best time) adds an entry for that profile, package ID, direction and mirror. Nothing is created
  ahead of the first result: a freshly installed package shows the game's empty result state, and
  every built-in circuit keeps its own records untouched.
- **Update.** A result from a holder and car that already has an entry keeps the faster of the two
  times; any other holder and car adds an entry. A variant's list holds as many entries as the game
  presents for a built-in circuit, so once the list is full only a time faster than the slowest
  entry replaces it and a slower result is not kept.
- **Persistence.** Entries survive a restart and appear again on the same profile, circuit and
  variant when the circuit's records are opened. An existing profile needs no migration and no
  pre-populated records.
- **Isolation.** Built-in records keep their holder names and times exactly. One package never shows
  another package's entries, one profile never sees another profile's entries, and one variant never
  shows another variant's entries.
- **Retention on removal.** Nothing a player earns is deleted implicitly. Removing a package
  directory from `CustomTracks/` keeps its records, and reinstalling a package with the same ID makes
  them visible again to the same profile and variant without a new race. Only the retention bound and
  profile deletion end records.
- **Retention bound.** Per profile, records are retained for every package ID that is installed plus
  at most 32 package IDs that are no longer installed, most recently earned first: earning or
  improving a result marks that package ID as most recent. When retaining the records of a 33rd
  removed package ID would exceed the bound, the least recently earned removed package ID's records
  for that profile are discarded. Observable consequence: a player who has recorded results on more
  than 32 package IDs and later reinstalls a long-unused one sees the empty state for it, while every
  installed package always keeps its records. Retained data grows with the number of profiles and is
  bounded per profile beyond that.

### Verification surface

Everything above is observable without inspecting files: the game's own record screen for an
installed custom circuit, the same screen for a built-in circuit, and a restart between two
observations. Two items need the manual in-game run in task 1.2:

- whether the stock record screen distinguishes direction and mirror, see the identity decision;
- the entry-matching rule the engine applies when it presents a built-in circuit's list (holder and
  car, or holder alone), so the custom list follows observed behavior instead of an assumed one.
