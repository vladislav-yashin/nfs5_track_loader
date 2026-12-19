## Why

Bilinear and anisotropic taps across a non-repeating edge can pull the
opposite, opaque end of a decal into grass as its mip level changes. The
accelerated renderer currently wraps both axes for every material. Existing
packages may have inherited or uninitialised addressing words, so changing
their interpretation unconditionally would alter old tracks.

## What Changes

- Allow an author to opt a final geometry file into independent material U
  and V addressing through a small, versioned, digest-bound marker.
- Keep unmarked packages and unknown addressing modes on repeat/repeat.
- Exercise shared textures, both views, and filtered cutouts without changing
  the mesh, image archive, base acceleration requirements or manifest.

## Impact

- Affected specs: custom-track-rendering.
- Affected code: package preparation, material interpretation and accelerated
  sampling. Existing packages require no changes.
