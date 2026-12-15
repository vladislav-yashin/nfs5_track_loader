## 1. Identify and implement

- [x] 1.1 Audit material order, per-mip alpha, reciprocal indices and native depth interaction.
- [x] 1.2 Preserve solid depth and combine partial layers in main and mirror submissions.
- [x] 1.3 Guard surface preparation, exact two-sided selection and existing fallback boundaries.

## 2. Verify

- [x] 2.1 Check hardware and software D3D11 readback across material orders, cutoffs, mip levels, winding, occlusion, selection and MSAA changes.
- [x] 2.2 Compare a layered package and an Opaque-only package on one device, including a switch back and a scissored mirror.
- [x] 2.3 Validate OpenSpec, host and x86 build checks, native tests and passive ASI discovery.
- [x] 2.4 Confirm visibility in motion on Enhanced, including mirror and native cars; verify both submission notes and performance.
