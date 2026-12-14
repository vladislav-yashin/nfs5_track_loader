## Context

The stock spatial index can request a contiguous 2 MiB vector during circuit loading. At the observed failure the 24 MiB arena could not provide it. A live test isolated the arena change from track assets and passed.

## Decision

Use an explicit boolean INI setting, off by default. Change the verified slot-0 initializer operand at synchronous ASI startup, only when the game build and original code match and the slot is still empty. Preserve the native allocator, all other pool sizes, and the original EXE. Do not retry an allocation or rewrite a live heap.

## Verification

Compare the actual slot capacity in independent stock-executable launches with the setting off and on. A completed lap and a same-process track switch remain gameplay checks.
