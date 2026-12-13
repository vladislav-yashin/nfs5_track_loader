## Context

Detailed custom circuits can lose substantial frame rate through the original rendering path, especially in the rear-view mirror.

## Goals / Non-Goals

- Provide accelerated custom-track rendering on Enhanced DX11 with the original driver installed.
- This change covers the capability defined in its delta spec.

## Decisions

Depends on `load-custom-track-packages`. The single-ASI design below supersedes the earlier independent implementation plan. Use observed output and measured frame rates as acceptance references. Document the supported settings and repeatable benchmark procedure.

### Single ASI integration (2026-12-13)

Link the package renderer from the external prototype into the x86 loader.
Only the loader owns initialization, configuration and package selection.
The renderer consumes the selected geometry and texture paths directly.
The loader serves compatible HD textures only while the renderer is armed.
Keep the earlier dispatch experiments off the integrated path. An unsupported
driver, package or camera continues through native rendering.

The [archived prototype](../archive/2026-12-13-prototype-external-track-backend/design.md)
records how the camera guards, mapping checks and texture conversion were
developed. Its two-ASI sessions are historical evidence. The integrated ASI
has its own live acceptance results in `tasks.md`.

### The acceptance procedure is a fixed run matrix on one reference setup

The repeatable procedure lives in `docs/rendering-acceptance.md`, beside the package contract. It is
authoring-independent: it fixes a reference package (Brands Hatch Indy, pinned by manifest version and
file hashes), one machine, one driver, the game and loader settings, the car and the route, and then
measures four sessions. Use the same natively loadable package and original DX11 driver
with `AccelerateRendering = 0` for `baseline` and `1` for `accelerated`. Run `fallback` on
an alternate renderer and `serve` with resource tracing. Also check package opt-out
on DX11 and test HD-only textures separately.

Frame timing is captured externally per frame over a two-lap window and reduced to mean FPS, the 99th
percentile frame time and 1% low FPS; both laps must fall inside a 2% comparability guard. The gate
itself is the spec's absolute floor of 60 mean FPS on the reference setup - the improvement over
`baseline` is recorded, not gated - plus the image, driver-integrity, resource-serving and fallback
gates. Images are compared against the `fallback` render of the same package, which is the reference
for what the circuit should look like; the mirror is judged on orientation, updates and absence of
geometry leakage. Measurements are machine-specific, so run artifacts stay under
`.local/references/accelerate-rendering/` and only the headline result is recorded under the change's
acceptance task.

## Historical experiments before integration

The following sections describe earlier experiments and measurements.
Their hook plans and intermediate results do not define the current build.

### Engine dispatch table experiment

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

## Package race submission and texture upload correction

A recorded Brands Hatch run forwarded all 3,143,324 attributed submissions. The automatic
selection had settled on a front-end handle before the package geometry file opened. A successful
package geometry open now enables eligibility, and a stock geometry open disables it. The front-end
pointer in the verified executable excludes menu frames. Automatic selection checks each bound
handle against captured textures, while a numeric override restricts submissions to that handle.
Mode changes release device resources immediately and retain CPU uploads for rebuilding views.

The driver ABI uses the second argument of tupdate for mip data and the third for the palette.
Runtime format IDs 3, 4, 6 and 7 denote ARGB1555, RGB565, ARGB8888 and ARGB4444 respectively.
The file-format code in an FSH archive is a different namespace. The loader decodes the top mip
from its format-specific byte length and forwards pages in unsupported formats. ABI reference:
owner-provided NFS5 Enhanced at a6a89826, drivers/dx11/src/formats.h and thrash_exports.cpp,
and src/game/addresses.h for the front-end pointer. The conversion and selection code are
independently authored.

## Historical experiments before single-ASI integration

The early static-world experiments below used the November 27–28 results as
a measurement reference. The integrated renderer instead uses the authorized
prototype described in [renderer provenance](../../../docs/renderer-provenance.md).

- The PresentMon captures for Brands Hatch recorded approximately 16.5 FPS
  initially, 31.5 after the driver-side batching stage, and 41.4 after the
  gathering stage. The later matrix capture reported roughly 39.9/44.1 FPS
  with that toggle off/on; a different projection-stage capture averaged
  34.5 FPS. These were separate captures, not a fully controlled matrix.
- The later reference smoke tests show a different path: stable world-space
  batches queued before gathering, with distinct selections for the front
  and mirror passes. A mirror smoke run kept 1,646 of 9,318 candidate blocks,
  with the pixel checks reporting zero output outside the mirror rectangle.
  The 32-bit 1440p driver smoke run timed 90 frames in 702.9 ms (128 frames/s
  in that harness). Neither an offscreen nor a driver smoke figure proves an
  equivalent rate on a complete lap.
- The loader's December 8 custom rasterization path received already gathered
  and projected geometry. It absorbed 945,741 submissions but issued
  549,624 replacement draws and corrupted materials outside the track.
  Fewer late draws alone do not eliminate early CPU work, and binding any
  captured page does not establish that the object belongs to a circuit.

Use verified static track groups before CPU tessellation/gathering where that
can be proved equivalent. Prepare immutable world-space vertices and indices
once per package version and share those buffers across views, not the camera
or visible set. Only optimize geometry whose ownership, material and complete
replacement have been established. Keep the original route for the cockpit,
cars, sky, effects, and unknown or order-dependent materials. An absent or
invalid geometry mapping, camera, target or draw state means forwarding, not
silently suppressing native output.

The dependency-free bounds test in the shared core uses six homogeneous D3D
clip half-spaces. It rejects a block only if its entire AABB falls outside a
plane, with conservative rounding margin. Unknown bounds cannot be culled.
Main and mirror view transforms must be captured and validated separately
before wiring this into a game pass. This does not yet change the runtime or
define an acceleration sidecar format. Any new sidecar schema requires a
versioned contract coordinated with the editor.

