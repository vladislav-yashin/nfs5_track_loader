## Context

The integrated renderer previously assumed a 128 MiB source, three streams per
primitive and a single Opaque method. FullAmbient instead uses two streams,
with a different index table and no diffuse colour stream.

## Goals / Non-Goals

Serve validated static circuits without rewriting user files. Keep driver
identity, mapping, camera and fallback checks. Do not generalize to animated,
multi-pass or arbitrarily lit materials.

## Decisions

- Resolve stream slots from sorted distinct RMth keys, not a track name or a
  fixed descriptor offset. Validate each stream window, kind and index. Keep
  unverified layouts on the native path rather than guessing their meaning.
- Separate FullAmbient cutouts from ordinary texture-alpha handling. Preserve
  UV seams, winding and per-primitive descriptor identity across u16 batches.
- Bound both inputs and derived geometry. Minimize transient data retained for
  mapping verification in the 32-bit process.
- Match the native gather chain to the resolved material. Only the diffuse
  layer differs; camera, TL, white colour and distinct-draw witnesses remain
  mandatory before early mirror submission.
- After successful GPU composition, allow a Win32 integer-only skip of
  first-pass descriptors already present in the immutable membership bitmap.
  Require the render thread, outer queue, exact method, aligned CRP bounds
  and membership. Disarm before nested queues and before invoking the end
  observer. All other calls retain the original state-preserving dispatch.

## Risks / Trade-offs

GPU and address-space constraints may still force native fallback. Offline
preparation and offscreen drawing do not verify actual camera acceptance or
gameplay. Check both views, course switching and stock fallback in staging.

## Verification

`build.ps1` runs the mixed-stream and x86 queue regressions. The latter
compares register, stack, flag and FP/SIMD state on both routes, checks the
unarmed, nested, nonmember and native paths, and reports a synthetic timing.
This timing is not a game frame rate.

The offline DX11 exercise used one device, with and without 4x MSAA. It
rendered a known Opaque course, switched to the large mixed course, switched
back and finally requested native fallback. Both the original and losslessly
repacked mixed course produced identical main and mirror pixel hashes at each
sample count. A private copy-on-write mutation of the last CRP byte was
rejected. A separate overlapping-triangle fixture showed that alpha 10 did
not occlude the farther surface, alpha 11 did, and an Opaque mesh using the
same texture retained its previous treatment.

### Scoped Enhanced gameplay evidence

On an existing profile, loading the mixed-method test circuit and then the
Opaque Brands Hatch reference in one process produced GPU composites on
both circuits and 5,467 successful mirror submissions, with no crash in
that run. The mixed test circuit used corrected local bounds for this
transition. Two earlier transitions failed during allocation in the
game's native track loader; a clean transition does not establish a fix
for that allocator failure. The diagnostic arena expansion is excluded.

On the same ASI, the later spatially packed mixed circuit reached 3,502
successful GPU mirror submissions, and the player reported noticeably
better driving smoothness. The mean of the per-window median intervals
was 9.76 ms versus 34.84 ms in a different run of the bounds-only package.
These are render-request intervals from unmatched driving windows, not
a measured FPS comparison or a full gameplay acceptance matrix.

Keep live validation open until the remaining camera, repeat-switch and
native-fallback checks have been completed with the release candidate.

### Integrated Enhanced acceptance

The integrated build ran Nord Eifel and then Brands Hatch in one game
session. The Nord trace on 2026-12-15 confirms main and mirror GPU
submissions, and the driver reported good performance. On 2026-12-15 the
driver also confirmed an earlier successful check of the native renderer
with acceleration disabled. That report does not measure
the cost of fallback or identify the exact disabled-run build.
