# Integrated package renderer

The native sources in `crates/asi/native` were adapted on 2026-12-13 from
the owner's local two-ASI prototype documented in
[`prototype-external-track-backend`](../openspec/changes/archive/2026-12-13-prototype-external-track-backend/design.md).
The prototype reused the earlier Open Unleashed rendering experiment.
The owner approved integrating this code into the loader.

- The queue callbacks, assembly entry points, camera validation and world types
  come from the prototype's static-sector and DX11 driver sources. The corresponding
  [GPL v3 text](../crates/asi/native/LICENSE) is retained.
- The package parser, DX11 submission, shaders and timing code come from the
  prototype's renderer bridge. Its [upstream GPL v3 text](../crates/asi/native/LICENSE.renderer)
  is retained alongside the sources.
- The integration replaces the standalone module entry point, module lookup,
  sidecar configuration and separate texture handshake with the loader's
  startup guard, package selection and renderer activation state. The original
  DX11 driver remains installed. The build uses C++20 with 32-bit MinGW-w64
  and links the compiler and POSIX thread runtimes statically.

The repository does not include game binaries, recorded geometry, a generated
track catalogue or the earlier renderer DLL. The supported game and driver
are checked at runtime. The package supplies its own CRP and FSH.
