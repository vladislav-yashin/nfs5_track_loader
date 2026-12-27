## Context

The TOML parser starts from Config::default(). The build copies the example TOML into dist and the release archive.

## Goals / Non-Goals

Keep runtime and distribution defaults identical. Preserve executable checks, renderer eligibility and diagnostics.

## Decisions

Change the two initial values and the example. Test explicit false values and default eligibility. Keep the existing parser and packaging pipeline.

## Risks / Trade-offs

The larger arena requests another 24 MiB. Users can restore either previous setting independently with false.
