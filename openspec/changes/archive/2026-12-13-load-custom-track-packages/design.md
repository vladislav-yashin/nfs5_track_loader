## Context

Players need to install multiple circuits on NFS5 Enhanced without editing the built-in track
catalog. The engine reads its catalog from `FEData/Data/nfs5.trk` (1192-byte records), builds the
list of available circuits from a `GameData/Track/*.crp` directory scan, and opens every track
resource through the Win32 file layer as `GameData/Track/<stem>.<ext>`.

Research for this change is recorded in `.local/references/spike-track-catalogue/` and summarized
under "Decisions". The anchors below were verified against the USA PC v3.5 executable
(timestamp `0x393C2E8F`, image size `0x002E3000`) and cross-checked against public reference
material. The renderer has separate [provenance](../../../../docs/renderer-provenance.md).

## Goals / Non-Goals

- Define the shared package contract and register playable custom circuits from `CustomTracks/`.
- This change covers the capability defined in its delta spec.
- Keep the game installation read-only: no catalog, locale, record or resource file is edited.
- Keep package discovery and registration independent of renderer availability and editor internals.

## Decisions

### A package is a flat resource set plus a versioned manifest

`CustomTracks/<track-id>/manifest.json` describes the circuit; the resources are the same names the
editor already stages into `GameData/Track` (`<track-id>.crp`, `.fsh`, `.edg`, `.env`, `.map`,
`<track-id>_fstart.scn`, `<track-id>_bstart.scn`, `<track-id>0.lsp`, `<track-id>1.lsp`, optional
`<track-id>_cameras.scn`).

Manifest v1 fields:

```json
{
  "schema": 1,
  "id": "brands_hatch_indy",
  "name": "Brands Hatch Indy",
  "version": "1.0.0",
  "author": "author name",
  "resources": {
    "geometry": "brands_hatch_indy.crp",
    "textures": "brands_hatch_indy.fsh",
    "edges": "brands_hatch_indy.edg",
    "environment": "brands_hatch_indy.env",
    "map": "brands_hatch_indy.map",
    "start_forward": "brands_hatch_indy_fstart.scn",
    "start_backward": "brands_hatch_indy_bstart.scn",
    "racing_line_forward": "brands_hatch_indy0.lsp",
    "racing_line_backward": "brands_hatch_indy1.lsp"
  }
}
```

`id` becomes the catalog resource stem and must be a single path segment of at most 19 ASCII
characters that is not already used by the installation. `name` is the displayed circuit name (at
most 19 characters, matching the catalog field). Resource references are package-relative file
names; absolute paths, `..` and nested directories are rejected.

Direction and mirror are engine features, not package variants: the catalog has no variant field,
the race setup selects the direction and the engine reads the matching start scene. A package
declares both start scenes so either direction is playable, and mirroring needs no extra data.

### Resource access goes through a name-based virtual file layer

The engine opens every track resource by name through the Win32 file layer, so the loader maps
`GameData/Track/<track-id>.<ext>` and `GameData/Track/<track-id>_<suffix>` to the package file of
the same name. This keeps the installation byte-identical, needs no knowledge of CRP/FSH/EDG
formats, and covers resource names that are not listed in the manifest.

The redirect hooks the executable's `CreateFileA` import and chains to the previous
handler so that NFS5 Enhanced can also redirect gameplay reads. The supported
executable has no matching `GetFileAttributesA` import. Names are matched case-insensitively after path folding, only inside
`GameData/Track`, and only when the package contains the requested file.

The hook preserves the caller's thread-local Windows error across path resolution.
It restores that value before invoking the next handler, then captures the handler's
last error immediately after the call. A scope guard restores the result after
logging, renderer notifications and temporary path cleanup. This covers successful
opens that report a status as well as failed opens.

### Racing lines are required package resources

The engine loads a racing line before it starts the race and does not treat a missing one as a
recoverable condition:

- `FUN_004031f0` @0x004031f0 builds `%s%s%d.lsp` (format string at 0x005cbda8, format site
  `0x00403281`) from the catalog record stem (`record + 0x08`, read at `0x00439e64`). The `%d` is
  the direction index, so forward is `<stem>0.lsp` and backward is `<stem>1.lsp`.
- `FUN_004033d0` @0x004033d0 loads that name through `FUN_0059e440`, which ends in `FILE_loadpack`
  (`0x005321b0`) inside `\real\cmn\loadpack.c`.
