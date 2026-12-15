## Context

The static atlas is grouped by material, not distance, and a single group can
span most of a circuit. The archive maps cutout and blended source materials to
the same FullAmbient method. A texture containing both fully opaque and empty
texels can have *only* fractional samples in a lower mip. Changing a global
cutoff, reversing the material list, or sorting by group centres cannot fix this.

## Goals / Non-Goals

Preserve existing depth occlusion and independent descriptor selection. Combine
overlapping layers in the same static package submission. Do not reinterpret
other render methods, coalesce separate source materials, or reorder the game's
own draw calls.

## Decisions

1. Enable the layered path only for a package containing a FullAmbient texture
   that is not solid throughout its mip chain. Draw solid textures and fully
   opaque samples into the existing colour and depth first. Keep the original
   per-method rejection thresholds on the remaining texels. Keep checking
   depth against native and solid surfaces but never write it in the partial pass.
2. Use weighted blended transparency. Add alpha-weighted RGB and weights in
   RGBA16F and multiply remaining transmission in R8. Use a smooth, bounded
   reciprocal-depth weight, not a change of order at a distance boundary.
   Composite into the active rectangle once, independently for every MSAA
   sample. The coverage formula is multiplicative up to format rounding;
   overlapping colours are approximate, not exact sorted source-over.
3. For an otherwise unculled translucent group, cull the back face only when
   every selectable range proves exact consecutive reverse-index pairs including
   UV. The opposite facing copy is retained; no descriptor or atlas index changes.
4. Allocate one reusable, matching sample-count/quality pair per scene before
   any draw. Check shader creation, support, dimensions, and a 320 MiB logical
   surface bound (9 bytes per sample, separate from the FSH texture budget).
   If setup fails, leave the destination untouched. The existing isolated D3D11
   state swap restores the caller's bindings.

## Risks / Trade-offs

- Additional GPU bandwidth and memory for mixed-alpha circuits. Test both 1x
  and 4x and compare Opaque-only output before/after a course switch.
- Precision of half-floats and byte transmission, filtering near cutouts, and
  coincident authored layers can affect colour. A native object drawn *after*
  the package cannot be correctly blended through a previously composited
  translucent layer without a separate integration point.
- Two-camera integration and visible motion still require a real drive. A
  successful offline readback is not proof of in-game operation.

### In-game acceptance

The Nord Eifel trace on 2026-12-15 reported layered alpha submissions in
both cameras. The combined build was driven with native cars present and
good reported performance. On 2026-12-15 the driver explicitly confirmed
that fence transparency looked correct in motion and in the rear-view
mirror. Submission counts supplement the visual check, not replace it.
