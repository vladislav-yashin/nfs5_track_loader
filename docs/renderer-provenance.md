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

## Mixed static circuits

The stream and material checks were cross-checked against the authorized
Open Unleashed reference (revision `8ebe421850ded7ba5874f5d66545d95dc4f990c8`):

- `crates/nfs-formats/src/crp.rs`, `RenderMethod::resolve` and `built_ops`:
  deduplicate **all** RMth keys to resolve slots, but use the material's mask
  when checking the active operation chain.
- `crates/nfs-assets/src/track.rs`, `render_states`: the supported single-pass
  FullAmbient state uses source alpha and inverse source alpha. The native
  full-ambient layer supplies white instead of a per-corner diffuse stream
  (`crates/nfs-renderer/src/shader.wgsl`, LayerFullAmbient).
- `crates/nfs-renderer/src/lib.rs`, race draw state: use `GREATER 10` on
  8-bit alpha (Thrash 0x24), with depth writes for surviving fragments. This
  is the reference for FullAmbient, not a reconstruction of the original
  glTF cutoff. Opaque retains the established package shader.

The renderer accepts up to 256 MiB of CRP data. This is a conservative input
budget, not an engine limit. The decoded budgets remain 12 million corners,
2 million packed vertices, 120,000 ranges and 4,096 u16-indexed batches.
The loader maps a read-only view for preparation, then releases it before
GPU upload. A SHA-256 digest checks the entire game mapping at bind time
without keeping an extra copy. Insufficient address space, unsupported
material states or a mismatched mapping leave native drawing in control.

The native gather check also uses the supported executable's layer tables:
FullAmbient constructs layer 0x8005 (implementation 0x448C30), while the
diffuse stream uses class 6 (0x53F4A0). Only that node differs. The loader
does not infer a camera from material identity.
