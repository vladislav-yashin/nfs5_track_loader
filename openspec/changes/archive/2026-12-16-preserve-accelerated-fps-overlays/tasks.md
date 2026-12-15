## 1. Candidate

- [x] Record main/mirror passes separately without swapping the live pipeline state.
- [x] Preserve game state, native fallback and immediate-only timing queries.
- [x] Verify layered pixels, native depth and view isolation on D3D11 WARP.
- [x] Build and smoke-test the x86 release ASI.

## 2. Live acceptance

- [x] Record the owner's report that the FPS overlay returns on Nord Eifel with the command-list candidate.
- [x] Acceptance: owner accepted the recovered FPS overlay on Nord Eifel without requiring a separate same-process menu and stock-race replay.
- [x] Acceptance: owner reported normal gameplay and accepted the build. Acceleration remained enabled; no instrumented per-pass GPU or frame pacing claim is made.

2026-12-16 live A/B: the owner reported that the first candidate (8045953F) still lost RTSS and switching only the mirror did not bring it back. With 7FAEA604 (945ccb8) installed, the owner reported the counter returned and the track ran normally. The 2560x1440 run loaded Nord Eifel, whose manifest enables acceleration; global AccelerateRendering=1, no render diagnostics. The ordinary log shows the integrated renderer armed but does not prove each main/mirror submission executed the accelerated path or measure frametime. WARP and hardware fixtures separately verified state, pixels and depth at 1x and 4x MSAA.

Release acceptance on 2026-12-16: the owner asked to archive and merge the specific tested command-list build after confirming RTSS and normal gameplay. Separate menu/stock replay, instrumented per-pass hardware coverage and in-game frametime comparison were not established and are not represented as measured passes. The failing replay-only candidate is not included.