Next evidence gate: establish where to intercept verified static groups before
gathering in the guarded stock DX11 installation, then compare work avoided
and pixel/depth fidelity per pass. Do not enable takeover until the native
fallback, transparency, cockpit, mirror, and timed-lap criteria pass.

Read-only disassembly of the guarded installed executable independently
identified direct calls at 0x0053F72F and 0x0053F90D to 0x00545AD0 and
0x00546E50, respectively. These calls precede the known late mesh emissions,
but their return paths read state from the render object. They are observation
points, not safe bypass points: verify geometry ownership, per-pass camera and
all native side effects before allowing an early skip. No hook is installed.

An opt-in observation build uses PreGatherTrace=1 with AccelerateRendering=0.
It verifies the existing relative-call targets independently, preserves the
original stack, registers and flags, and always tail-jumps to the original
callee. It records counts and bounded opaque argument samples for up to three
minutes; CreateFileA track events tag intervals as stock or package. These
tags are contextual, not object-ownership claims. The observer never dereferences
sampled pointers and never changes the render decision. The x86 ABI smoke test
exercises the same trampoline with sampling both enabled and disabled.

The December 8 live observer armed both sites on Brands Hatch Indy with
native rendering. Site A reached 125,714 calls before the package opened
and 187,174 by the last sample; B saw zero. There was one sampled context
value, identical in both phases (80 and 218 ring samples, respectively).
The first stack word varied across 2 and 18 distinct values respectively,
and several of the later values were on the stack. Neither site nor context
is a package ownership token. A dispatch-site skip would affect native
draws outside the custom track. These are call counts, not frame timings.

Independent inspection of the original executable confirmed earlier gather
loops in both the position and UV paths (0x00449534–0x0044957A and
0x0044999F–0x004499B9), writing to the renderer object's staging buffers
rather than deciding object ownership. The next observation should associate
their native geometry-record input with the decoded package's object pool
and establish the current view separately. Preserve staging writes, flags
and return semantics unless a replacement has already been validated.

The follow-up observer uses the verified .rdata callback slots for native
position and UV gathers, not the shared late mesh dispatcher. A bounded
reporter follows only the descriptor chain these two callbacks use and samples
32 bytes of candidate block data after package geometry opens. Compare the
samples locally with the matching CRP; a unique file match is evidence for
that sampled block, not permission to suppress all package-phase calls.
Unmatched samples can originate in relocated, decoded or otherwise transformed
buffers. No optimization is enabled by this observer. It is not a timing run.

For the reference package, an offline diagnostic walks the original CRP
article table and validates 6,195 position and 6,195 UV stream lengths
against their vertex counts. It checks exact 32-byte stream starts rather
than counting a match in arbitrary file bytes. There are 9,779 distinct
fingerprints at eligible starts and 8,780 appear at just one start before
the information-content and control checks. Known stock track and car CRPs
serve as negative controls; matches shared with a control or multiple starts
are ambiguous. A synthetic trace against the real package and eight controls
exercised both outcomes. This still does not establish a runtime ownership
rule: only a fresh observation can tell whether a live descriptor points to
one of those stream starts, and a match says nothing about the active view.

The December 8 live Brands Hatch Indy run armed both gather callbacks.
There were 62 distinct fingerprints and 64 (record, descriptor, pointer)
samples. The 29 fingerprints unique anywhere in the CRP independently
imply the same file-image base. At that base, 54/64 samples match the
CRP bytes at their exact offsets inside the matching stream type: 27
position-callback samples in position spans, and 27 UV-callback samples in
UV spans. Of those, 41 point inside streams rather than at their first
vertex. The ten other samples are outside the file image and do not occur
in the CRP. A smaller comparison limited to stream starts gives 13 unique
candidates after comparing with 55 stock car and track CRPs. The replay
candidate found separately is not required for this live evidence.

The core reader validates file-relative geometry spans, rejects overlapping
or out-of-bounds intervals, and uses the callback's element type and stride
to reject unknown ranges. A local harness reproduced the 54/10 split using
the real CRP and captured addresses. No fixed runtime base or fingerprints
are built into the reader. A known file-relative span is only one part of
the guard: the current package mapping must be tied to its verified
file handle and retired on unmap/track change. Original-image inspection
shows distinct Win32 mapping and unmapping sites; do not infer lifetime
from the track-open phase. The actual main/mirror camera and target remain
a separate unresolved check. Leave rendering native until those checks
and equivalent replacement draw coverage are available.

A second native-rendering capture with the allocation probe independently
resolved all 52 matching (callback, address, fingerprint) values to a
single committed MEM_MAPPED allocation, at a different base from the
previous run. The same bytes match the reference CRP at offsets relative
to the base returned by VirtualQuery. The ten other values were in two
MEM_PRIVATE allocations and did not match at their allocation-relative
offsets. This confirms that the two classes can be separated in the
observed run; the Win32 memory type alone does not identify a track file
or establish generation/lifetime. The supported runtime path must bind
the view to that specific package's open and retire it on unmap. Do not
reuse a recorded address, or assume a view is still active when only the
last sample matches. Neither pass separation nor FPS was measured here.

### Package-independent mapping lifetime

Construct ownership from the package geometry file resolved by the loader in
this session, not a package name, byte signature, recorded base or number of
articles. A supported package can opt into this lookup without special cases.
Unknown layouts and unverified mappings stay on the original renderer.
The current real benchmark remains Brands Hatch Indy. Exercise switching,
new bounds and address reuse with generated packages now; use a second
detailed in-game package only when one becomes available.

