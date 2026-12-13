## 1. Prototype

- [x] 1.1 Run the ported compositor independently against stock D3D11 targets.
- [x] 1.2 Generate a matching sidecar from a manifest and local CRP without a circuit-specific name.
- [x] 1.3 Confirm the opt-in live draw, stock driver identity, and native fallback in game.
  - Rear-view orientation and matched live performance checks continue under single-ASI acceptance 2.1 and 2.3.
- [x] 1.5 Verify independent package admission, invalidation and rebind behavior.
  - The mapping smoke rejected the wrong atlas and a changed CRP body, detected unmap, and revalidated an independent CRP at a new base. The 4x MSAA package smoke switched between both custom packages and a stock selection on the same D3D11 device and reproduced the first package's main and mirror output on return.
- [x] 1.6 Verify main-view alignment and sustained acceleration in the cockpit and bumper cameras.
- [x] 1.7 Verify that the configured package starts accelerated rendering automatically and that an unrelated track stays native.
  - The single-launch live run confirmed automatic accelerated main and mirror draws on both visits to Brands Hatch Indy HD. The backend released that package and stayed inactive during the intervening stock race.

## 2. Package-specific acceleration

- [x] 2.1 Read the optional schema 1 acceleration preference and apply it at the loader's track selection boundary.
  - The 32-bit passive smoke opened two custom packages and a stock resource, returned to the first package, and repeated the sequence with the second package opted out.
- [x] 2.2 Prepare and bind acceleration data automatically for eligible custom packages. Revoke the binding on track change or unmap, and retain native rendering while verification is pending or unavailable.
  - Hardware D3D11 smoke switched between both packages on one device at 1x and 4x MSAA. The first package's main and mirror readbacks matched byte for byte upon return. A stock selection and a package opting out rejected accelerated submission.
- [x] 2.3 Verify two custom packages and a stock track in one session, including a package opting out and a return to the first package.
  - The player completed Brands Hatch Indy HD, Small Race Track with `accelerate_rendering: false`, a stock track, and Brands Hatch Indy HD again in one launch. The package log prepared the native FSH view only for the two Brands Hatch visits. The renderer log recorded the Brands Hatch CRP binding and accelerated main and mirror work on both visits, with no accelerated draws between release and rebind. DXGI Present continued throughout the intervening native races.

## 3. Single-archive HD textures

- [x] 3.1 Serve compatible track textures to the game for accelerated packages while preserving the original FSH and opt-out behavior.
  - The file-hook smoke returned 398 square textures to the game from the HD pack and verified temporary-file cleanup. A regular pack, an unarmed backend, and package opt-out returned the original archive sizes.
- [x] 3.2 Upload the original large FSH with bounded staging and verify the Brands Hatch HD pack, standard textures, and native pass-through without writing package files.
  - Hardware D3D11 smoke drew the original 369,998,380-byte FSH at 4x MSAA and switched to Small Race Track and back. The staged HD source matched the installed archive hash.
### Live HD observations (transition checks continue under single-ASI acceptance 2.1)
  - The first live attempt reached native texture creation with the generated 31,641,748-byte FSH. The crash dump showed a null allocation from the 24 MiB shared texture pool. The revised native view is capped at 10 MiB. The same full-resolution archive remains the GPU input.
  - The next live race completed. One first-lap measurement window recorded 100 of 120 intervals above 30 ms, with a 240.47 ms maximum. The GPU mirror stayed enabled and both CPU queue scopes slowed. The diagnostic build now measures the stock flush, buffer mapping, draw submission, GPU timestamps and video-memory budget, and DXGI Present separately.
  - The player repeated the HD race without noticing a slowdown. Across 213 complete frame-interval windows, the maximum was 26.83 ms and none reached 30 ms. The sampled GPU track draws peaked at 1.74 ms in the main view and 0.75 ms in the mirror. Local video-memory use peaked at 605 MiB against a 7,249 MiB budget. The maximum measured CPU time inside Present was 7.95 ms. The cause of the earlier slowdown remains unconfirmed.
