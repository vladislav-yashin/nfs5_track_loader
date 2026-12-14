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
    brands_hatch_indy_sky.fsh       (optional sky group)
    brands_hatch_indy_sky.bin       (optional sky group)
    brands_hatch_indy_sky.txt       (optional sky group)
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
  "track_type": "circuit",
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
    "racing_line_backward": "brands_hatch_indy1.lsp",
    "sky_textures": "brands_hatch_indy_sky.fsh",
    "sky_geometry": "brands_hatch_indy_sky.bin",
    "sky_config": "brands_hatch_indy_sky.txt"
  }
}
```

| Field | Required | Limit | Meaning |
| --- | --- | --- | --- |
| `schema` | yes | `1` | Contract version. Any other value is rejected. |
| `id` | yes | 19 chars | Stable identity and resource stem. |
| `name` | yes | 19 chars | Circuit name in the list. |
| `track_type` | no | `circuit` or `sprint` | Race format. Defaults to `sprint` when omitted. |
| `accelerate_rendering` | no | JSON boolean | Defaults to `true`. Set `false` to use native rendering for this package. Older loaders may reject this field. |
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
| `sky_textures` | no | `.fsh` | Sky texture archive, served as `Sky\<id>.fsh`. |
| `sky_geometry` | no | `.bin` | Sky geometry, served as `Sky\<id>.bin`. |
| `sky_config` | no | `.txt` | Sky layer configuration, served as `Sky\<id>.txt`. |

Both racing lines are required. The engine loads `GameData\Track\racer\work\<id>0.lsp` for the
forward direction and `<id>1.lsp` for the backward direction before it starts a race. When the file
is absent it prints `FILE_loadpack - unable to unpack file` at race start and continues with a
zero-filled line, so the race only begins after the dialog is dismissed. The loader serves the two
declared files from the package directory instead of the installation copy. Known edge: a package
`id` that is a stock stem plus a digit (for example `coastal0`) makes its racing line shadow the
stock circuit's derived line when that stock track is raced, so authors must not choose such ids;
the loader accepts them today.

The sky files are a second optional group. At race start the engine reads
`GameData\Track\Sky\<id>.fsh`, `<id>.bin` and `<id>.txt` beside the circuit and falls back to its own
`default.*` sky when a file is absent; the sky is not stored inside the `.crp`. The three members are
**all or none**: declaring one or two of them rejects the package with an `incomplete_sky_group`
finding that names the missing field, because a partial set would render a half-built sky. A package
that declares none is valid and renders the engine's default sky. The files are served by role, not by
name: `Sky\<id>.fsh` uses the declared `sky_textures` file whatever it is called (the editor stages
`<id>_sky.fsh`, `<id>_sky.bin`, `<id>_sky.txt`), and a stock sky such as `Sky\alps.fsh` is never
redirected.

Every resource value is a **single file name**: no directories, no `..`, no drive letters, no
absolute paths, no control characters, no reserved Windows device names. The file must exist in the
package directory; the lookup is case-insensitive.

Files that start with the package `id` followed by `.` or `_` are served even when the manifest does
not list them, so `<id>_audio.scn` and similar extras work without a schema change; `<id><0|1>.lsp`
is accepted on the same basis because the engine derives the racing-line names without a separator.
Everything else in the directory is ignored.

Unknown manifest fields are rejected, not ignored, so a typo can never silently drop a resource.

## Optional accelerated texture addressing

Schema 1 packages normally repeat U and V in the accelerated renderer. This
remains true for legacy packages even when their material templates contain
zeroes. To use intentional per-material addressing:

1. Set each exported material's U and V address explicitly. For example, a
   strip using glTF `wrapS=33071` (clamp) and `wrapT=10497` (repeat) maps to
   `[0,1]`. Do not infer this setting from a file name or UV range. Audit
   every referenced material, including inherited templates, before opting in.
2. Write unsigned little-endian 32-bit U and V values at offsets 68 and 72
   from the start of each supported single-texture `mt` payload. `0` selects
   clamp-to-edge and `1` selects repeat. This works independently for Opaque
   and FullAmbient materials sharing an image. An unknown value causes
   **both axes of that material** to repeat. There is no mirror mode in v1.
3. Only after producing the **final uncompressed CRP bytes**, put a marker
   next to the geometry. Its name is `resources.geometry` with the literal
   suffix `.samplers` appended, not substituted (e.g. `example.crp.samplers`).
   The marker is exactly 85 ASCII bytes, no BOM or CR: `NFS5-CRP-SAMPLERS-1 `
   (including one trailing space), 64 lowercase SHA-256 hex digits of the
   geometry bytes, then one LF byte. The hash checks freshness, not authorship.
   A clean staging directory can use this helper (no overwrite):

   ```powershell
   .\tools\write-sampler-marker.ps1 -Geometry .\CustomTracks\example\example.crp
   ```

   An in-memory exporter uses the equivalent bytes:

   ```python
   marker = b"NFS5-CRP-SAMPLERS-1 " + hashlib.sha256(final_crp).hexdigest().encode("ascii") + b"\n"
   ```

4. Include the marker **only when explicitly enabled** in both the ZIP and
   the staged package, beside the exact geometry above. Do not add a manifest
   field. Verify the decompressed bytes, stage a complete new directory and
   replace it as a unit. Omitting the optional marker in an update must not
   leave a previous marker behind. Recompute it after any geometry change.

The single optional file is checked at package preparation, not per draw.
Absent, inaccessible, reparse-point, stale, malformed, oversized or unknown
version markers leave both axes on repeat. Earlier loaders ignore the extra
file. This option neither enables acceleration nor changes the native renderer,
collision, UVs, draw selection, filtering quality or the FSH archive.

## Optional accelerated baked vertex lighting

For an accelerated package with baked static lighting, write the lighting into
the CRP's native `df` vertex-colour stream, not a separate texture or geometry
pass. The accelerated path supports opaque RGB vertex colours (alpha must be
255); primitives without a diffuse stream retain neutral white modulation.
Vertex lighting modulates the texture RGB without changing texture alpha,
material transparency, collision or native resource loading.

Place an optional `<geometry filename>.diffuse` sibling next to the geometry
(e.g. `example.crp.diffuse`). Its bytes are the ASCII prefix
`NFS5-CRP-DIFFUSE-1 ` (with one trailing space), followed by the 64 lowercase
hexadecimal SHA-256 digits of the final CRP bytes and a single LF. Do not
include a BOM, CR or manifest field. Compute both sibling markers again after
any change to the CRP; the sampler and diffuse options are independent.

```python
marker = b"NFS5-CRP-DIFFUSE-1 " + hashlib.sha256(final_crp).hexdigest().encode("ascii") + b"\n"
```

A missing, invalid or mismatched marker does not opt into baked RGB in the
accelerated renderer. Geometry that requires baked RGB then retains the
existing native fallback rather than silently dropping the vertex colours.
Earlier loaders can ignore the optional file. Verify the package as a unit
before publishing; the marker does not authenticate the author.

## Directions and mirroring

The engine owns direction and mirroring. Both start scenes are required because either direction
must be launchable. The mirrored variant uses the same resources.

`track_type` selects the game's race format. `circuit` enables the native lap controls in race
modes that support them. `sprint` uses the native single-lap format. The loader applies the declared
type when the package is listed and when it is loaded with an existing profile. It preserves saved
results. An earlier loader that rejects unknown manifest fields requires an update for packages
that include `track_type`.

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
| `incomplete_sky_group` | error | Only some of `sky_textures`, `sky_geometry` and `sky_config` are declared. |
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