The opt-in observation build follows the executable's CreateFileMappingA,
MapViewOfFile, UnmapViewOfFile and CloseHandle imports and chains each
original call. File and mapping handle tickets distinguish reuse. A complete
zero-offset view is bound to the open package and receives its own generation;
closing either handle does not invalidate the view, while unmapping and
switching packages (or opening stock geometry) revoke it. Correlate a
sample only if its allocation is mapped and its complete sample span is
inside that view. No new render behavior is enabled. Unit tests cover
synthetic package changes and reused bases; a 32-bit Windows test exercises
the exact forwarding wrappers on a real mapped temporary file. The game
must still confirm the import chain and provide current view/pass identity.

The same observation build tags sampled gathers with the most recent
native clip call from the two verified engine sites. Rectangles are kept in
a bounded sequence ring; missing or overwritten entries are not reused.
The wrapper forwards the live dispatch slot and changes no arguments. Run a
single native replay or live check with the mirror enabled: look for
distinct repeated rectangles alongside valid package-view samples. A clip
tag alone does not establish a projection or a render target; no native
work is suppressed on this basis.

December 8 live confirmation: all four native mapping imports, both clip
sites, and both gather callbacks armed. The file layer linked the active
Brands Hatch Indy CRP to one full 47,947,126-byte view. All 36 tagged
position/UV fingerprints matched their exact file offsets and stream
types in the CRP. Of those, 24 had the full-screen rectangle and 12 had
the narrower rear-view rectangle from the established mirror trace.
The 640-by-480 marker also appeared in the package phase but none of the
36 file-matched samples had that tag. Treat it as unclassified, not as a race
camera. This capture validates clip separation and file ownership, not
camera matrices, D3D11 target identity, or a full unmap/switch cycle in the
game. No FPS gain is claimed and no native work was suppressed.

### Transform and render-target evidence

The actual position gather calls the engine transform dispatcher at
0x00540C64 after updating its matrix. The immediately preceding setter
takes the current transform object's +0x108 matrix and the native
dispatcher reads the published pointer. An opt-in probe at that verified
call site collects the raw 16 words together with the first source and
native output record, mode, clip sequence, and mapped CRP offset. Sampling
is bounded, forwards the same cdecl call and preserves its return value
and LastError. This exact matrix may already include model or view
adjustments; do not treat it as a normalized D3D clip matrix without
matching native output and coordinate conventions.

A separate init gate verifies the selected original DX11 renderer and
the five native OMSetRenderTargets instructions before observing them.
Each shim forwards the live COM method, records only opaque IDs and
neither retains nor dereferences interfaces later. The same-thread
binding observed immediately before a transform is emitted only if
unchanged across that transform. It is not a guarantee of the target
at a later draw. A partial driver match or missing binding produces
no target verdict. No renderer is replaced on disk or enabled by the
probes. Validate everything together with one short stock-rendered
Brands Hatch Indy capture with the mirror on.

The first live transform/target run armed all five DX11 binding sites and
the position transform site. All 96 full-viewport samples matched their
source bytes at offsets in the mapped CRP and had the same nonnull
single color/depth binding. Offline multiplication reproduced the first
three native output components within 5.8e-5 world units. The fourth
native component instead multiplied by native Z to approximately 1;
the observed affine matrix's W is not the native output W. Record
coordinate normalization separately rather than feeding this directly
to the D3D frustum test.

The rear-view rectangle appeared in later gather records after the
transform sample cap had already filled. This was an observer bias, not
evidence that the mirror has no transform. Use independent bounded
quotas per observed rectangle, not fixed resolution, to keep space for a
late view. The unit test exhausts the full-view budget before adding
mirror samples. Do not mark the mirror transform or its target verified
until a new sample set actually contains them.

The quota-corrected live run yielded 16 independent epochs for each view
on the same original driver. All 32 inputs matched exact tracked CRP
offsets; complete position streams also fit the recorded native counts
(783 main-view vertices, 611 mirror vertices). The first vertex of each
call matches the affine transform within 4.5e-5 (main) and 3.7e-5
(mirror). Native Z times the fourth output is within 5.2e-8 of one in
both views. All samples saw the same nonnull single color/depth binding;
view separation must use camera state and clip, not just target identity.
This only establishes the binding during the sampled transform.

Disassembly of the independently examined original game gives the
native meaning: requested mode 0x20B resolved to 0x10B in all 32 records.
The selected native transform publishes affine XYZ, computes reciprocal
depth and emits per-vertex outcodes. In that effective mode the helper
at 0x005B05C0 compares magnitudes against view Z for the four side planes
and reads the two depth thresholds separately. The position-gather caller
then merges the outcodes before its gather and clip stages, so a native
equivalent must preserve state as well as coordinates. Do not equate that
fourth field with homogeneous clip W or treat the affine matrix as the
final screen projection.

An offline replay of these exact CRP spans tested conservative AABB
rejection on the four native side planes only. Before any depth test it
could discard 1 of 16 sampled main-view spans (86 of 783 vertices) and 0
of 16 mirror spans. These are capped diagnostic samples, not a population
estimate or an FPS measurement. They do not justify making early culling
the sole optimization. Compare time spent in native gathering/triangle
preparation and in driver submission before choosing which work to skip.
The native paths remain untouched.

### Native CPU timing before selecting an optimization

