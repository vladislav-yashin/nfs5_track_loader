## Context

The local Enhanced crash log shows a write to address four in the native vector copy. The source span is 2 MiB and the growth request is 4 MiB. Both allocations must coexist during copying.

## Decision

Allow 48 MiB for the opt-in arena to leave room for fragmentation and concurrent allocations. Replace the aligned full size operand before allocation with the existing signature, slot and cache safeguards. Keep the native allocator and game files intact.

## Risks

Higher address space consumption applies throughout the process. Verify repeated races in staging with the existing profile. Disabling the option restores the stock request.
