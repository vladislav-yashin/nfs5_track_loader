## 1. Implementation and acceptance

- [x] 1.1 Define and record the repeatable performance and image acceptance procedure.
- [ ] 1.2 Verify correct rendering on the original Enhanced DX11 driver and test compatibility fallback.
  - Observed 2026-12-01 on the working installation: the custom track renders with a red sky, wrong fence transparency and frame rate down to 12 fps, while a stock circuit in the same installation renders correctly and the same track in the earlier experimental installation does not show the defects.
  - Sky: proven package/VFS defect, fixed in `load-custom-track-packages` (optional schema-1 sky group `sky_textures`/`sky_geometry`/`sky_config` and a `Sky\` mapping in the file layer); re-check this task after that fix lands.
  - Fence transparency: the exported track `.fsh` normalises all 398 tiles to format `0x7d` and the fence tile has no fully transparent pixel, so cutout is impossible; the exporter side is being verified against a decoded retail `.fsh`.
  - Frame rate: not attributable to the loader - no file requests during driving, the `.crp` is decoded once, and both installations read byte-identical track data. The comparison oracle runs a patched `dx11z.dll` (508 416 B, triangle-batching strings) plus a 13 978 504 B `nfs5-track-renderer.dll`, against the stock 215 552 B driver here; the custom container is also 47 947 126 B raw against 2.6-9.8 MB of retail geometry, a 5-18x data volume.
- [ ] 1.3 Record two-lap frame timing and rear-view correctness on the reference package.
  - Measurement that settles the renderer share (needs the game): record two-lap timing on the same installation for a stock circuit and for the custom track at identical settings, then repeat on the installation with the experimental renderer, per `docs/rendering-acceptance.md`.