- `FUN_0059e440` probes two roots. On a double miss it hands the empty string `&DAT_005e8e50` (a
  single `0x00` byte) to the error path `FUN_0056e4a0`, which sets the modal
  `FILE_loadpack - unable to unpack file` message at line 146 (`0x0056e4ca`). The engine then falls
  back to a zero-filled racing line (`0x0040342b..0x00403435`) and the race starts only after the
  player dismisses the dialog.

Every retail circuit ships both files under `GameData\Track\racer\work\` with 2604 bytes (4 + 8*325,
first dword `1`), so a package cannot be complete without them.

Therefore `racing_line_forward` (`<id>0.lsp`) and `racing_line_backward` (`<id>1.lsp`) are required
resources of contract v1 and a package that lacks either is rejected at discovery with a
`missing_resource` finding that names the field. They are not optional with an engine fallback: the
fallback is a zeroed line plus a modal dialog on every race start, which reads as a loading failure
to the player, and the loader cannot synthesize a line from the geometry. Declaring them in the
manifest keeps the file names validator-controlled (plain file name, `.lsp` extension, containment)
instead of relying on the undeclared-file convention.

The file layer serves them from the package because the engine requests them through the same
`GameData` path prefix as every other track resource; the redirect strips one optional `racer\work\`
prefix after `GameData\track\` and then applies the existing bare-name rules, so
`GameData\Track\racer\work\<id>0.lsp` maps to the declared package file while a stock stem such as
`racer\work\coastal0.lsp` passes through untouched. `<id><0|1>.lsp` is also accepted as an
undeclared package file, for parity with the other derived names; the rule accepts only the
direction digits `0` and `1`, because those are the only names the engine derives.

Residual note on the `.crp` container: the racing-line failure is independent of the container
format. `FUN_004876e0` / `FUN_0059f8f0` accept a header-less raw `karT` container, so the packaged
geometry loads either way. The remaining distinction is size only: above 16 MB the 24-bit stream
header cannot describe the payload, so a raw container is the only form the loader accepts today.

### Sky resources are an optional all-or-none group

The sky is not stored inside the `.crp`. At race start the engine loads three separate files beside
the circuit, each with its own graceful `default.*` fallback:

- textures - `%sSky\%s.fsh` (`FUN_0045dbd0`, format string `0x5cf130`);
- geometry - `%sSky\%s.bin` (`FUN_00459660`, format string `0x5ceefc`);
- layer configuration - `%sSky\%s.txt` (format string `0x5cf518`).

Because the fallback is graceful, a package without them still races - but it renders the engine's
default sky. The observed defect is a red sky on the failing installation, while the working
reference installation carries `Sky\brands_hatch_indy.{fsh,bin,txt}` at 160112 / 29148 / 3458 bytes.

Contract v1 therefore gains `sky_textures` (`.fsh`), `sky_geometry` (`.bin`) and `sky_config`
(`.txt`) as one **optional group, without a schema bump**: every existing package stays valid, and a
package that declares none keeps the engine's own fallback, which is the behaviour of the stock
circuits that ship no sky of their own. The group is all-or-none; a partial declaration is rejected
with the `incomplete_sky_group` finding, which names the missing field. The three files are one unit
in the engine - textures, geometry and the layer table that indexes them - so a subset would render a
sky assembled from mixed sources, which is the red or black sky this change exists to remove, and a
rejected package is far easier to diagnose than a wrong picture.

Serving is by role, never by name. The engine requests `GameData\Track\Sky\<id>.fsh`, `<id>.bin` and
`<id>.txt`, while a package stores the `_sky` suffixed files (`<id>_sky.fsh`, `<id>_sky.bin`,
`<id>_sky.txt`) that the editor stages, because `<id>.fsh` is already the circuit's texture archive.
The file layer strips one optional `sky\` prefix after `GameData\track\` - the same way the
`racer\work\` racing-line case strips its subdirectory - then requires the package's own stem, one of
the three sky extensions, no further backslash and no colon, and answers with the declared file of
the matching role. A package without a sky group answers nothing, so the request continues into the
installation and the engine fallback applies; a stock name such as `Sky\alps.fsh` cannot match a
package. The layer had to change because it rejected every remainder that still contained a backslash,
so the sky was unreachable even when the files were present.

### Reuse loaded registrations and append missing packages in memory

The catalog is parsed once by `FUN_004fae20` into a game-heap block; the count and pointer are the
globals `0x00691C94` and `0x00691CE8` (with `0x00691C90` freed at shutdown). After that function
returns, the loader allocates `(count + added) * 0x4A8` with the game allocator (`FUN_0059ecb0`),
copies all loaded records, appends one normalized record per missing package and publishes the new
pointer and count. The original block is retained until shutdown so no live reference dangles.

The game can load previous registrations from `SaveData/nfs5.trk` and write the table back at
menu startup. Match the package ID against the complete resource stem ignoring ASCII case.
Keep every saved row in order, including duplicates from earlier builds, and preserve result
slots. Only the existing track type refresh can change a matching row. The filtered menu list
still receives each installed package once, even when the saved table needs no new rows.

A record carries: numeric id at `+0x00`, front-end label id at `+0x04`, resource stem at `+0x08`,
short names at `+0x30`/`+0x44`/`+0x58`, category flags at `+0x6C`/`+0x6E`, and 8 result slots of
`0x4C` bytes from `+0x1B0` (holder name, car name, best time `359999` = empty). The loader picks the
lowest free numeric id, clears the result slots, and copies the package name into the display fields.

### Display names are resolved through the engine's by-id string lookup

The catalog's `+0x30` field is not the name the circuit list shows: stock records carry stale sibling
names there (`castle` holds `Forest`, `monaco1` holds `alps`), while `FEData/Locale/FEStrings.csv`
maps the record's `+0x04` id to the real name (`311` = `Skid Pad`). The front end reads that id with
`FUN_004fb170` (`catalogue + 0x4A8 * index + 0x04`) and passes it to the global by-id lookup
`FUN_004e06d0`, which walks the loaded locale packs at `0x00690714` and asks each pack through
`FUN_00536da0`. An id that no pack answers yields the literal `Not Found` (`0x005D9B38`); that is the
label the first successful list injection produced before any string was provided.

`festrings.loc` is not edited. The loader reserves the title id and `title + 0x28` (selector) in the
catalog and redirects the two by-id entry points so those ids resolve to loader-owned NUL-terminated
strings:

- `0x004E06D0` - the global by-id lookup over the locale pack vector; this is the path the circuit
  list uses (`0x004FB28B` is its only call inside the track-name method `0x004FB280`);
- `0x00508CB0` - the `festrings` pack lookup, which shares the same id space and has one caller at
  `0x00508F4A`.

Each hook is a five-byte jump over the function prologue (`53 8B 5C 24 08` and `A1 58 9D 69 00`
respectively) with a stub that re-runs the displaced instructions and resumes the original body, so
every unknown id behaves exactly as before. The strings live for the process lifetime, so a caller may
keep the returned pointer. Both prologues are verified before patching; on a mismatch the loader logs
the condition and leaves the built-in fallback label in place, and still never shows another circuit's
name.

Appending a synthetic pack to `0x00690714` is rejected: those elements are resource objects.
`FUN_004e05e0` unloads them through `FUN_00531f90`, which reads a resource header at `-0x10` from the
pointer, selects the pool from the table at `0x006B4F20` and maintains shared refcount lists, so a
hand-built block would corrupt the heap at shutdown. Rebuilding the loaded string table in place was
also rejected: every pack keeps seven language blocks with relative offsets, and a partially extended
table would return an out-of-range slot for any language it was not extended for.

Both entry points are `cdecl` with one dword id and a `char *` result, so the stubs answer with a bare
`ret` and let the caller pop the argument. The recorded listing shows `c3 RET` as the only return in
each function (`0x004E06E3`, `0x004E0745`, `0x00508CBE`, `0x00508CCD`) and `ADD ESP,0x4` after each
call site (`0x004B877C`, `0x00508F4A`); the `__stdcall` note in the same corpus is the analysis
tool's default inference.

### Label ids stay above the front-end string tables

`0x004E06D0` answers every front-end string, not only track names: the part, car, tournament and
career strings of the clean installation are answered from the same id space, and the part name ids
alone span 5062-5192. A label id taken from that space would rename a menu entry, so the loader does
not allocate one.

The clean installation's `FEData/Locale/festrings.loc` (608 224 bytes) is a `LOCH`/`LOCI` table with
2 847 index entries whose highest id is **24 215**; the editor's verified registration wrote the
catalogue title 24 257. Labels are therefore allocated from `FIRST_PACKAGE_TITLE = 24 257` upward,
raised to `next_free_title` of the loaded catalogue when a record already owns an id there, in
41-id blocks (`title` and `title + 0x28`). A package that no longer fits below `u16::MAX - 0x28` is
reported and not registered rather than reusing an id, and the startup log names the base id and the
number of packages that received one.

Evidence: the entry count and the highest id were read from the reference copy of that table
(`.local/references/upstream/nfs5_enhanced/GameplayFixes/FEData/Locale/festrings.loc`) by counting
its `LOCI` id/index pairs; the tabulated part ids come from the public Enhanced subsystem table for
the parts shop; the editor's staged catalogue record (title 24 257) is recorded in
`.local/references/spike-track-catalogue/export-findings.md`.

### Front-end list injection anchors

`FUN_004fb750` re-creates the three pointer vectors (`0x00691D00`, `0x00691D04`, `0x00691D08`), scans
the `*.crp` set and calls `FUN_004fbc10` to build the rows; the loader appends its records at the
`call FUN_004fbc10` site (`0x004FBA67`).

`FUN_0047fb80(this, pos, value_ptr)` is a `__thiscall` that stores `*value_ptr` at `pos` and pops its
own arguments, so the value is passed by pointer - exactly as the engine does with `lea 0x1c(%esp)` at
`0x004FB997`. Row records are allocated with the two-argument wrapper `FUN_0059efc0(0x4A8,
FUN_004e0780(1))` (`0x004FB942`), the same call the engine uses.

A record with `+0x6C = 0` and `+0x6E = 0` behaves like a normal circuit: category-3 records appear only
in an explicit mode or through the table at `0x00691E64`, and `+0x6E = 1` additionally marks special
circuits (monaco, skid pad). `FUN_004fbc10` filters out only the internal `CNFS5.TrackPicture`
pseudo-track. The front-end initializer builds the list (`0x004D36B9`) before it loads the catalog
(`0x004D36BE`), so on the first pass the list line is logged before the catalog line.

### Availability is injected into the directory scan result

The front end decides which circuits are selectable by matching catalog records against a
`GameData/Track/*.crp` scan (`FUN_00471c90`, called once from `FUN_004fb750`). The loader appends
`<track-id>.crp` for every package to that vector using the engine's own vector helpers, so the
stock matching, sorting and filtering logic runs unchanged.

### Location Setup without artwork

Location Setup builds `FEData/TrackArt/<display name>.fsh` and dereferences the
loaded archive without checking for a null result. The USA v3.5 crash at
`0x004EAD14` and its saved path show that the absent file is front-end artwork,
separate from the package's track textures and `.map` file.

At startup, verify the preview splice at `0x004EAD0C` and both branch targets.
A loaded archive continues into the original draw and release block. A null
result finishes the original stack adjustment and resumes the carousel at
its next iteration without drawing. Schema 1 and the editor export stay
compatible with packages that have no front-end artwork.

### Failure isolation and diagnostics

Discovery runs before the front end builds its lists. A package that fails validation is excluded
from both the record append and the scan injection, and is reported with its identifier, reason and
the failing resource or field. Duplicate identities (two packages, or a package and a stock stem)
keep the stock circuit and the first valid package. The loader writes one summary log at startup
and never blocks the game.

### Verification

Every check runs on a copy of the installation, never on the fixture:

- Clean 3.5 and Enhanced 1.3.0 with a fresh and an existing profile.
- One hand-built package, then two independent packages, then one intentionally broken package.
- Stock `nfs5.trk`, locale tables and `GameData/Track` compared byte-for-byte before and after a
  session with packages installed.
- Race start, return to the menu, a restart, and the records screen.

## Provenance

- Anchors and layout facts come from the USA v3.5 executable under test, verified against the
  clean installation and the editor's staged file set.
- The public NFS5 Enhanced sources (GPL-3.0) and the public NFS5 reverse-engineering notes were
  used to cross-check the package loader's hook sites and file-layer behavior.
- The linked renderer is covered by `accelerate-custom-track-rendering`.

## Risks / Trade-offs

- **Engine version coupling** - the anchors are verified for one executable; the loader validates
  the timestamp and image size and disables itself with a log message on any other build.
- **Enhanced composition** - the redirect depends on import-hook chaining. If Enhanced changes its
  hooking strategy, both filters must be re-checked; the loader logs which layer served each
  redirected open.
- **Display-name interception** - names depend on two engine entry points. The loader verifies both
  prologues before patching and degrades to the built-in `Not Found` label with a logged diagnostic
  when a signature does not match; unknown ids always continue into the original implementation.
- **Single-language names** - a redirected id returns one string for every language. Circuit names are
  proper nouns, so this is correct for v1; localized descriptions would need the string-table route
  instead.
- **Directory enumeration** - the engine also enumerates `*.scn` (and `*.crp`) in `GameData/Track`.
  If a packaged circuit needs those enumerations, the virtual file layer must cover
  `FindFirstFileA`/`FindNextFileA` as well; this is verified before the menu acceptance run.
- **Memory ownership** - appending replaces a game-heap block; the old block is retained until
  shutdown, which costs one catalog-sized allocation per session.
- **Catalog identity limits** - 19-character stem and name limits come from the record fields;
  longer names are truncated only if the author accepts it, otherwise the package is rejected.
