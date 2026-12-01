# Custom track package contract (schema 1)

A package is one directory with `manifest.json` and the circuit's resource files. The loader mounts
it at runtime; the installation is never edited.

```
CustomTracks/
  brands_hatch_indy/
    manifest.json
    brands_hatch_indy.crp
    brands_hatch_indy.fsh
    brands_hatch_indy.edg
    brands_hatch_indy.env
    brands_hatch_indy.map
    brands_hatch_indy_fstart.scn
    brands_hatch_indy_bstart.scn
    brands_hatch_indy0.lsp
    brands_hatch_indy1.lsp
    brands_hatch_indy_cameras.scn   (optional)
    brands_hatch_indy_audio.scn     (optional, derived)
```

`CustomTracks` is relative to the game root, next to `Porsche.exe`.

## Stable identity

`id` is the identity of the circuit and the resource stem the engine sees. It must match
`[A-Za-z0-9_-]+`, be at most **19 characters**, and not collide with a built-in circuit or with
another installed package. Renaming the circuit is free: `name` may change, `id` must stay.

`name` is shown in the circuit list. It is stored in the same 20-byte catalog field as the stem, so
it is limited to **19 printable ASCII characters** and must not start or end with whitespace.

## Manifest

```json
{
  "schema": 1,
  "id": "brands_hatch_indy",
  "name": "Brands Hatch Indy",
  "version": "1.0.0",
  "author": "circuit author",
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

| Field | Required | Limit | Meaning |
| --- | --- | --- | --- |
| `schema` | yes | `1` | Contract version. Any other value is rejected. |
| `id` | yes | 19 chars | Stable identity and resource stem. |
| `name` | yes | 19 chars | Circuit name in the list. |
| `version` | no | 32 chars | Informational package version. |
| `author` | no | 64 chars | Informational author. |
| `resources` | yes | - | Declared resource files. |

| Resource | Required | Extension | Notes |
| --- | --- | --- | --- |
| `geometry` | yes | `.crp` | Circuit geometry. |
| `textures` | yes | `.fsh` | Track texture archive. |
| `edges` | yes | `.edg` | Collision edges. |
| `environment` | yes | `.env` | Environment settings. |
| `map` | yes | `.map` | Top-view map. |
| `start_forward` | yes | `.scn` | Start scene for the forward direction. |
| `start_backward` | yes | `.scn` | Start scene for the backward direction. |
| `racing_line_forward` | yes | `.lsp` | Racing line for the forward direction, `<id>0.lsp`. |
| `racing_line_backward` | yes | `.lsp` | Racing line for the backward direction, `<id>1.lsp`. |
| `cameras` | no | `.scn` | Camera scene, when the circuit ships one. |

Both racing lines are required. The engine loads `GameData\Track\racer\work\<id>0.lsp` for the
forward direction and `<id>1.lsp` for the backward direction before it starts a race. When the file
is absent it prints `FILE_loadpack - unable to unpack file` at race start and continues with a
zero-filled line, so the race only begins after the dialog is dismissed. The loader serves the two
declared files from the package directory instead of the installation copy. Known edge: a package
`id` that is a stock stem plus a digit (for example `coastal0`) makes its racing line shadow the
stock circuit's derived line when that stock track is raced, so authors must not choose such ids;
the loader accepts them today.

Every resource value is a **single file name**: no directories, no `..`, no drive letters, no
absolute paths, no control characters, no reserved Windows device names. The file must exist in the
package directory; the lookup is case-insensitive.

Files that start with the package `id` followed by `.` or `_` are served even when the manifest does
not list them, so `<id>_audio.scn` and similar extras work without a schema change; `<id><0|1>.lsp`
is accepted on the same basis because the engine derives the racing-line names without a separator.
Everything else in the directory is ignored.

Unknown manifest fields are rejected, not ignored, so a typo can never silently drop a resource.

## Directions and mirroring

The engine owns direction and mirroring, so a package has no race modes. Both start scenes are
required because either direction must be launchable. The mirrored variant uses the same resources;
no extra data is needed.

## Validation findings

`nfs5tracks check` prints one line per package and a stable finding code per problem. Codes are part
of the contract and are not reworded casually:

| Code | Severity | Meaning |
| --- | --- | --- |
| `manifest_missing` | error | `manifest.json` is absent. |
| `manifest_unreadable` | error | The manifest is not a readable regular file. |
| `manifest_invalid_json` | error | Malformed JSON, a missing field or an unknown field. |
| `unsupported_schema` | error | `schema` is not `1`. |
| `invalid_id` | error | The identity breaks the character or length rules. |
| `invalid_name` | error | The display name breaks the character or length rules. |
| `invalid_version` | error | The version string breaks the length or character rules. |
| `invalid_author` | error | The author string breaks the length or character rules. |
| `invalid_resource_reference` | error | A reference is not a plain file name or has the wrong extension. |
| `missing_resource` | error | A declared file is absent from the package. |
| `package_unreadable` | error | The package directory cannot be listed. |
| `duplicate_package_id` | error | Another package already uses the identity. |
| `stock_id_conflict` | error | A built-in circuit already uses the identity. |
| `duplicate_display_name` | warning | A built-in circuit uses the same display name. |
| `catalogue_unreadable` | error | The installation catalog cannot be read. |
| `catalogue_invalid` | error | The catalog size is not a whole number of records. |

A rejected package never affects a valid sibling, and every problem in one package is reported in the
same run.

## Checking a package

```text
nfs5tracks check <game>/CustomTracks --game <game>
nfs5tracks check <game>/CustomTracks --json
nfs5tracks list  <game>/CustomTracks
```

`--game` adds the identity comparison against `FEData/Data/nfs5.trk` (case-insensitive directory
lookup). Without it the package is checked on its own. Exit codes: `0` success, `1` a package was
rejected, `2` usage or catalog problem.

A tracked example lives in `examples/CustomTracks/brands_hatch_indy`; its resource files are
placeholders and the example is not playable.

## Coordination with the track editor

`nfspu_track_editor` exports this layout unchanged: the staged resource set already uses the same
names. The editor must emit `manifest.json` with the same field names and enforce the same id and
name limits; the loader rejects anything else at install time.
