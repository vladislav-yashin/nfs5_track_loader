## Context

A repeated coordinate at a transparent boundary can acquire coverage from
the other side once filtering reaches nonempty mip texels. Legacy packages
lack a declaration that both addressing words are intentional. Existing
schema 1 loaders reject new manifest fields.

## Decisions

- A package may include a fixed-size marker alongside the declared geometry;
  derive its path by appending a literal suffix, never from marker contents.
  Validate its exact version and SHA-256 against the bytes already verified
  by the loader. Do not follow a marker reparse point. This is a freshness
  check, not authentication. No marker is needed to accelerate.
- Decode the editor's two little-endian 32-bit words only when opted in.
  A nonbinary value invalidates the pair, not the mesh or package.
- Keep sampler choice on the material, not on the shared image. Allocate
  at most four sampler states during preparation and bind only on changes
  across submitted batches, including layered passes. Preserve current
  shaders, anisotropy, mip levels, draw order and selection.
- Alternatives rejected: clamping all coordinates breaks longitudinal
  tiling; alpha edits degrade the intended road edge; matching names or
  coordinates cannot distinguish intentional repeats.

## Verification

Synthetic marker, parser and D3D11 fixtures cover malformed input, old
packages, mixed axes and a shared texture. Authorised offline views cover
near/far asphalt and grass, comparing identical geometry and texture data.
The player retains final acceptance of motion and live frame rate.

### Enhanced driving acceptance

On 2026-12-14 the driver confirmed the distance-dependent roadside seam was
gone on the staged addressing build. The combined Nord Eifel package retained
the same opt-in marker and still showed no seam or white edge in the later
live drive. With the marker present and the integrated loader, the 2026-12-15
run recorded both primary and verified rear-view mirror submissions. The
driver reported good performance; the queue log had a median of window
medians of 6.62 ms. This is a render-request interval, not displayed FPS
or a sampler on/off benchmark.
