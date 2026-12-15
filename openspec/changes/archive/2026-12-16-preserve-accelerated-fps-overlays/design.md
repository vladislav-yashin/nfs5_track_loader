## Context

The FPS overlay is visible in stock rendering and disappears with accelerated
custom tracks. Reasserting restored output/raster bindings after a context
swap did not recover it in a real test, including with native mirror
rendering. The available logs show ordinary initialization and race loading,
not the overlay's internal rejection reason. The accelerated path still uses
the existing swapchain; this change is a controlled compatibility trial, not
a confirmed overlay fix.

## Decision

Record the accelerated draw on a scene-owned D3D11 deferred context instead
of swapping the immediate context's pipeline state. Finish with deferred
state discarded, then execute a successful list on the existing immediate
context with host-state restoration enabled. Keep the existing independent
main/mirror passes and draw targets. Do not execute a partially recorded or
failed list. Leave the existing native fallback if deferred recording is
unavailable. The matching DX11 driver source creates with BGRA support,
not single-threaded creation.

Timestamp issue, polling and readback remain on the immediate context.
Instrumentation covers recording and execution; there is no new GPU flush,
readback, present, wait or thread in the normal path. Dynamic index/constants
use WRITE_DISCARD, which deferred contexts support.

## Trade-offs

The cost of recording and executing one list per eligible view is hardware
and driver dependent. WARP pixel/state tests are not game pacing benchmarks.
Compare identical accelerated runs with an external overlay and verify the
candidate actually accelerated the route; an overlay on the native fallback
is not a pass. Check both picture paths and frame-time tails before merging.

## References

- [Deferred rendering, maps and queries](https://learn.microsoft.com/en-us/windows/win32/direct3d11/overviews-direct3d-11-render-multi-thread-render)
- [FinishCommandList](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-finishcommandlist)
- [ExecuteCommandList](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11devicecontext-executecommandlist)