The optional NativeMeshProfile mode times both exact dispatcher-to-mesh
calls at 0x0053F72F and 0x0053F90D and their matching drawtrimesh calls.
A good run measures the two groups independently, including candidate
blocks that never draw. The parent total is inclusive; subtract only
the nested draw call sampled in that parent. The residual contains
gather, clipping, sorting and other CPU-side calls (including material
state), not just vertex transformation. Driver time here is synchronous
call latency, not GPU execution. Record interval page flips as context,
not as an FPS acceptance benchmark. Call-site volume, not guessed mesh
ownership, defines the coverage; native paths using other sites are not
included. Label intervals after package open, not guaranteed race-only.
Discard samples that span package generation changes, select a stable
driving interval, and report missing sites or dropped records.

The sampler keeps the original driver/dispatch and performs no draw
replacement. Use it with acceleration and material trace disabled; it
takes priority over the detailed pre-gather trace. After capture, turn
it off for the normal performance acceptance procedure.

The first 32-second driving capture armed both parent sites but sampled
only the 0x00545AD0 family: 840 calls, 733 us inclusive, 248 us within the
driver call. At the nominal 1/64 selection rate the measured family
accounts for roughly 47 ms across the entire capture, not per frame.
The selected flip site was reached only four times during the load and
not on the driving interval. Neither the 34% nested ratio nor the
wall-clock estimate is representative of the whole frame.

The revised probe includes all six matched triangle family entries,
their eight triangle/strip dispatches and all six executable page-flip
call sites, with flip counters separated by static site. Count exact
sampled-family draw-call coverage, and log any family with draws but no
correlated timing samples. The separate line primitive branch and any
driver-internal presents still fall outside this scope. The timed
capture must identify which routes are active before reporting a frame
budget; the test does not alter draw state or enable acceleration.

The wider live capture did resolve attribution. In the 30 seconds ending
at 54.02 s, family 4 (native 0x00543AE0) accounted for 5,179,927 exact
draw calls, about 173,000/s. For 81,729 sampled parents, 223.777 ms of
348.251 ms (64.3%) was within the DX11 draw entry, with zero dropped
samples. The Enhanced log confirms original dx11z was loaded. The six
executable flip sites still did not observe the race's presentation;
use the swap chain or an independent PresentMon capture for frame
timings. The ratio is not a GPU measurement or a fraction of all frame
work.

The original driver already queues triangles: RVA 0x6792 iterates one
triangle at a time, checking/reserving capacity through RVA 0x425F and
converting all three corners before appending. Combining engine calls at
the outer API would not remove those inner operations. Preserve the
native texture, fog, clip, depth and ordering code. An independently
implemented test-only queue model now computes how many triangles can
fit before the next native reservation boundary (16,384 vertices,
49,152 indices); malformed, dirty or changed state refuses. It matches
the per-triangle capacity check for both independent limits. This is
only a candidate: measure time/hit rate of the reserve and conversion
stages and confirm batch state/lifetime before skipping anything.

Offline cost check: a separate i686 process loaded the SHA-256-verified
original driver from staging without starting the game. It exercised the
real reserve function only on a caller-owned, clean, sufficiently large
queue, alternating with an identical-ABI no-op. Across nine rounds the
median incremental no-flush check was 1.14 ns per triangle (0.68–1.25 ns).
This does not measure expensive flushes. The native mesh-append routine
on the same scratch setup took about 40–47 ns per triangle without table
fog and 75–82 ns with fog. Skip the reserve-only optimization as the
leading candidate for the no-flush case.

The test-only append model now has a stronger candidate: for indexed
32- and 40-byte layouts, it matches all emitted vertex words and indices
from the actual DLL on synthetic queues, including changed depth bias,
forced diffuse color, two UV sets, table fog and values straddling fog
rounding boundaries. Batches of 8 and 24 took about 6–11 ns per triangle
versus 40–79 ns in the native no-flush path (about 6.6–7.4x in this
microbenchmark only); single-triangle cases also improved. No actual
flushes, game frame timing or GPU comparisons are included. Before a live
replacement, use bounded shadow comparisons of the real queue, verify
state and rounding on the render thread, and preserve native fallbacks
for all boundaries and exceptional numeric inputs.

Opt-in NativeAppendShadow compares real submissions without changing
driver output. The engine init hook accepts only the original DX11
exports and verified append/reserve/vertex code anchors; the sole
renderer patch redirects the known triangle export's append call to a
forwarding wrapper. It samples roughly once every 4,096 calls after a
package CRP opens, stops at 1,536 attempts or 180 seconds, and calls the
original function exactly once even when a sample is rejected. Compare
only indexed calls that use contiguous triples and stay on the same
clean triangle-list queue (driver internal topology id 1) with verified
space in both allocations. Compare only when the two pointers advance
by the exact expected spans and the queue identity/lifetime is stable
across the call. Log aggregate matches and exclusions for stride and
fog, not copied geometry. No GPU methods are added. This is diagnostic
parity, not a frame-time benchmark; other diagnostic modes are
disabled when the comparison is active.

The optional isolated Windows x86 integration test uses the
SHA-256-verified reference DLL, installs the same call-site guard,
exercises the forwarding wrapper with a scratch object, compares its
writes and confirms the same verified hook survives reinitialization.
The actual track, frame and mirror are not part of this test.

The Brands Hatch Indy shadow run recorded 1,536 attempts. All 549
eligible calls matched byte-for-byte, across 111,696 corners and up to
90 triangles per call, exclusively in the 32-byte/no-table-fog mode.
985 calls hit the native queue/state boundary and two were outside the
sample shape; neither group is covered by this parity result.

NativeAppendFast is a separate, default-off experiment restricted to
that observed mode, with the original driver file fingerprint, exports
and instruction guards unchanged. It replaces only a complete append
on the owning thread to an already-open clean triangle-list queue;
unsupported state, fog, size, source layout, overlap or capacity
always forwards exactly once. It preserves the native draw order,
flush/material/texture operations and GPU bindings. The isolated test
against the original DLL confirms exact writes and no partial queue
mutation on rejection. No live image correctness or frame improvement
is assumed until measured.

