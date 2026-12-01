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

### The engine's dispatch table is the interception point, not the driver

The engine never owns a graphics device: `THRASH_opendll` (`0x00574FA0`) loads a renderer plug-in by
name, resolves one `_THRASH_*@n` export per name with `GetProcAddress` and stores each result in the
36 dwords at `0x006BD910..=0x006BD9B8`. Every renderer call in the game is `call dword ptr
[0x006BD9XX]`. The owner approved rewriting those dwords in memory as the sanctioned interception
mechanism, and an import-table hook on the plug-in's own `D3D11CreateDeviceAndSwapChain` as the
sanctioned device capture. No driver file is replaced, renamed or edited on disk: gate P4 compares the
driver hash before and after a run, and the implementation never opens it.

Consequences the implementation holds to:

- Only the five entries this milestone draws through are replaced - `setstate@8`, `getstate@4`,
  `settexture@4`, `drawtrimesh@12`, `drawtristrip@12` - and each replaced value is read back before
  the write, so the plug-in's own pointer is what every forwarded call reaches.
- The table is verified against the plug-in's *resolved exports* first. If the table is not the
  plug-in's - fewer than 24 of 36 slots reproduce its exports - or an entry this build replaces is
  neither its export nor a pointer inside a loaded module, nothing is replaced, the reason is logged
  and acceleration is refused. The loader's file layer, catalogue injection and display names are
  untouched by that refusal. Those exports are taken two ways - from the resolution the engine was
  observed making, and from the loaded module's own export directory as `base + rva` - because the
  engine's load is not always observable and a middleware legitimately wraps some entries: see "The
  takeover arms from the engine's own renderer calls, not from the load" and "An export is a virtual
  address, and a wrapped entry is forwarded through".
- The table is not contiguous (`0x006BD918`, `0x006BD980`, `0x006BD998`, `0x006BD9A0` and `0x006BD9A4`
  hold unrelated data), so slots are named explicitly and a write outside
  `0x006BD910..=0x006BD9B8` is refused rather than attempted.
- The executable guard (`timestamp 0x393C2E8F`, image size `0x002E3000`) gates all of it: a process
  that was not verified gets no table write, and the passive smoke test, which runs outside the game,
  is therefore never allowed to patch anything.

### The vertex layout is the plug-in's own declaration

The 40-byte vertex and `m_U1` at offset 32 were pinned; the internal order of `w`, `diffuse` and
`specular` was inferred. It is now confirmed against the plug-in's `TlVertex` declaration, which is
the structure the plug-in `memcpy`s the engine's vertex into:

```text
m_X @0, m_Y @4, m_Z @8, m_Rhw @12, m_Diffuse @16, m_Specular @20,
m_U0 @24, m_V0 @28, m_U1 @32, m_V1 @36
```

The engine's own staging loop copies ten dwords per vertex, which agrees. `m_Rhw` is the reciprocal
homogeneous `w`; the accelerated vertex shader draws with `w = 1` and never divides, which reaches the
same clip position the plug-in gets by multiplying through by `1/rhw`.

The colour stream is declared `B8G8R8A8_UNORM`, not `R8G8B8A8_UNORM`. The engine stores `0xAARRGGBB`,
so little-endian memory is `BB GG RR AA`: reading it as `B8G8R8A8` yields `(r, g, b, a)` in the right
order with no swizzle, where the `R8G8B8A8` view needs the `.zyxw` swap the plug-in's shader applies.

### Shaders are compiled from the system compiler at run time

There is no `fxc` and no Windows SDK on the build machine (`where fxc` finds nothing, and
`Windows Kits\10\bin` does not exist), so the bytecode cannot be produced at build time and embedded.
The accelerated path therefore compiles its two shaders at run time from the system
`d3dcompiler_47.dll`, loaded on first use, with `D3DCOMPILE_IEEE_STRICTNESS` so the arithmetic is
reproducible against the CPU reference the headless test compares with. The flag word is
`D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_IEEE_STRICTNESS` (`0x8000 | 0x2000`); the intermediate
optimization levels exclude level 3, so nothing further may be added to it. A machine without that DLL
fails the pipeline creation, logs it, and renders through the plug-in as before - it is not a third
option but the failure path of the second one.

### What the accelerated path owns, and what it borrows

The accelerated path interrupts the plug-in mid-frame, so it gives back everything it touches:

- saved and restored around every draw: input assembly (layout, vertex buffer and stride, index
  buffer and format, topology), both shader stages with their constant buffers, the pixel shader's
  resource and sampler, and the blend state with its factor and mask;
