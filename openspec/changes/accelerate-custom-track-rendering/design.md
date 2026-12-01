## Context

Detailed custom circuits can lose substantial frame rate through the original rendering path, especially in the rear-view mirror.

## Goals / Non-Goals

- Provide accelerated custom-track rendering on Enhanced DX11 with the original driver installed.
- This change covers the capability defined in its delta spec.

## Decisions

Depends on `load-custom-track-packages`. Require independently authored implementation. Use observed output and measured frame rates as acceptance references. Document the supported settings and repeatable benchmark procedure.