Experimental fast-append run: the owner observed 15–30 FPS. The end
of the log shows 2,670,024 experimental appends and 4,432,804 native
fallbacks (37.6% experimental), with 181,519,272 triangles through
the experimental path. This proves activation, not an FPS delta;
the experiment still misses the 60 FPS target. No visual parity
conclusion was reported. The CRP contains 6,195 articles and 4,033,485
primitive corner entries; 3,955,350 (98.1%) belong to the imported
circuit model, a substantially larger workload than improving a
single append loop can eliminate.

NativeAppendAB is a default-off local experiment for separating the
effect of this optimization from route and settings. The verified
DX11 insn sequence at RVA 0x8910 is the dispatch of the actual
swap-chain Present. The wrapper forwards identical interface,
interval, flags and HRESULT, observes only successful non-test
presents, and logs paired five-second stock/fast windows after
four seconds warmup. Discard intervals across phase switches,
and reset on a new package generation or swap-chain identity.
It measures cadence of submitted frames, not GPU/display time.
The tests verify the exact driver site, forwarding and the switch
boundary. Compare several windows rather than one lucky corner.
The paired build has not yet been used in-game.

### Indexed source and join to the live transform

Independent inspection of the local test package showed that a PR tail
contains two separately indexed byte arrays, not packed 16-bit indices.
Each supported primitive references a position slice, a UV slice and a
per-corner diffuse slice within its article. The four-stream variant
also references normals; this experiment does not establish lighting
equivalence. The slice offsets, lengths, all individual indices and
finite positions/UVs are validated before producing an indexed group.
The utility does not participate in rendering.

On the reference fixture the x86 round-trip test decodes all 19,823
groups. Re-expanding 877,417 group-local position/UV/diffuse tuples
via the index buffer reproduces all 4,033,485 original corner references
in order. This reduces unique vertex inputs by 78.25%, not the actual
number of triangles or a measured frame-time improvement. 1,318,240 of
1,344,495 source triangles have a matching opposite winding within
their group, using all three corner keys. Keep both windings, primitive
order and seams. Removing them without knowing culling, blending and
depth state is not a valid optimization.

An offline join of the earlier verified transform capture to the
reference package, keyed by complete position-span offset and count,
found a unique group for all 32 sampled transforms (16 main viewport,
16 mirror). These groups contain 4,008 and 2,892 source corners
respectively. This links file data to native inputs, not to final
render submissions; require independently verified view, material,
fog, clipping, lifetime and output before replacing any native work.

The test renderer now submits the verified static group index stream
with one projection per distinct corner and a separate projection for
each view. A 32-bit D3D11 WARP comparison against explicitly expanded
geometry matches every color pixel for both the main and mirrored view
with distinct scissors, a foreground occluder, fog, blended and cutout
passes, opposite windings, and UV/color seams. This validates only
the indexed submission given the same input vertices, not parity with
the game's transform, native raster state, or an in-game improvement.

The opt-in native append shadow also counts distinct complete packed
vertex records, by stride/fog mode, after verifying the native buffer
and indices. This checks how much sharing survives the game's
transforms and clipping; the package-level ratio is not assumed to
survive. The counter has not been run in a game session yet.

Live shadow run (installed diagnostic build, unchanged original draw):
1,437 sampled attempts between startup and 54 s; 530 verified clean
submissions, 906 queue-boundary skips and one shape skip. All verified
submissions use one UV pair and no table fog. The 106,422 native packed
corner records contain 20,773 distinct records when counted separately
per invocation (80.48% redundant). The observed two-second windows
range from approximately 77.6% to 82.6%. This is evidence after native
clipping and packing, not coverage of all draws or a measured speedup.
Retain existing index order and both windings. The bounded test-only
candidate confirms byte-exact remapping, including collisions, with a
native fallback on any uncertain state. Before enabling it, verify
that the native flush uses separate vertex/index counts, then measure
compaction cost and full-frame cadence on the expected driver.

The independently disassembled native DX11 flush at 0x6cc5 computes
(vertex_end - vertex_start)/40 and (index_end - index_start)/2
separately. A SHA-pinned 32-bit isolated execution test exercises the
original flush instructions with mock D3D11 Map/Unmap/DrawIndexed
and the state-binding helper bypassed. For three 4v/9i, 3v/3i and
3v/6i submissions it uploads the expected bytes and invokes
DrawIndexed(9,0,0), DrawIndexed(3,9,4), and DrawIndexed(6,12,7).
This proves independent counters and offsets, not full runtime
fidelity.

The post-transform hash prototype is not a good next executable:
an optimized x86 CPU-only synthetic test gives ~44.7–82.5 ns/triangle
with packing plus a second hash pass versus ~7.7–12.8 ns for plain
packing. This is not a complete GPU/FPS comparison, but the added
CPU cost can outweigh the upload reduction. Do not deploy it.
Instead prepare the validated package group/index before the render
thread, and match the full source slice under the verified mapping
generation. PackageGroups now provides that lookup and validates
actual package-relative stream ownership; the reference test decodes
the complete fixture through it.

Pre-gather diagnostics now attach the static group to bounded native
transform samples in the existing trace worker. The worker snapshots
at most one 64 MiB verified CRP view at a time, verifies the mapping
generation before/after copying, and joins only an exact position
span whose observed source bytes agree. The render thread performs
no package parsing, extra draws, or suppression. A mismatched,
retired, shared, or unsupported view yields no group association.
Live parity still needs a same-submission match of the material and
triangle stream, not just of the position input.

