## 1. Research spike and hook anchors

- [x] 1.1 Locate the catalog load, the availability scan, the per-mode track list and the file open path in USA v3.5; record functions, globals and record layout in `.local/references/spike-track-catalogue/README.md`.
- [x] 1.2 Confirm the `0x4A8`-byte record layout against `FEData/Data/nfs5.trk` and against the file set the editor stages into `GameData/Track`.
- [x] 1.3 Verify the exported package against the working installation copy: contract check passes, empty start scenes do not block a race start, and the circuit name resolves through the locale table rather than the record name.
- [x] 1.4 Determine whether the engine's `*.scn` and `*.crp` directory enumerations must include packaged files, and record whether `FindFirstFileA`/`FindNextFileA` coverage is required.

## 2. Package contract v1

- [x] 2.1 Publish the versioned manifest schema and the required resource set, with a portable example package layout under `docs/`; verify the example matches the loader's accepted fields.
- [x] 2.2 Implement discovery and validation in a headless library with a CLI entry point: schema version, id and name limits, path containment, duplicate identity, required and optional resources.
- [x] 2.3 Add fixture packages and tests for a valid package, an unsupported schema, a missing required resource, a duplicate id against stock and against another package, a traversal reference and an over-long id or name.
- [x] 2.4 Hand the contract to `nfspu_track_editor` and confirm the export change consumes the same field names and limits.
  - Compared the current Enhanced exporter with the loader contract. It writes schema 1, enforces the 19-character ID and name limits, and includes the required racing-line pair, optional camera and sky resources, track type, and the optional Boolean acceleration preference. The loader CLI accepted Brands Hatch Indy and Small Race Track against the installed stock catalogue without warnings.
- [x] 2.5 Add the racing lines to the package contract as required resources: `racing_line_forward`
  is `<id>0.lsp` and `racing_line_backward` is `<id>1.lsp`, the files the engine loads before it
  starts a race. A package that lacks either one is rejected at discovery with a `missing_resource`
  error that names the field, instead of being installed and then stopping the race start behind a
  modal dialog.
  - Engine evidence: `FUN_004031f0` @0x004031f0 builds `%s%s%d.lsp` from the catalog record stem
    (`record + 0x08`, read at 0x00439e64; format string at 0x005cbda8, format site 0x00403281) and
    `FUN_004033d0` @0x004033d0 loads it through `FUN_0059e440` -> `FILE_loadpack` 0x005321b0.
    `FUN_0059e440` probes two roots and, on a double miss, hands the empty string `&DAT_005e8e50`
    to the error path `FUN_0056e4a0` (`\real\cmn\loadpack.c` line 146, message set at 0x0056e4ca),
    after which the engine falls back to a zero-filled racing line (0x0040342b..0x00403435) and the
    race only starts once the dialog is dismissed. Every retail circuit ships
    `GameData\Track\racer\work\<stem>0.lsp` (forward) and `<stem>1.lsp` (backward), 2604 bytes each
    (4 + 8*325, first dword 1).

- [x] 2.6 Add the engine's three sky files to schema 1 as one optional group: `sky_textures` (`.fsh`),
  `sky_geometry` (`.bin`) and `sky_config` (`.txt`). The schema version does not change, so existing
  packages stay valid; the group is all-or-none, so a package that declares one or two members is
  rejected with an `incomplete_sky_group` finding that names the missing field, while a package that
  declares none is valid and renders the engine's default sky.
  - Engine evidence: the sky is not inside the `.crp`. At race start the engine loads three separate
    files beside the circuit with graceful `default.*` fallbacks: `%sSky\%s.fsh` (textures,
    `FUN_0045dbd0`, format string `0x5cf130`), `%sSky\%s.bin` (geometry, `FUN_00459660`, format
    string `0x5ceefc`) and `%sSky\%s.txt` (layer configuration, format string `0x5cf518`).
  - Symptom: the failing installation rendered a red sky; the working reference installation carries
    `Sky\brands_hatch_indy.{fsh,bin,txt}` at 160112 / 29148 / 3458 bytes.
  - All-or-none rationale: textures, geometry and the layer table that indexes them are one unit in
    the engine, so a subset would render a sky assembled from mixed sources instead of failing
    visibly, which is harder to diagnose than a rejected package.

