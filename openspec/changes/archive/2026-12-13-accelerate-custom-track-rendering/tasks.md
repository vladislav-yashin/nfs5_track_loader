# Tasks

## 1. Single ASI

- [x] 1.1 Document gameplay acceptance, visual checks and the optional two-lap benchmark in `docs/rendering-acceptance.md`.
- [x] 1.2 Link the package renderer into the x86 loader, document its provenance and verify one initialization entry point with no companion renderer dependency.
- [x] 1.3 Verify package selection, native opt-out and HD texture handling with the combined build and staged fixtures.
- [x] 1.4 Verify the deployed ASI matches the release build and the separate prototype is inactive.

The 2026-12-13 [build checks](../../../../docs/release-notes.md) cover staged
startup, the reference FSH and D3D11 readbacks.

## 2. In-game acceptance

- [x] 2.1 Start an HD race with the single ASI and confirm accelerated draws in both views using the player's report and the matching session logs.
  - On 2026-12-13 the player reported a successful run with build `2acfd63`. Enhanced loaded the original DX11 driver. The loader registered three packages and prepared the 8,507,540-byte native texture view for Brands Hatch Indy.
  - The renderer verified the package mapping and composited the main view. The last logged counters showed 18,460 main frames and 8,415 GPU mirror passes for 8,415 submissions. These counters do not measure two-lap FPS or certify camera alignment.
- [x] 2.2 Verify two packages, opt-out, a stock race and a return to the first package in one session with an existing profile. Check fallback on an unsupported driver.
  - The player signed off on the manual checks on 2026-12-13 after repeated gameplay. The D3D11 harness independently covered package switches and opt-out. The retained single-ASI race log covers one HD circuit.
- [x] 2.3 Record the player's assessment of frame rate during an accelerated race and confirm that the renderer was active.
  - On 2026-12-13 the player reported satisfactory FPS after driving Brands Hatch Indy with the installed single ASI (`2acfd63`). The session log showed main-view compositing and 4,361 GPU mirror passes for 4,361 submissions. The player accepted performance without a comparison run. No numerical FPS result was recorded.
  - P2, P3 and P6 have player sign-off. For P4, all 448 hashes matched across two staged menu launches (loader task 5.3). The 13-role x86 routing test covers package reads for P5. The optional benchmark matrix was not run.
- [x] 2.4 During the visual checks for P2 and P3, verify transparency, sky, depth, fog, mirror orientation and alignment of both views in cockpit and bumper cameras, including transitions to native drawing.
  - Accepted by the player on 2026-12-13. No new visual run was requested.