Extended the opt-in pre-gather trace to correlate the dominant native
parent at dispatch site 0x53f70f with its original slot call at
0x5449fa. A thread-local scope accepts exactly one child draw in the
same clip epoch and verifies both staging pointers against that
parent's native object. It records file-relative mapped operand
addresses, first source records, parent args, the engine's material
descriptor, triangle count, and the observed target binding. The
descriptor is not proof of actual complete D3D material state.
Unrecognized mappings, nested scopes and guard failures cannot
authorize any replacement. Both native calls always run.

Live main-view run: all 96 independently observed native parent/draw
pairs identify distinct package primitives through two exact offsets
and byte witnesses. Parent operand A is the DF (corner diffuse)
slice, not position. Operand C is UV. The join yielded 86 exact
corner counts and 10 smaller native outputs, consistent with the
native clipping/filtering path. The transform trace separately
identified 16 main and 16 mirror groups. The bounded draw trace
spent its entire quota on the main pass: no equivalent mirror
draw-path claim is made. A nonzero captured engine material descriptor
is an observation, not verification of the full D3D material state.
Add a package-local DF+UV lookup and refuse shared or clipped keys.
Even an exact count is not proof of ordered equality: the test-only
candidate verifies each complete packed vertex against its precomputed
representative and rejects unknown native index order before any write.

The precomputed remap candidate now emits the driver's 40-byte queue
vertices and unchanged ordered index stream after byte-for-byte
validation of the original 32-byte staging rows, with exact capacity
checks and no writes on refusal. The isolated test of the original
DX11 flush uses the candidate's actual 4-vertex/9-index output for the
first submission and confirms the existing DrawIndexed offsets and
copied bytes. An optimized CPU-only synthetic test with 36–282 input
corners, approximately the recorded reuse density, takes 8.76–10.07
ns per triangle alongside 10.09–12.69 ns for the uncompressed Rust
model in paired windows (about 10–22% less CPU packing time).
This is a stage microbenchmark on generated input, not a comparison
against hardware frames. The new path remains test-only.

The opt-in live observer now samples complete staging rows and corner
order for the verified one-UV engine layout, with bounded capture per
clip rectangle. It checks matching diffuse and UV witnesses against the
same mapped package generation, compares re-expanded compact output to
the original append model on the reporter, and logs eligible corner
and vertex counts. It does not submit the compact vertices or change
driver state. The live base/fast Present benchmark measures the
separate native append optimization, not the compact candidate.
Do not infer pixel parity or performance from a matching shadow row.

The saved Brands Hatch replay produced twelve five-second Present
windows. Early windows ranged from 32.81 to 238.55 submissions/s
across different replay segments and cannot establish a mode effect.
Late adjacent low-rate windows 8-11: stock 14.06 and 14.00/s,
fast 16.98 and 16.95/s; corresponding p95s 83.73/84.01 ms and
70.67/71.07 ms. These are adjacent scenes, not matched replay positions
or a capture of displayed frames; do not treat the difference as a
controlled causal estimate or the 60 FPS acceptance result. The
fast hook handled 2,369,671 draws in its gated windows. The
append benchmark takes precedence over PreGatherTrace at startup
(they share the engine init call site for driver-specific hooks),
so there are no compact parity samples in that log. The installation
was returned to observation-only after collecting the benchmark.

The owner identified a separate working in-game reference installation
and reported 100-200 FPS from its on-screen counter. Read-only
comparison: the reference and current installations have byte-identical
Porsche.exe, Enhanced ASI, and Brands Hatch CRP (47,947,126 bytes).
The reference uses a different DX11 driver that logs experimental
triangle batching, an additional ASI and an additional renderer DLL.
Its historical in-game log records geometry queued before gathering
and actual batches. It is not equivalent to the isolated harness,
nor to our late append A/B. The currently saved replays are for
different circuits (Coastal in reference, Brands Hatch in current),
so do not time the two installations using their default saved replays
as a matched comparison. Use the reference as black-box evidence
only: do not copy binaries, source, or implementation structure into
the independent loader. Neither installation was changed during this
comparison.

The owner confirmed the reference at 100+ FPS during a live Brands
Hatch race, with in-session rendering mode switching. The Dec 9
reference capture contains separate counters for the original and Rust
modes. Its last sample records 2,075 accelerated frames at a logged
mean 5.538 ms and 1,369 original frames at 9.538 ms; these cumulative
counters do not cover matched camera positions and do not imply a
controlled speedup ratio. The original measurements in the current
loader remain a separate experiment. Any required driver changes in
this project must be validated in memory, leaving the installed
driver DLL untouched, with the original rendering path as fallback.

The independent static path now materializes a bounded immutable
world-space vertex and index image from the validated package. It
preserves the source words and native corner order, with a separate
range per unambiguous draw and an exact mapping-generation check.
Groups requiring the unverified normal-stream lighting path are not
candidates. On the captured Brands Hatch file, the supported layout
contains 18,637 groups, 3,955,350 ordered corners and 799,932 vertices
(30,308,796 bytes across both buffers). A 32-bit D3D11 WARP test
uploaded the actual package buffers as immutable vertex and index
resources and read both back byte for byte. This proves the package
and upload stage only: no game draw suppression or FPS gain yet.
A live path must still identify the current camera, target and native
material state and demonstrate main/mirror color and depth parity.

The installed stock driver's visible shader contract distinguishes
screen coverage from interpolation: it uses the reciprocal depth
component to reconstruct homogeneous weight. The alternate shader
previously hardcoded unit weight, making UV, tint and fog affine
when native interpolation is perspective-correct. Correct the
homogeneous position without changing post-divide screen position
or depth. The independent CPU rasterizer weights varyings by reciprocal
depth but leaves screen-space depth linear. The WARP regression
uses nonuniform weights, textures, fog, and overlapping geometry in
a main and reflected view, and distinguishes the former affine
output. This isolates an existing fidelity defect; it does not
prove full stock-driver pixel parity or enable early replacement.

