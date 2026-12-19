## Why

Large imported circuits can exhaust the contiguous space in the stock native track arena before the accelerated renderer runs. Nord Eifel loaded and completed a live lap with a 28 MiB diagnostic arena.

## What Changes

- Offer an opt-in 28 MiB arena in the existing Track Loader ASI, without changing or distributing Porsche.exe.
- Preserve the stock allocation by default; skip the patch on unverifiable code or late initialization.

## Capabilities

- Modified: custom-track-rendering

## Impact

The fixed larger arena applies to the entire opt-in game process, with 4 MiB more native memory reserved and committed during initialization. It does not change the renderer's texture budget.