## 3. ASI skeleton and catalog injection

- [x] 3.1 Add a 32-bit `cdylib` workspace with `InitializeASI`, executable timestamp and image-size guard, configuration file, startup log and no work inside `DllMain`.
- [x] 3.2 Run discovery at initialization and log one summary line per package with its validation state.
- [x] 3.3 Append validated packages to the in-memory catalog after `FUN_004fae20` returns, using the game allocator and the count/pointer globals, and to the filtered list before `FUN_004fbc10` builds the rows; verify the stock records are unchanged and the appended records survive a race and return to the menu.
  - Implemented and confirmed in game: `brands_hatch_indy` appears as an extra row in the circuit list, and the stock circuits are unchanged. Label verification is recorded under 3.5.
  - Confirmed 2026-12-01: the record survived a full race and the return to the menu - the same session shows a second race load of the package at 17.39 s after the first at 11.79 s, and the stock records are unchanged.
- [x] 3.4 Verify that the availability scan adds `<track-id>.crp`, the menu lists the circuit beside stock tracks and removing the package restores the original scan.
  - The player confirmed the menu listing in 3.3. The 2026-12-13 game log registered Brands Hatch Indy, Nordschleife and Small Race Track. A staged x86 scan with the same ASI listed 15 stock entries plus one valid package. After removing that package and restarting the harness, only the 15 stock entries remained. Verify the resulting in-game menu under 5.1.
- [x] 3.5 Append the package display name to the loaded front-end string table (title and selector ids) without editing `festrings.loc`; verify the circuit list shows the manifest name and a stock circuit name is never reused.
  - Approach decided, see `design.md`: redirect the by-id lookups `0x004E06D0` and `0x00508CB0` and resolve the reserved title id and the `title + 0x28` selector id to loader-owned strings. Appending a synthetic locale pack to `0x00690714` is rejected because those entries are resource objects.
  - Confirmed in game 2026-12-01 on the working installation: the circuit list shows `Brands Hatch Indy` beside the fifteen stock circuits, no stock name is reused, and the startup log registers title `24257` and selector `24297`.

- [x] 3.6 Register only missing package IDs in the loaded catalogue. Keep old duplicate rows and results intact and continue to populate the circuit list for every installed package.
  - Tests cover a fresh catalogue, a new package alongside two older registrations with different capitalization and numeric IDs, a saved time and a restart. Both staged launches added two menu entries and zero saved rows.

## 4. Virtual file layer

- [x] 4.1 Install `CreateFileA` redirects that map `GameData/Track/<track-id>*` to the package file set, folded case-insensitively, with containment checks and no redirect outside `GameData/Track`. The engine does not import `GetFileAttributesA`, so no attribute hook is needed.
- [x] 4.2 Verify package routing for every resource class and an observable failure or stock fallback for missing files.
  - On 2026-12-13 an x86 harness loaded the release ASI and compared distinct payloads for all 13 roles through the game's file API. Geometry, textures, edges, environment, map, both starts, cameras, both racing lines and all three sky resources matched. Discovery rejected a second package missing its edges. Removing the valid package's edges after discovery returned an invalid file handle.
- [x] 4.3 Verify that resource routing coexists with Enhanced's gameplay redirect and tracing preserves file-open failures.
  - On 2026-12-13 both layers traced the same requests during Enhanced startup. The x86 harness traced all 13 package roles separately. The original ASI returned 183 when logging a missing file or sharing violation. The fixed ASI returned an invalid handle with error 2 or 32 respectively at both log levels. The release smoke test now checks the sharing violation in both modes.
