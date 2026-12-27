# NFS5 Track Loader v0.1.0-beta.1

- Install multiple schema 1 track packages under `CustomTracks`. The loader supports circuit and sprint selection, package names, optional skies and separate records by profile and race variant.
- Preserve existing catalogue entries when a package is already registered. A new track can add its first saved entry.
- Enable DX11 acceleration by default for eligible packages. The integrated renderer supports HD textures, rear views and layered transparency.
- Request the 48 MiB arena by default for large tracks such as Nord Eifel. Both settings respect explicit overrides in existing TOML files.

## Upgrading

Remove the previous `nfs5_custom_tracks.asi` and standalone `nfs5_external_track.asi` from the plugin directory before starting the game. Migrate INI settings manually to TOML. See README.txt for details.

## Beta limitations

Only the verified USA PC v3.5 executable is supported. Acceleration requires the supported original DX11 driver and an eligible package. A complete multi-track gameplay pass on this release candidate and a two-lap performance comparison are still pending.