The Dec 9 live race supplied 22 straight-through groups (2,946 main
and 1,350 mirror corners). All sampled UV/diffuse words matched
the package and the largest screen X/Y error was under 0.002 pixel.
Ten further draws did not match the whole source corner count and
remain native. The earlier witness formula was wrong for depth:
screen depth is scale plus the depth coefficient times reciprocal
eye Z, plus the separate offset. The corrected relation matches the
first captured corner in all 22 groups within 6e-8 in depth; the
capture did not retain all 4,296 depth values for an offline comparison.
The independent clip-row implementation now feeds a WARP vertex
shader from immutable world-space storage. It matches the equivalent
pre-transformed textured triangle in separate main and reflected
views. This does not yet demonstrate the game's live material/clip
parity, skip any stock work, or establish FPS. The installed trace
build is unchanged; the production driver DLL was not replaced.

A second live race verified the corrected depth relation across all
4,920 sampled corners in 23 exact groups (14 main and 9 mirror;
2,994 and 1,926 corners respectively). Source UV/diffuse words all
matched; maximum X/Y error was 0.00334/0.000363 pixels, depth
8.73e-8, and reciprocal depth 2.46e-8. Nine partial or unmatched
draws were left to stock. This is projection evidence, not visual
or performance acceptance. A separate bounded witness reads the
verified stock driver's pending depth bias, diffuse override, UV
layout, fog and dirty flag at the native submission boundary.
Neither this witness nor a clean flag establishes the bound D3D
material state, and neither changes native draws.

The next live run captured 32 driver vertex-state samples, 16 per
view. All used zero additional depth bias, one UV, no color
override, no vertex fog and no pending texture update. Both views
used the same context and target pair; their engine clip rectangles
differed. Twenty-one draws matched a complete package group; eleven
did not. These results narrow the first substitution candidate but
do not establish pixel-shader, sampler, raster, depth or blend
bindings at actual submission. Never infer the camera from the
color/depth target pair alone.

The straight-through box proof is now distinct from culling: all
six plane lower bounds must clear the roundoff margins. Touching,
crossing and uncertain boxes are not straight-through candidates.
The synthetic D3D11 test exercises a reflected view with a scissor
in full-target coordinates, checks that the scissor actually cuts
visible geometry, and compares against the cropped CPU-staged
reference. An already bound pixel material is consumed by the
world-space indexed path; the test checks that its texture and
rasterizer binding survive that draw. This is not a stock-material
capture or game integration.

An early bypass must also replace native side effects. In the
independently examined original x86 executable, the parent at
00543AE0 compares and can update the three per-stream cache words
(+08/+0C/+10) before touching vertex storage. The path ending in
the observed slot call at 005449FA can write layout state and call
the engine's pending material update before submitting, then
retains only the low three bits of +117E4. A whole-parent return
would skip these effects. Preserve them in native order or leave
that scope native; a projection match is not authorization to
return early from the parent.

The stock DX11 material stage consumes a secondary color, packed
UVs, post-divide depth and eye-space depth. The earlier custom
pixel shader uses a different set of vertex outputs and cannot
stand in for that contract. An independent world-space vertex
adapter now supplies those slots for a single-UV, positive-W,
zero-secondary test subset; a synthetic WARP consumer verifies the
layout, including channel order and both depth quantities. This
does not run the stock pixel shader or prove that the sampled game
material uses a zero secondary value. The next projection capture
records actual secondary words; uncertain groups remain native.

The original driver's embedded scene shaders were exercised directly
from the local SHA-256-verified reference binary on WARP. With its
pixel shader, texture modulation and alpha test held constant,
substituting only our world-space vertex stage matched the original
projected-vertex route within a two-pixel tolerance in both views.
This tests a single-UV, zero-secondary material fixture, not all
in-game materials.

The probe at the verified stock driver's DrawIndexed call keeps
the native stdcall arguments and driver ownership intact. It reads
the actual bound GPU state while the context is live; interface
references are released before returning and no state setters are
called. Sampled engine submissions can be associated with that flush
only if the native queue advances by their complete vertex and index
counts without an intervening submission, and the flush still
contains their first position bytes at the expected offset. Untagged
GPU rows are not proof of package ownership. Diagnostic only: this
does not reorder, replace or suppress native rendering.

The Dec 9 gameplay trace matched 23 queue entries to GPU draws
across the main and mirror rectangles; 17 were also exact package
groups. Six exact groups filled a complete draw (five main, one
mirror). The GPU used the same target, viewport and pixel shader
for both views, with distinct rasterizer bindings and changing page
resources. The sampled 21 full projections all had zero secondary
vertex color. Mixed batches are normal and are not substitution
candidates in the first visual proof.

The opt-in StockVertexPreview (off by default and only behind
PreGatherTrace) can substitute a whole matched DrawIndexed command
one time per observed rectangle, at most four times. It rechecks
all staged vertex and native index bytes, exact current mapping,
clip/target identity, logical viewport and triangle topology.
Resources are acquired before any bind; all modified IA/VS state is
restored and pixel material and command position are preserved.
The original gather, dynamic upload, and native queue bookkeeping
still execute. This is a material/order correctness experiment,
not an FPS optimization or a replacement for the acceptance run.

The owner reported a normal picture during the opt-in preview. The
session log confirms that substitution was active: one complete
216-index main-view draw and one complete 252-index mirror draw
were replaced on the unchanged stock DLL. This does not establish
full pixel parity or a frame-time change.

