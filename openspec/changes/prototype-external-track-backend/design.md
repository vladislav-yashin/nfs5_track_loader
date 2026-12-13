## Context

The earlier validated renderer is the provenance for the track dispatch,
Rust rendering, and compositing. The new proof uses local assets and
requires explicit opt-in. The later single-ASI integration is tracked separately in `accelerate-custom-track-rendering`.

## Decisions

- Keep the regular DX11 engine path. Authenticate the stock driver version
  and verify runtime entries before using its context and native flush.
- Composite into the stock colour and depth targets through an isolated D3D11
  context state. Restore the game's state rather than relying on private
  dirty flags from the modified driver.
- Match the WA16 digest to the selected CRP and verify the live mapping
  before taking over a draw. Unsupported layouts and incomplete sidecars
  stay native. Derive descriptor membership from the validated sidecar.
- Check the projected direction of world up for each mirror camera before
  culling or compositing. Discard early-pass evidence on an inverted view
  and require consecutive native camera witnesses to admit early rendering
  again.
- Respect the game's current and applied view revisions before using the
  early mirror pose or its culling frustum. If the revisions differ, recheck
  after native draws while the same view and clip remain active. Actual
  native vertex evidence is still available for the witnessed path.
- Use the committed main view matrix before submitting the full-screen
  track. When native draws finish committing the view, exclude their
  descriptors from the accelerated selection and composite it at the
  original full-screen projection. Keep the native pass if the view
  cannot be verified.
- Record native mirror draws in a bitmap sized to the validated CRP. A long
  native prefix can still hand off to the GPU after the camera passes the
  existing checks, and each previously drawn descriptor is excluded from
  the GPU selection.
- Keep the original standalone prototype and test artifacts in a private staging
  area. The existing renderer DLL is a local fixture, not a distributable.
- The loader owns package preference and selects the CRP and FSH together
  as one snapshot after a successful package geometry open. Opening stock
  geometry or a package that opts out clears the snapshot. The backend still verifies the
  mapped geometry and live destination before taking over a draw.
- The game build prepares the active package directly from its CRP and FSH.
  It uses a bounded parser for verified static circuit primitives and uploads
  a package-scoped D3D11 scene with its own textures and buffers. It still
  uses the camera, clip, target and native-prefix guards. Unrecognized layouts
  remain native.
- CPU preparation runs off the render thread. GPU resource creation can run
  on the same worker if the driver device supports multi-threaded use.
  Switching packages immediately disables the old draw path. A result can
  install only if its package and device are still selected.
- A mapping change clears camera and descriptor evidence before reuse. No
  generated sidecar or package-specific INI entries are required by the game
  build. The previous renderer is retained as a separate smoke-test reference.
- The game rejects rectangular textures before drawing a frame. When the
  backend is armed and the package permits acceleration, the loader can
  serve a temporary square-texture view of an HD BGRA archive. It preserves
  names, normalized UVs and alpha. The backend still opens the original
  package FSH and uploads only referenced textures, one entry at a time.
  The engine also allocates native textures from a shared pool. The converted
  FSH has a separate aggregate budget, reserving room for other game textures
  and allocator overhead.