- [x] 4.4 Cover `FindFirstFileA`/`FindNextFileA` when task 1.4 shows that the engine enumerates packaged `*.scn` or `*.crp` files.
- [x] 4.5 Serve the racing lines from the package: map `GameData\Track\racer\work\<id>0.lsp` and
  `<id>1.lsp` to the declared resource of the package. The track redirect strips the optional
  `racer\work\` prefix after `GameData\track\` and then applies the existing bare-name rules, so the
  declared file names stay plain file names in the manifest and the package is still resolved by its
  own identity only; no package file is ever served for another package's or a stock circuit's stem.
- [x] 4.6 Accept race starts in both directions and verify routing of the two racing lines.
  - The player signed off on manual game checks on 2026-12-13. The earlier forward race trace recorded `0.lsp`. The x86 file-layer trace recorded both `0.lsp` and `1.lsp`. No separate reverse-race trace was supplied.

- [x] 4.7 Serve the sky files from the package: map `GameData\Track\Sky\<id>.fsh`, `<id>.bin` and
  `<id>.txt` to the declared `sky_textures`, `sky_geometry` and `sky_config` file of the package. The
  redirect strips one optional `sky\` prefix after `GameData\track\` - the same place the
  `racer\work\` case strips its subdirectory - then accepts only the package's own stem and the three
  sky extensions, and resolves the file by role, so `Sky\<id>.fsh` never picks up the circuit's
  texture archive `<id>.fsh` and works whatever the declared file is called (the editor stages
  `<id>_sky.fsh`, `<id>_sky.bin`, `<id>_sky.txt`).
  - Engine evidence: the file layer rejected every remainder that still contained a backslash, so a
    request below `GameData\Track\Sky\` could not be matched at all before this change, even when the
    three files were present in the package.
  - Pass-through: a stock sky (`Sky\alps.fsh`), a package that declares no sky group, a further
    subdirectory, `..` and a colon all continue into the installation unchanged, so the engine's
    `default.*` fallback and every stock circuit keep working.
- [x] 4.8 Verify manually in game: a package with the sky group renders its own sky instead of the red
  default, and the startup or race trace shows the three sky files served from the package.
  - Confirmed in game 2026-12-01: the track renders its own sky, no red sky; the trace serves
    `Sky\brands_hatch_indy.{fsh,bin,txt}` from the package in both race loads of the session.

## 5. Acceptance

The player accepted the manual gameplay checks on 2026-12-13 after repeated use.
The evidence below distinguishes staged checks from that sign-off.

- [x] 5.1 On clean Enhanced with an existing profile, select, race and return to the menu with each of two independently installed packages. Repeat with one package, then remove it and verify that the restarted game's menu shows the original stock list.
  - The staged Enhanced startup registered two packages with a copied profile. The live installation registered three and ran Brands Hatch Indy. The removal check is recorded in 3.4.
- [x] 5.2 Verify that a broken or duplicate package is reported and leaves the other package and every stock circuit playable.
  - The staged scan rejected the incomplete package, served the valid package and read all 15 stock test entries. Duplicate rejection passed the core tests.
- [x] 5.3 Compare `FEData/Data/nfs5.trk`, `SaveData/nfs5.trk`, the locale files and `GameData/Track` before and after a session and confirm they are byte-identical.
  - Before the fix, the game appended two duplicate rows at menu startup, increasing the copied profile from 44,104 to 46,488 bytes. On 2026-12-13 two staged Enhanced launches with the fix, first with tracing enabled and then disabled, preserved all 39 rows and all 448 file hashes including the original DX11 driver. The comparison covers menu startup with both packages already registered.
- [x] 5.4 Run the format, lint, test and release build checks and record the verified executable identity in the release notes.
  - The [single-ASI build](../../../../docs/release-notes.md) passed formatting, host and i686 Clippy, workspace tests, 317 i686 tests and the passive loader check.
- [x] 5.5 Visually confirm that Location Setup still displays available stock artwork with the missing-preview guard active.
  - The player accepted the visual check. The x86 regression covers both the normal and missing-preview branches, including stack cleanup and the next carousel index.