- borrowed, never changed: the render targets and depth stencil view (so our geometry depth-tests
  against the plug-in's own depth buffer), the rasterizer state (so culling, scissor and depth bias
  behave as they do for the plug-in's own draws), and the viewport.

The headless test asserts both halves: every binding comes back, and the render targets are the ones
that were current.

### Which callers are taken over

Attribution is by return address: the four functions that submit world geometry are the only callers
whose draws are considered, and the shim reads `[esp]` for that. The ranges are the ones the
disassembler reports (`0x540CE0..=0x542320`, `0x542330..=0x543ADE`, `0x543AE0..=0x544A16`,
`0x544A20..=0x545AC7`), and the return addresses of all five documented draw sites land inside them
with no slack. The decompiled call shape suggested the strip variant passed only a count; the
disassembly shows both branches push all three arguments before branching, so `drawtristrip@12` is the
*indexed* strip form and its count is a triangle count whose vertex count is `count + 2`.

Everything else - the platform-layer and sprite draw sites, the front end, the HUD - carries a return
address outside those ranges and is forwarded untouched.

### The material trace is the offline half of 2.2; its lap is the owner's

Which `setstate` id carries the track blend decision is still open, and this change does not answer it.
What it adds is the instrumentation that makes the answer measurable: `setstate`/`getstate` are
traced per id (how often, and the last value), the summary is rewritten every few thousand calls to
`nfs5_custom_tracks.material.log` next to the executable, and the analyser diffs two summaries and
names the ids that differ. Two committed fixture summaries - a retail circuit and a custom track -
exercise the diff offline, so the analyser is verified without a game run. Capturing one real lap in
the game remains the owner's, and the task stays open until it happens.

### The one-page takeover is bounded by what it can sample

Geometry is taken over only when its current texture is the page the session settled on, and the draw
needs that page's pixels. The M1 slot scope is the submission path plus `settexture`, so no page
texture exists yet: the page pixels arrive with `talloc`/`tupdate`, which the plan schedules for M2
and M3. Until then the takeover recognises its page, logs which handle it settled on, and forwards the
geometry, so the session renders exactly as it does without acceleration and no pixel can be
corrupted. This is the reason the in-game half of task 2.4 stays open rather than being claimed: the
note under the task records what the owner must observe and what has to land before it can be seen.

### The logical frame comes from the engine, never from the render target

Screen-space vertices are expressed in the frame the engine believes it owns, and the plug-in
stretches that frame over the render target through the viewport. A recorded session draws a 640x480
logical frame under a 2560x1440 swap chain, so a vertex mapped by the back buffer's width would land
in the top-left eighth of the picture. `render::frame` therefore refuses to draw while the frame is
unknown: an unknown frame is a broken interception, not a size to guess.

The frame is the engine's own screen-size dwords, `0x00619784`/`0x00619788`, which
`0x0044E2C0` writes from the applied mode record (defaults `0x280`/`0x1E0`, i.e.
640x480) - *not* `setvideomode@12`'s arguments, which are `(mode, buffers, depth)`.
That distinction is recorded in full under "`setvideomode`'s arguments are a mode
index, not a frame size", because the first implementation got it wrong: it divided
by a mode index read as a size, which is not the swap-chain mistake the design had
guarded against.

`clip@16` is recorded but never used to size the frame. The mirror stand clips at `[918, 0..1638, 252]`
inside a 2560-wide target while the logical frame is 640 wide, so the clip rectangle is a *pass key* -
it is what tells the world pass and the mirror pass apart - and nothing else. `window@4` names the
window for the log and for change detection.

### Pages are captured from the engine's own uploads, classified by their alpha

`talloc@20` and `tupdate@12` are shimmed. The allocation records handle, size and format (format
`0x7d`, argb8888); the upload copies the pixels into the page table and, on a page's first upload,
classifies it from an alpha histogram: every alpha in `{0, 255}` is a cut-out, any fractional alpha is
blended. Our own `ID3D11Texture2D` and view are built lazily from those pixels (`B8G8R8A8_UNORM`, which
is the little-endian form of the engine's argb8888), keyed by the engine's handle, and dropped when the
page is updated, freed or the device is replaced. The classification - not a container flag - decides
the blend and depth state, so a retail page and a custom page with the same pixels draw the same way.

**Open, and recorded as such:** the argument order of `tupdate@12` is unverified, because the
disassembly corpus referenced in the evidence (`DIS/`) is not present in the local checkout. Reading
the wrong argument would not corrupt a picture, it would take the game down, so the pixel buffer is
chosen by asking `VirtualQuery` which of the two candidate arguments is a committed, readable range of
the page's size; a value below `0x10000` is never treated as a pointer. The choice is logged once, and a
session that settles the question changes one function.

### The world's page is bound through `setstate(1, handle)`, not through `settexture@4`

The run that fixed attribution (`draw shims: total=69164, attributed=69164`) still absorbed nothing:
`known_page=0` for every submission while 788 pages had been captured and classified in the same
session. The two id spaces never met, because this build only watched `settexture@4`.

The game's own disassembly says why. `settexture@4` has 17 call sites and every one of them is in a 2D,
HUD or material helper - `0x004677E0`, `0x004DC610`, `0x0052A7F0`, `0x00537B40` (call at
`0x00537C5E`), `0x0053D570` (`0x0053D633`), `0x005400B0` (`0x0054019B`), `0x00555440` (calls at
`0x00555455`, `0x0055546F`, `0x0055547E`), `0x005554B0`, `0x00556910`, `0x00562680`, `0x0056D4C0`,
`0x00572B40` - and **none inside the six geometry submitters**. The one path that is fully readable is
the game's own "set texture object" helper at `0x00555440`: for a handle below `0x10` it passes the
value straight through, and otherwise it unbinds (`settexture(0)` at `0x00555455`), calls
`0x005554B0` with the object, loads `MOV EAX,[ESI+0x10]` and binds that (`0x0055546F`). So the engine
keeps the plug-in's handle at texture object `+0x10`, which is exactly what `talloc@20` returned on
that path - identity holds there.

The geometry takes the other entry. The plug-in masks a state id to its low word and treats case 1 as a
texture bind: `Driver::SetState` is `state = id & 0xFFFF`, then `switch (state) { case 1: return
SetTexture(value); ... }`, and both entries end in `Driver::SetTexture`, which reads a value below `16`
as a selector naming the stage to unbind (0 every stage, 1 stage 0, 2 stage 1) and requires
`handle >= 0x10000` plus membership in its own handle map before it binds. `talloc@20` returns that
same `Texture*` and `tupdate@12` takes it. Provenance: `nfs5_enhanced`, the owner's repository
(`https://github.com/iArtorias/nfs5_enhanced`), `drivers/dx11/src/driver.cpp` - `THRASH_talloc`,
`THRASH_settexture`, `THRASH_tupdate`, `Driver::SetTexture`, `Driver::SetState`, `IsTextureHandle` -
commit `a6a89826`, retrieved 2026-12-01.

Which site pushes id 1 is not visible statically: no `PUSH 0x1` precedes any `CALL [0x006BD97C]`, and
the twelve call sites whose id comes from a register all push it through thin wrappers
(`0x00540480`, `0x005404A0`, `0x00540500`, `0x00540550`, `0x00540590`, `0x00535A60`, `0x00556E5A`).
The recorded material trace settles that the traffic exists: id 1 was set 28 699 times in one session,
next to 140 158 sets of id `0x0A` and 77 234 of `0x24`.

Consequences in `render::shims`: `set_state` writes `CURRENT_TEXTURE` when `(id & 0xFFFF) == 1`, the same
rule then applies to both entries, and a value below `0x10000` clears the selection instead of binding
it - an unbind selector must not leave the previous page selected for the draw that follows. The
per-second line `texture identity: settexture values [...], setstate(1) values [...], recent talloc
handles [...]` prints the two value probes next to the handles `talloc@20` returned, so the next run
answers the remaining question by inspection: equal values mean the bind is plain identity at a
timing this build can follow, while a shifted or unrelated value means the engine wraps the handle
before binding and the offset has to come from the disassembly, not from a heuristic.

The automatic page choice is per race session, not per process: `Selection::FirstSeen` settles on the
first submission it sees, and the front end binds menu pages minutes before a race, so a choice kept for
the life of the process would name a menu page no race submission ever uses. The session boundaries that
already forget the attribution misses and the recently allocated handles reopen the choice as well, and
each session settles on a page of its own draw traffic - a handle named in the configuration is not
reopened, because that is the owner's decision rather than a guess.

### Batching, and the one ordering rule that is not optional

Submissions become buckets keyed by `(page, blend class, clip rect)`. A cut-out bucket is order-free
under the depth test, so a submission may join any open bucket of its key; a blended bucket may only
join the most recent one, and closes for good as soon as a different key follows it. A bucket closes on
index capacity, and everything is flushed at `pageflip@0`, at `clearwindow@0` and before any submission
is forwarded to the plug-in - the last one is what keeps our geometry in submission order relative to
the driver's own draws.

Cut-out buckets are drawn **before** blended ones, and each class keeps its own submission order. This
is not a tuning choice: a blended page writes no depth, so a blended layer drawn before the opaque
surface behind it would be replaced rather than composited onto, because the depth buffer would still
hold its clear value and the opaque triangle would pass the test. Opaque geometry being order-free
among itself is exactly what makes taking it first safe. The headless multi-bucket test pins the rule
by comparing against a CPU reference that also draws cut-out first.

The buckets draw through one state capture per flush, not one per bucket: that is the point of
batching, and it keeps our interruption of the driver short. Because batching is where the takeover
became load-bearing rather than demonstrative, this section is also the place that records the two
preconditions from the M1 review that are now met - the logical-frame mapping above, and the
re-verification below.

### A second plug-in load rebuilds what the first one built

`THRASH_opendll` can run again, and a video-mode change replaces the device the objects were built on.
Neither may leave a pipeline pointing at a dead device, so a second load clears the resolved-slot mask,
re-verifies the table against the new module's exports and re-installs the shims, while a video-mode
change marks the device objects stale so the next draw releases and rebuilds them. The old pipeline,
its buffers and every page texture go first, in that order, and the batcher is emptied so no geometry
built against the old device is drawn with the new one. The file layer, catalogue injection and label
hooks keep their once-per-process behaviour: they belong to the loader, not to the renderer.

### The takeover arms from the engine's own renderer calls, not from the load

The first arming path watched the plug-in load: `LoadLibraryA` and `GetProcAddress` are hooked in the
executable's import table, each resolved export is recorded against its slot, and the table is verified
when the engine has resolved all 36 names. A session on the owner's NFS5 Enhanced installation showed
that path never firing - the log carried the startup lines and then nothing, no table rewrite, no
capture, no counters. The reason is composition, not a bug in the watch: Enhanced hooks
`THRASH_opendll` itself (`[INFO] Hook THRASH_opendll installed at 00574FA0` in `nfs5_enhanced.log`) and
loads the plug-in from its own module (`THRASH driver .\drivers\dx11z loaded at 736B0000`, at 0.19 s).
An executable import thunk is only reached by a call made *from the executable*, so a middleware that
performs the load itself is invisible to that watch, and remains invisible however it is fixed.

What the executable does say - `FUN_00574FA0`, `0x00574FA0..=0x005755FD`, from the recorded
disassembly - is who fills the table when the body runs: `0x00574FF3 MOV ESI,[0x005B2050]` then
`0x00575001 CALL ESI` loads the plug-in and `0x00575005 MOV [0x0069E5E8],EAX` keeps the module handle;
`0x00575033 MOV ESI,[0x005B205C]` then repeated `PUSH name; PUSH module; CALL ESI; MOV [0x006BD9XX],EAX`
resolves and stores each export (`[0x006BD934]`, `[0x006BD91C]`, `[0x006BD9B4]`, `[0x006BD950]`,
`[0x006BD93C]`, `[0x006BD948]` and so on up to `0x005753F4`). `[0x005B2050]` and `[0x005B205C]` are the
executable's own import thunks for `LoadLibraryA` and `GetProcAddress`. With Enhanced's hook on the
entry, whether that body runs at all is Enhanced's decision, and the session above says it does not
- so the question is settled as *not determined by the executable*, and the arming path is designed
not to need the answer.

For `load-custom-track-packages` task 4.3 the same evidence is the composition rule: Enhanced
redirects the renderer open and wraps individual entries (`THRASH_readrect wrapped`, `Registry Thrash
Driver dx reported to the game as dx11`) from its own module, and our hooks sit on the executable's
imports. The two layers never see each other's calls, so a resource served by our file layer and a
call redirected by Enhanced must each be reasoned about per module, never as one shared import table.

The arming path therefore starts from the table, which is filled whichever module did the load:

- Two engine call sites are rewritten at `InitializeASI` to reach this build first: the only
  `call dword ptr [0x006BD95C]` (`_THRASH_init@0`) at `0x005758C3` (`FF 15 5C D9 6B 00`), and the
  end-of-frame `call dword ptr [0x006BD948]` (`_THRASH_pageflip@0`) at `0x004A53AF`
  (`FF 15 48 D9 6B 00`) inside `FUN_004A4A70` (six call sites of `pageflip@0` exist; the frame one is
  the one that runs every frame).
- `init@0` is the gate that matters, and the disassembly is why: the open function reaches it at
  `0x005758C3` immediately after pushing the three material states at `0x005758A2`, `0x005758B0` and
  `0x005758BD`, and the plug-in creates its device inside it. Arming there means the device capture is
  attached to the right module *before* the device exists.
- The gate names the module that owns the table by address (`GetModuleHandleExA` with
  `FROM_ADDRESS|UNCHANGED_REFCOUNT`), reads that module's export directory in memory, and compares all
  36 slot dwords against it. No load is observed, no path is assumed: a table that belongs to another
  module, or that a middleware has wrapped in an entry this build replaces, is refused with the slot
  named in the log.
- Both gates then forward to whatever the table holds, so the engine's own path is unchanged whether
  the arm succeeded or not, and a refused arm costs one indirect call.

The alternatives were weighed and rejected on risk, not on effort:

- **A trampoline on `0x00574FA0`**, chained to whatever is installed now: rejected. Enhanced already
  owns that entry, its hook's prologue is not ours to understand, and a chain built on a guess about
  another middleware's stub is exactly how a vendor hook gets clobbered. "Never clobber" is the
  stronger requirement.
- **Repairing the `GetProcAddress` watch**: rejected as a fix, kept as a second path. It is not broken:
  it observes the executable's calls and is blind to another module's by construction. It stays
  installed because in a plain installation (no Enhanced) it still arms earlier than any call site.
- **Polling the table from a thread**: rejected. It would rewrite the table without the engine being
  at a known point, and one extra thread inside a frame-limited game buys nothing over a gate the
  engine itself calls.

The gate patch is permanent. There is no order in which the six bytes of `FF 15 <slot>` can be written
back while a thread runs the site: every intermediate form is a plausible indirect call through a
partly rewritten slot address or a wild relative branch, so the stub stays and forwards. The gates are
also the re-arm point: a second renderer open refills the table, the same sites run again, the owner
address is compared, the old pipeline, buffers and page textures are released, the device capture is
re-attached to the new module, and the entries are re-verified against it.

The whole decision is offline-testable: the verdict is a pure function of the table's contents and a
resolution closure, exercised against synthetic tables - first arm, re-arm after a refill, an
unidentified owner, a foreign table, an empty table, a wrapped required entry and a wrapped entry
outside this build - and the six expected bytes of each gate are asserted against the disassembly
recorded above.

Log contract, so the next in-game run is readable on its own: one INFO line when each gate installs,
one INFO line naming the module when the table is rewritten (with how many slots matched and how many
entries were replaced), one ERROR line per distinct refusal reason, and one INFO line on the first
submission the build actually absorbs. A session that does nothing must say which of those points it
stopped at.

### An export is a virtual address, and a wrapped entry is forwarded through

Two defects in the first arming build came out of one refusal line, and both are
recorded here because neither is visible from the code alone.

The plug-in is loaded at `0x736B0000`, and the table holds absolute addresses
(`drawspritemesh@12` at `0x006BD910` held `0x736BCC73`). The export walk read the
export directory correctly and then returned the entry as stored there - an RVA,
`0x0000CC73` - so no slot ever matched, on any module, with any table. The walk
now returns `base + rva` (`crate::pe::Exports`), and the tests are built on a
table at a non-zero base with one case that runs the same image at base zero and
at `0x736B0000`: at base zero the bug is invisible, which is exactly why the
first round's synthetic tables passed.

The second defect is composition. Five of the 36 slots do not hold `dx11z.dll`
exports at all in the owner's installation, because NFS5 Enhanced wraps those
calls:

| slot | content | inside |
| --- | --- | --- |
| `pageflip@0` (`0x006BD948`) | `0x720ED5D5` | `nfs5_enhanced.asi` |
| `setvideomode@12` (`0x006BD958`) | `0x720F3E58` | `nfs5_enhanced.asi` |
| `readrect@20` (`0x006BD96C`) | `0x720EA849` | `nfs5_enhanced.asi` |
| `treset@0` (`0x006BD988`) | `0x720F3EB1` | `nfs5_enhanced.asi` |
| `window@4` (`0x006BD9B0`) | `0x00575980` | the game image (code) |

Unanimity therefore cannot be the acceptance rule: the table is not the plug-in's
in five places and is still the plug-in's table. Acceptance is now:

- a slot is the plug-in's when its content equals the export the plug-in resolves
  for that name (base added);
- a slot is *foreign* - acceptable, and to be forwarded through - when its content
  resolves inside any loaded module;
- the table is the plug-in's when at least `MAJORITY` (24) of the 36 slots are the
  plug-in's; the recorded configuration reaches 31;
- every entry this build replaces must be either the plug-in's export or a foreign
  thunk, and the arm is refused, naming the slot, when it is neither (an unmapped
  pointer is not a wrapper: there would be nothing to forward to).

The forwarding itself needs no new mechanism: `shims::install` reads each entry
before replacing it and stores that value as the entry's `ORIGINAL_*`, so our
`pageflip` shim calls Enhanced's pageflip thunk rather than `dx11z.dll` directly,
and every other replaced entry behaves the same way. Enhanced's wrapper therefore
stays in the chain and keeps whatever bookkeeping it does. The per-slot case is
logged once, as `slot pageflip@0 at 0x006BD948 holds a foreign thunk at
0x720ED5D5 (<path to nfs5_enhanced.asi>); forwarding through it`, so a future
composition change is readable from one line.

What is *not* claimed: whether Enhanced's wrappers do anything that assumes they
see our draws. If a run shows the image correct with acceleration on, the chain is
transparent; if it shows a wrapper-side artefact, this table and the log lines
above say which five calls could be involved.

### The plug-in creates its device with `D3D11CreateDevice`, not with the swap chain call

The sanctioned device capture was an import-table hook on the plug-in's
`D3D11CreateDeviceAndSwapChain`. The arming run showed it never attached:
`device capture is unavailable (the import table of 'd3d11.dll' has no
'D3D11CreateDeviceAndSwapChain' entry)`. Reading the installed
`drivers\dx11z.DLL` (215 552 bytes, PE32, import directory at RVA `0x3294C`,
read-only) explains why, and the whole list is short enough to record:

| library | entries | of interest |
| --- | --- | --- |
| `d3d11.dll` | 1 | `D3D11CreateDevice` |
| `KERNEL32.dll` | 87 | `GetProcAddress`, `LoadLibraryA`, `LoadLibraryExW`, `FreeLibrary` |
| `USER32.dll` | 15 | `GetMonitorInfoA`, `MonitorFromWindow`, `EnumDisplaySettingsA`, `SetWindowLongA`, `GetClientRect`, `SetWindowPos`, ... |

`D3D11CreateDeviceAndSwapChain` does not appear in the file at all - not in the
import table and not as a string - and neither does `CreateDXGIFactory`. The
plug-in creates the device with `D3D11CreateDevice` and then reaches its swap
chain through the device's own DXGI factory (`IDXGIDevice::GetAdapter` →
`IDXGIFactory2::CreateSwapChainForHwnd`), which is COM and so imports nothing. The
owner-provided driver source says it directly: `Driver::CreateDevice` calls
`::D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
D3D11_CREATE_DEVICE_BGRA_SUPPORT, levels, 3, D3D11_SDK_VERSION, m_Device.Put(),
&obtained, m_Context.Put())` with `levels = {11_0, 10_1, 10_0}`
(`drivers/dx11/src/driver.cpp:441`) and logs `D3D11 device created, feature level
%04X`; `Driver::CreateSwapChain` takes an `IDXGIFactory2` from the device
(`driver.cpp:853` onward) and logs `Swap chain %dx%d`. The driver log lines the
owner quoted are those two statements.

The capture therefore installs three independent routes on the plug-in's import
table, and reports which of them took:

1. `d3d11.dll`!`D3D11CreateDevice` - the route this plug-in uses. The wrapper
   forwards, then records the device, the immediate context and the feature level
   from the call's out-parameters.
2. `d3d11.dll`!`D3D11CreateDeviceAndSwapChain` - kept for a plug-in build that does
   it that way; it also captures the swap chain and therefore the target format.
3. `KERNEL32.dll`!`GetProcAddress` - the plug-in imports it, so a device entry
   resolved at run time is answered with this build's wrapper and the real address
   is kept as that route's original.

An entry detour inside the system `d3d11.dll` was not installed and will not be:
the approved interception point is the plug-in's own import table, and patching a
system module's code would change behaviour for software this build does not own.

The swap chain is now optional. The accelerated path draws inside the driver's own
frame on whatever render target the driver has bound, and the logical frame comes
from `setvideomode@12` (see "The logical frame comes from the engine"), so nothing
it does needs the swap chain: with route 1 the swap chain belongs to the plug-in's
factory, `target_format()` reports `UNKNOWN`, and the pipeline log says so instead
of printing `0x00`. `is_ready()` therefore requires a hooked route plus a captured
device and context, not a swap chain.

Diagnosability added with this: at arming, the plug-in's import list is written at
trace level (one line per library, up to eight names), so a capture that does not
attach can be read from the session log - and if no route attaches at all, the
`d3d11.dll` line is repeated in the refusal so a default-log session still carries
the decisive fact.

### The submission path is six siblings and one forwarder

The first fully armed in-game run replaced all 13 entries and captured the device,
the frame and 788 texture pages, and still absorbed nothing: the per-second
counters read zero for the whole race. The counters were the reason the cause was
not readable - they only counted submissions that had already been attributed, so
"zero" meant either "the shims never ran" or "every call was forwarded without
being recognised", and the log could not tell the two apart. Both possibilities
were then settled from the disassembly rather than from a guess:

- **Enhanced is not rerouting the render path.** Its three mid-hooks on
  `RaceRenderFrame 0x004689C0`, `RaceRenderCheck 0x00415C6E` and
  `RaceAfterRender 0x00415C7F` record a timestamp, clear a skip-render flag and
  interpolate/restore the scene transform; none of them touches a draw call or the
  dispatch table.
- **The world does not use a different draw slot.** Counting every
  `call dword ptr [0x006BD9XX]` in the executable: `drawtrimesh@12` has 7 sites,
  `drawtristrip@12` 2, `drawquad@16` 5 (2D), `drawlinemesh@12` 1,
  `drawquadmesh@12` 1 - and `drawtri@12`, `drawtrifan@12`, `drawspritemesh@12`,
  `drawpointmesh@12`, `drawline@8`, `drawsprite@8` have **none at all**. Whatever
  the race draws, if it reaches the plug-in through the table it reaches it through
  `drawtrimesh@12` or `drawtristrip@12`, which this build holds.
- **The caller list was short, and one caller was invisible.** Two more functions
  submit through `drawtrimesh@12` with the same staging object and the same three
  arguments - `FUN_00545AD0` (site `0x00546E17`) and `FUN_00546E50` (site
  `0x00548372`) - and they are called from the same dispatcher as the first four
  (`0x0053F72F` and `0x0053F90D`, against `0x0053F6CF`, `0x0053F70F`,
  `0x0053F937`, `0x0053F961`). Worse, `FUN_0057D780(count, vertices, indices)` is
  a ten-call-site forwarder that calls `drawtrimesh@12` itself - it reads a cached
  pointer at `0x006ABE10` that nothing in the executable ever writes, so the table
  path is always the one taken - and a submission that arrives that way reports
  `0x0057D79E`, the forwarder's own return address, for every caller in the game.
  Attribution therefore failed for all of that traffic, and the failure was silent.

`render::calls` now knows six submitters and peels one frame: when the return
address falls inside `FUN_0057D780`, the caller is the return address one argument
block further up (`[esp+0x10]`), which the naked draw shim captures alongside
`[esp]`. The counting gates on the other draw-family entries exist so that a
future session cannot be ambiguous again: they increment a counter and tail-jump
to the entry they replaced, so nothing about the draw changes.

What the next session's log has to settle, and how it is read:

| observation | conclusion |
| --- | --- |
| `draw shims: total=0` | the geometry never reaches these two entries; the interception itself is wrong |
| `total>0, attributed=0` | the caller list is still short: `attribution misses:` names the top five addresses |
| `attributed>0, known_page=0` | the submissions come from a submitter, but their texture is not the chosen page |
| `known_page>0, absorbed=0` | the page matched, so the remaining refusal is stride, span or pipeline |
| `absorbed>0` | the takeover is drawing; what is left is image and frame rate |

The old counters could not distinguish the first four; these can.

For task 2.2 the same session produced the custom-track side of the material
trace: one session, `calls=929792 out_of_range=0`, state id `10` (blend enable) set
140 158 times with last value `2`, state id `24` (alpha test) 77 234 times. The
analyser already reads one file with several sessions or two files, so the retail
lap can be diffed against it as soon as the owner runs one.

### `setvideomode`'s arguments are a mode index, not a frame size

The arming run's log also carried `logical frame 1x2 in window 0x00000000`, and the
first reading of it was a capability probe. It is not. `setvideomode@12` is
`(mode, buffers, depth)`: the plug-in's own declaration is `Driver::SetVideoMode(int
mode, int buffers, int depth)` and the game calls it as `setvideomode(mode, 2, 2)`
from `0x00538B30`, so `1x2` was **mode 1, buffers 2** read as a width and a height.
The synchronous mode call has never carried a size.

Where the frame actually lives, from our own disassembly: the game function at
`0x0044E2C0` applies a display mode by storing the mode record's width at
`0x00619784`, its height at `0x00619788` and its depth at `0x0061978C`, and its
default path stores `0x280`/`0x1E0` - 640 and 480, the reference logical frame. The
owner-provided sources name the same two dwords (`SCREEN_WIDTH = 0x00619784`,
`SCREEN_HEIGHT = 0x00619788`, `src/game/addresses.h:259-260`), which is a second,
independent confirmation.

So the mapping now samples those dwords (`frame::engine_size`) after every
`setvideomode` and on every page flip, and keeps `setvideomode` only as the mode
announcement: a changed mode index drops the device objects, and a changed size
(the sanely bounded one, 320x200 up to 16384) rebuilds the mapping. The refusal
path still exists and still returns before `invalidate()`, because the dwords are
read from game memory: a size the engine cannot have stated means the wrong thing
was read, and the mapping keeps waiting instead of dividing by it. Sampling on the
flip is what makes a mode applied on a path this build does not see still reach the
mapping.

### The middleware's wrappers were read, and they only wrap

The four foreign slots are NFS5 Enhanced's own wrappers, installed by writing its
hook pointer into the same dispatch table this build rewrites
(`hook::Ref<...>(THRASH_...) = &Hook`), each storing the previous pointer and
forwarding to it. Their bodies, from the owner-provided source:

| slot | what the wrapper does before forwarding | consequence for us |
| --- | --- | --- |
| `pageflip@0` | frame limiter: waits until the frame budget deadline, then calls the original | transparent; the limiter still runs because our shim forwards through it |
| `setvideomode@12` | releases the text cache, then calls the original with the same arguments | transparent; the mode index is not interpreted by us as a size any more |
| `treset@0` | forgets text handles (the driver drops the textures), then the original | transparent |
| `readrect@20` | clamps `(x, y, width, height)` into the screen rectangle, then the original | a readback wrapper; our page capture uses `tupdate@12`, not `readrect` |

None of the four inspects geometry, render state or the device, so forwarding
through them keeps their bookkeeping and changes nothing about what is drawn -
which turns the earlier "wrapper transparency" non-claim into a checked statement
for these four. The fifth foreign slot recorded in the earlier run (`window@4`
holding `0x00575980`, code inside the game image) was not identified in this round;
it forwards the same way, but it is not claimed to be understood.

### Provenance of the external evidence

The middleware's behaviour above, and the device-creation route below, come from
the owner's own repository at <https://github.com/iArtorias/nfs5_enhanced>
(commit `a6a89826`, 2026-11-27, retrieved 2026-12-01), used as evidence for
composition and for the driver's interface, not as an implementation template: no
code is copied, and every claim below is either re-derived from the disassembly of
the installed executable or checked against the installed driver file. The driver
file itself was only read, never modified.

### The material trace writes on a boundary the player reaches

The first implementation only wrote its summary when the call counter hit an exact multiple of 4096
calls and never on the way out, so a normal play-and-quit session produced no file at all while the log
claimed the trace was on. It now writes one section per race session - a session ends when the traffic
goes idle, which is the menu between two races - and flushes on a one-second timer as well as on every
page flip, so the file is current while the race runs. The game directory is tried first and the
temporary directory second, and a write that fails both is reported once and costs nothing else. The
analyser reads either two sections of one file or two files, which is what the owner's single session
with a retail lap and a custom lap produces.

### What is measured, what is inferred, and what is still open

Three claims in this change rest on the recorded evidence rather than on a
disassembly that is present in the checkout, and they are labelled here so the
review trail does not have to reconstruct which is which.

- **`drawtristrip@12` arity at `0x005422F5`: unverified.** The evidence file's
  call-shape snippet for that site shows the count argument only, while the
  sibling site `0x00543AC2` shows all three. The `DIS/` corpus in which both
  could be checked is not in the local reference checkout, so this round could
  not settle it. The code keeps the three-argument reading, because the seven
  other strip sites in the same four functions all carry three, and because a
  mismatch is caught rather than trusted: the index span is probed for
  readability before it is read, a null index pointer is treated as the
  non-indexed form, and a submission whose spans do not read is forwarded. A
  verdict either way changes `calls::triangles` and nothing else.
- **`tupdate@12` argument order: unverified**, as recorded above; the pixel
  buffer is chosen by a readability probe and the choice is logged.
- **The engine's page traffic per frame: unmeasured.** Whether the four
  submission functions interleave pages within one frame is what the batching
  policy turns on, and it is now answerable from a recorded lap: every absorbed
  submission writes a trace line naming page handle, class, caller and triangle
  count. Until a lap says otherwise the batcher assumes interleaving is possible
  and pays for it - a blended submission ends the opaque run - which is the
  conservative side of the trade.
