## Context

Detailed custom circuits can lose substantial frame rate through the original rendering path, especially in the rear-view mirror.

## Goals / Non-Goals

- Provide accelerated custom-track rendering on Enhanced DX11 with the original driver installed.
- This change covers the capability defined in its delta spec.

## Decisions

Depends on `load-custom-track-packages`. Require independently authored implementation. Use observed output and measured frame rates as acceptance references. Document the supported settings and repeatable benchmark procedure.

### The acceptance procedure is a fixed run matrix on one reference setup

The repeatable procedure lives in `docs/rendering-acceptance.md`, beside the package contract. It is
authoring-independent: it fixes a reference package (Brands Hatch Indy, pinned by manifest version and
file hashes), one machine, one driver, the game and loader settings, the car and the route, and then
measures a fixed matrix of four sessions - `baseline` (DX11, original `dx11z.dll`, no acceleration
data), `accelerated` (DX11, original driver, acceleration data), `fallback` (alternate renderer) and
`serve` (trace level, to confirm resource serving).

Frame timing is captured externally per frame over a two-lap window and reduced to mean FPS, the 99th
percentile frame time and 1% low FPS; both laps must fall inside a 2% comparability guard. The gate
itself is the spec's absolute floor of 60 mean FPS on the reference setup - the improvement over
`baseline` is recorded, not gated - plus the image, driver-integrity, resource-serving and fallback
gates. Images are compared against the `fallback` render of the same package, which is the reference
for what the circuit should look like; the mirror is judged on orientation, updates and absence of
geometry leakage. Measurements are machine-specific, so run artifacts stay under
`.local/references/accelerate-rendering/` and only the headline result is recorded under the change's
acceptance task.
