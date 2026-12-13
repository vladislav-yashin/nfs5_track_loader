# Tasks

## 1. Single ASI

- [x] 1.1 Define the two-lap and visual acceptance procedure in `docs/rendering-acceptance.md`.
- [x] 1.2 Link the package renderer into the x86 loader, document its provenance and verify one initialization entry point with no companion renderer dependency.
- [x] 1.3 Verify package selection, native opt-out and HD texture handling with the combined build and staged fixtures.
- [x] 1.4 Verify the deployed ASI matches the release build and the separate prototype is inactive.

The 2026-12-13 [build checks](../../../docs/release-notes.md) cover staged
startup, the reference FSH and D3D11 readbacks.

## 2. In-game acceptance

- [x] 2.1 Start an HD race with the single ASI and confirm accelerated draws in both views using the player's report and the matching session logs.
  - On 2026-12-13 the player reported a successful run with build `2acfd63`. Enhanced loaded the original DX11 driver. The loader registered three packages and prepared the 8,507,540-byte native texture view for Brands Hatch Indy.
  - The renderer verified the package mapping and composited the main view. The last logged counters showed 18,460 main frames and 8,415 GPU mirror passes for 8,415 submissions. These counters do not measure two-lap FPS or certify camera alignment.
- [x] 2.2 Verify two packages, opt-out, a stock race and a return to the first package in one session with an existing profile. Check fallback on an unsupported driver.
  - The player signed off on the manual checks on 2026-12-13 after repeated gameplay. The D3D11 harness independently covered package switches and opt-out. The retained single-ASI race log covers one HD circuit.
- [ ] 2.3 Document the matched baseline and accelerated two-lap measurements, the 60 mean FPS gate and P1-P6 results from the acceptance procedure.
  - Manual gameplay and visual checks were accepted. No matched lap timings were provided. The per-resource in-game trace for P5 and file hashes for P4 are separate from visual acceptance.
- [x] 2.4 During the visual checks for P2 and P3, verify transparency, sky, depth, fog, mirror orientation and alignment of both views in cockpit and bumper cameras, including transitions to native drawing.
  - Accepted by the player on 2026-12-13. No new visual run was requested.