A separate opt-in mode, StockVertexBeforeAppend, moves this visual
trial to the already verified engine draw slot. It enters only
with an exactly empty native queue and the established single-UV,
zero-secondary data; the stock driver's own material binder runs,
then target/clip and empty queue identity are verified again. A
successful replacement does not invoke stock append and does not
write or upload its expanded native buffer. Failed checks call the
original function. The earlier CPU transform and staging still
occur, and allocations and evidence capture make this preview
unsuitable for judging FPS. Both mode flags default off.

The next Brands Hatch drive confirmed the before-append path: one
252-index main draw and one 54-index mirror draw skipped the stock
append and expanded upload (12,852 payload bytes in total). The owner
reported no picture issues. This is a bounded proof, not a frame-time
result.

The preview now keeps immutable geometry, index buffers, and shader
objects resident once per device and prepared mapping. Each draw uses
the existing group offsets rather than allocating and uploading group
geometry again. A small dynamic constant buffer is written only when
the complete camera rows change. The stock-material fixture checks
non-zero base vertex/first index and reuses the same GPU resources on
repeat submission; native state restoration remains checked.
A larger bounded before-append trial allows up to 32 successful
substitutions per rectangle. The original CPU gather is still active.

The resident-buffer driving test uploaded only one 30,308,796-byte
geometry image and bypassed expanded writes for 63 sampled submissions
(32 main and 31 mirror, 12,456 corners, 523,152 bytes). The owner
still reported poor FPS. Only the capped samples used the new route;
the long native sequence and all CPU vertex preparation remained
active. This does not support a performance conclusion either way.

The next design boundary is before the native group prepares its
staging arrays. A shadow forecast checks exact mapped source identity
and whether the complete group box is strictly inside the current
view's absolute clip rectangle. It records the expected corner count
before the group runs, alongside what the native route actually emits;
the forecast never skips work. The ordered-run planner is independent
of native pointers: it rebases local indices into the resident image
and combines only consecutive compatible commands. A material, view,
target, capacity or native fallback barrier drains earlier commands
before continuing. It is not yet a live batching path.

On WARP the stock pixel shader also produced byte-identical images
when two ordered, overlapping blended draws with one material were
combined into one indexed submission, compared with two submissions
against the same already resident vertices. The probes check both
camera variants. This tests that particular ordered run: it does not
authorize moving across a material, target, or native draw boundary.
After the owner's FPS feedback the installed game was returned to
its normal rendering configuration, with the three diagnostic
switches disabled.

The observation build now classifies uniquely identified groups as fully
inside, wholly outside, or crossing the current view volume before the
native group emitter runs. It reports separately per view rectangle
whether the observed native call emitted the expected complete count,
a different count, or nothing at the verified draw site. A missing call
at this site is not proof that no other path drew the group. Changes to
the pass epoch or bound target invalidate the comparison. The world
data is prepared even when visual preview is off, without serializing
GPU upload buffers. The forecaster is diagnostic only and never suppresses
the native renderer.

The stock position callback already transforms the source block and
publishes per-view flags before the sampled group emitter. It must not
be confused with the emitter's later expansion and index staging.
Skipping only emitter staging would still pay this earlier transform.
The first live forecast will establish safe coverage at the emitter;
moving earlier than the position callback also requires proving that
the downstream code does not consume any skipped scratch state.

The observation-only drive on Brands Hatch compared 839 full-count
forecasts for the main view and 315 for the mirror, with no count
mismatches. Fourteen sampled groups intersected or touched a view
boundary (8 main, 6 mirror); they remain native. No wholly exterior
groups were sampled at this entry, consistent with work already done
upstream. The sample is restricted to matched source pairs and guarded
driver state; it is not overall coverage, proof of pixel equivalence, or
an FPS measurement.

The forecast can resolve both source offsets in a single non-blocking
lookup of the live mapping. It does not read or dereference either game
pointer. The detailed trace retains the previous byte checks and
compares both lookups. A 32-bit Windows observation test verifies that
the paired lookup agrees before unmap and refuses after it. On one
100,000-pair microbenchmark, the previous detail lookup took about
161 ms and the offsets-only lookup under 1 ms; this tests only lookup,
not projection, rendering or overall frame time. Prepared resident data
now uses one sorted compact index of unambiguous source pairs; the
expanded parser representation is dropped after preparation.

An opt-in native SIMD experiment leaves the original material, order, index
generation, driver, and submission path in place. It only replaces the
straight-through screen-coordinate loop in the verified one-UV engine
branch. The original loop continues for unsupported floating-point control,
layout, or coefficients. Data outside the safe SIMD exponent envelope uses
the x87 formula. Before changing the first real staging block in either
precision mode, the build compares all rows on private scratch copies; only
an exact match permits the splice to project live vertices. The assembly
splice checks its original instruction and both continuation anchors.
The 32-bit offline tests compare X/Y/Z and preserved attributes bit-for-bit
in both camera configurations and precision modes. A microbench on
252-vertex groups includes the per-vertex guard, but excludes the engine
splice overhead and other render work. It is not game FPS.

The first live SIMD build activated with 53-bit x87 precision but regressed
image quality, and the owner did not report improved FPS. The installed
ASI and INI were rolled back; the stock driver was never replaced. Root
cause: the original computes Z as ((eyeZ * scaleZ) + offsetZ) * rhw + bias,
whereas the first candidate and its hand-written comparison both applied
offsetZ after multiplying by rhw. The correction passes a headless test
against the byte-verified, unmodified projection loop extracted from the
local reference executable, with both precision modes and both view
orientations. The corrected build has not been installed or accepted in a
live run. The native-binary loop timings are microbenchmarks only.
