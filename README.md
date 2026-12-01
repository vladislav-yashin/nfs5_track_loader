# NFS5 Track Loader

An ASI plugin for installing additional tracks in Need for Speed: Porsche Unleashed with NFS5
Enhanced. The Porsche Track Editor distribution profile packages circuits for this loader.

## Status

- Package contract (schema 1), discovery and validation are implemented and checked by a headless
  command.
- The 32-bit ASI skeleton loads through Ultimate ASI Loader, verifies the executable, discovers
  packages and writes a startup log.
- Catalog, string-table and file-layer hooks are not implemented yet, so a package is discovered but
  not yet listed or playable.

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/core` | Package contract, discovery, validation, virtual file mapping. |
| `crates/cli` | `nfs5tracks` command line checker. |
| `crates/asi` | 32-bit `cdylib` with `InitializeASI`, executable guard, config and log. |
| `crates/asi-smoke` | 32-bit harness that loads the ASI and calls the export. |
| `docs/package-contract.md` | Manifest fields, limits, finding codes, install layout. |
| `examples/CustomTracks` | Example package layout (placeholder resources, not playable). |
| `openspec/` | Change proposals, designs and delta specs. |

## Checking a package

```text
cargo run -p nfs5-custom-tracks-cli -- check <game>/CustomTracks
cargo run -p nfs5-custom-tracks-cli -- check <game>/CustomTracks --game <game>
cargo run -p nfs5-custom-tracks-cli -- check <game>/CustomTracks --json
cargo test
```

`--game` compares package identities with the installation's `FEData/Data/nfs5.trk`. The checker only
reads files; it never writes to an installation.

## Building the ASI

```powershell
.\build.ps1
```

The script needs a 32-bit MinGW-w64 `bin` directory on `PATH` (the GNU host toolchain and the 32-bit
target both use it). It runs formatting, Clippy, the workspace tests, builds the
`i686-pc-windows-gnu` release, checks that the image is 32-bit and exports `InitializeASI`, then
loads the result in a 32-bit process and verifies the discovery log. It never starts the game.

Output: `dist/nfs5_custom_tracks.asi`.

## Runtime files

Both live next to `Porsche.exe` and are optional:

- `nfs5_custom_tracks.ini` — `Enabled` (`1`/`0`), `LogLevel` (`0` trace, `1` info, `2` warnings,
  `3` errors, `4` silent) and `InjectCatalogue` (`1`/`0`, the catalogue and circuit-list injection).
- `nfs5_custom_tracks.log` — one file per session: executable check, catalogue, every installed
  package, the installed file layer and, at `LogLevel = 0`, every track resource the engine asks for.

### File layer

The loader patches three imports of `Porsche.exe` and never rewrites game code:

| Import | Effect |
| --- | --- |
| `CreateFileA` | `GameData\Track\<stem>.<ext>` of an installed package is served from `CustomTracks\<id>\`. Every other request is passed through unchanged. |
| `FindFirstFileA` / `FindNextFileA` / `FindClose` | The engine's `GameData\Track\*.crp` scan also lists the packaged circuits, after the installation's own entries. |

Requests outside `GameData\Track`, absolute paths outside the game root and network shares are never
redirected. A missing package file falls back to the installation path.

### Catalogue and circuit list

Two `call rel32` sites are redirected, both checked against the verified build before writing:

| Site | Effect |
| --- | --- |
| after `FUN_004fae20` | one catalogue record per package is appended to the installation table, so lookups by numeric id resolve |
| before `FUN_004fbc10` | the same records are appended to the filtered circuit vector, so the package appears beside the built-in circuits |

Records use the game's allocators and the game's own vector insert, so the engine frees them the way
it frees its own. `SaveData\nfs5.trk` is never redirected or rewritten by the loader. Set
`InjectCatalogue = 0` to keep the file layer but leave the catalogue untouched.

The loader validates the executable against the verified USA v3.5 build (timestamp `0x393C2E8F`,
image size `0x002E3000`) and disables itself on any other build instead of patching unknown code.

## Proposed changes

- [Load custom track packages](openspec/changes/load-custom-track-packages/proposal.md)
- [Persist custom-track records](openspec/changes/persist-custom-track-records/proposal.md)
- [Accelerate custom-track rendering](openspec/changes/accelerate-custom-track-rendering/proposal.md)

See [AGENTS.md](AGENTS.md) for workflow and independent implementation rules.
