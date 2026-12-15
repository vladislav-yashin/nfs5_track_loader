## 1. Candidate

- [x] Record main/mirror passes separately without swapping the live pipeline state.
- [x] Preserve game state, native fallback and immediate-only timing queries.
- [x] Verify layered pixels, native depth and view isolation on D3D11 WARP.
- [x] Build and smoke-test the x86 release ASI.

## 2. Live acceptance

- [x] Record the owner's report that the FPS overlay returns on Nord Eifel with the command-list candidate.
- [ ] Check the menu and a stock race in the same process with the command-list candidate.
- [ ] Confirm main and mirror are accelerated; compare frame pacing and quality.

2026-12-16 live A/B: the owner reported that the first candidate (8045953F) still lost RTSS and switching only the mirror did not bring it back. With 7FAEA604 (945ccb8) installed, the owner reported the counter returned and the track ran normally. The 2560x1440 run loaded Nord Eifel, whose manifest enables acceleration; global AccelerateRendering=1, no render diagnostics. The ordinary log shows the integrated renderer armed but does not prove each main/mirror submission executed the accelerated path or measure frametime. WARP and hardware fixtures separately verified state, pixels and depth at 1x and 4x MSAA.
