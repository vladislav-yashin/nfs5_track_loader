# NFS5 Track Loader v0.1.0-beta.2

## Changes since beta.1

- Enable DX11 acceleration by default for eligible packages. The integrated renderer supports HD textures, rear views and layered transparency.
- Request the 48 MiB arena by default for large tracks such as Nord Eifel. Both settings respect explicit overrides in existing TOML files.

## Upgrading

Close the game and replace `nfs5_track_loader.asi`. If you kept the beta.1 TOML file, set `expanded_track_arena = true` under `[loader]` and `accelerate_rendering = true` under `[renderer]` to use the new defaults. You can also remove those two keys. See README.txt for installation details.

## Beta limitations

Only the verified USA PC v3.5 executable is supported. Acceleration requires the supported original DX11 driver and an eligible package. A complete multi-track gameplay pass on this release candidate and a two-lap performance comparison are still pending.
