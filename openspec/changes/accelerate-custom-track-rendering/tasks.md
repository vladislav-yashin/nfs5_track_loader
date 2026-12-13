# Tasks

## 1. Single ASI

- [x] 1.1 Define the two-lap and visual acceptance procedure in `docs/rendering-acceptance.md`.
- [x] 1.2 Link the package renderer into the x86 loader, document its provenance and verify one initialization entry point with no companion renderer dependency.
- [x] 1.3 Verify package selection, native opt-out and HD texture handling with the combined build and staged fixtures.
- [x] 1.4 Verify the deployed ASI matches the release build and the separate prototype is inactive.

The 2026-12-13 [build checks](../../../docs/release-notes.md) cover staged
startup, the reference FSH and D3D11 readbacks. Live races remain open.

## 2. In-game acceptance

- [ ] 2.1 Verify HD race start, material transparency, sky, depth, fog and main and mirror image alignment in cockpit and bumper views, including transitions to native drawing.
- [ ] 2.2 Verify two packages, opt-out, a stock race and a return to the first package in one session with an existing profile. Check fallback on an unsupported driver.
- [ ] 2.3 Record the matched baseline and accelerated two-lap runs, the 60 mean FPS gate, rear-view orientation and P1-P6 results from the acceptance procedure.
