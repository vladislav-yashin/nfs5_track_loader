# Custom track rendering acceptance procedure

A fixed, human-run procedure that decides whether a build satisfies the `custom-track-rendering`
requirements: DX11 acceleration through the loader's ASI with the original driver, correct main and
rear-view rendering, the reference frame rate over two laps, and the compatibility fallback.

Every step is performed by hand on an installed game. The procedure starts no game process itself and
no part of it is automated by the repository.

## Preconditions

- A **copy** of the Enhanced installation is used, never the fixture installation and never the stock
  assets. The copy is disposable and is recreated from the fixture before the first run of a session.
- The build under test is `dist/nfs5_custom_tracks.asi`, built from the commit being accepted, and is
  copied next to `Porsche.exe` in that copy.
- The reference package is present in `<copy>/CustomTracks/` and passes the contract check:
  `cargo run -p nfs5-custom-tracks-cli -- check <copy>/CustomTracks --game <copy>` exits `0`.
- `FEData/Data/nfs5.trk`, `SaveData/nfs5.trk`, the locale files, every `GameData/Track` file and the
  renderer DLL are hashed before the runs and after the last run (see gate P4).

## Fixed reference setup

### Reference package

The reference circuit is **Brands Hatch Indy**, installed as `CustomTracks/brands_hatch_indy/`
(manifest `id` `brands_hatch_indy`, display name `Brands Hatch Indy`), from an authorized package for
the installation. When no authorized package is available, a representative detailed circuit is used
instead and its identity is recorded with the results; the delta spec allows that equivalent.

The package is pinned before measuring so that two runs are comparable:

- the manifest `id` and `version`,
- the SHA-256 of every file in the package directory,
- the exact file list.

The tracked example under `examples/CustomTracks/brands_hatch_indy` has placeholder resources and is
not a reference package.

The fallback side of the matrix uses the same directory with the acceleration data absent, which is
the state of every schema-1 package today, and additionally the alternate renderer.

### Machine and driver

One machine, one GPU, one driver version for the whole matrix. A driver or OS display change voids the
comparison: re-run both the baseline and the accelerated run.

Recorded once per session, verbatim:

| Item | Value |
| --- | --- |
| CPU, GPU, RAM | model strings |
| GPU driver | version and date as reported by the driver |
| OS build | full version |
| Display | resolution, colour depth, refresh rate |
| VSync / frame limiter | on or off, and the value |
| Background load | overlays, recorders, browsers, antivirus scan state |

### Game and loader settings

- Renderer: Enhanced on DX11 with the **original `dx11z.dll`** for the primary runs. No replacement
  driver is installed, renamed or registered at any point.
- Video settings: resolution from the table above, and the detail, texture, effects and mirror
  settings as the game displays them. The mirror is **enabled**. Values are copied into the run
  record; they are not changed between runs.
- `nfs5_custom_tracks.ini` next to `Porsche.exe`:
  - `Enabled = 1`, `InjectCatalogue = 1` for every run;
  - `AccelerateRendering = 0` for the native baseline and `1` for explicit
    experimental runs (including fallback tests); it is off by default;
  - `MaterialTrace = 0` for all timing runs; capture material diagnostics
    separately so synchronous trace writes do not affect the comparison;
  - `LogLevel = 2` for the timing runs, because `LogLevel = 0` writes one line per track resource
    request and distorts frame timing;
  - `LogLevel = 0` only for the separate validation pass that checks resource serving.
- One game session per run. The log file `nfs5_custom_tracks.log` is copied out and cleared between
  runs so each run directory holds exactly one session log.

### Arming evidence

A run only counts as an accelerated run if the session log says the takeover armed. These lines, in
this order, are what to look for in `nfs5_custom_tracks.log` before reading any frame number:

- `arm gate installed at 0x005758C3` and `arm gate installed at 0x004A53AF` - this build reached the
  engine's own `init@0` and `pageflip@0` call sites. An `the arm gate at ... is unavailable` line
  instead means the image differs from the one the loader was verified against, and the import watch
  is the only path left.
- `dispatch table rewritten for 'dx11z.dll' at ...` - the module that owns the table, how many of the
  36 slots reproduced its exports, how many were forwarded through another module, and how many
  entries were replaced. NFS5 Enhanced legitimately wraps five slots, so a correct run reports about
  31 matches and five forwarded thunks, each named on its own line (`holds a foreign thunk at ...;
  forwarding through it`). The absence of the rewrite line, with an
  `acceleration is not armed: ...` line, names the reason: an unresolved table, an unidentified owner,
  a table that is not the plug-in's, or an entry this build replaces that is neither the plug-in's
  export nor inside any loaded module.
- `device capture:` with a feature level and buffer format, ending in `(through
  D3D11CreateDevice)` for this driver - the plug-in's device was captured. With this
  route the plug-in keeps its swap chain, so `target format` reads `0x00` and the
  pipeline line says so; that is expected, not a failure. If the `d3d11.dll` import
  the build hooked was never called, no such line appears, and the trace log holds
  one line per imported library so the cause is visible.
- `logical frame 640x480 in window ...` and `absorbed vertices map through the
  engine's frame` - the engine's own screen size, sampled on the first flip after it
  is stated. A `setvideomode(mode ...)` trace line says a mode change was announced;
  the size itself never comes from that call's arguments.
- `acceleration is active: the first absorbed submission ...` - geometry is being batched for this
  build's own pipeline, not only installed.
- `frame counters: N bucket(s), M draw(s), ... absorbed triangle(s), ... forwarded` once a second at
  `LogLevel = 0` - the frame-level confirmation.
- `draw shims: total=... attributed=... known_page=... absorbed=... forwarded=...`, `draw slots: ...`
  and, when there are any, `attribution misses: <address>x<count>, ...` in the same second - where the
  geometry actually went. A run that shows no absorption is read from these three lines: `total=0`
  means the geometry never reached the two entries this build holds, `attributed=0` with `total>0`
  means the caller list is short and the miss line names the addresses, `known_page=0` with
  `attributed>0` means the active race, configured page filter or captured texture did not match, and `absorbed=0` with `known_page>0`
  means the submission itself was refused (stride, span or pipeline).

### Car, route and laps

- One car from the installation roster, fixed for the whole matrix, no opponents, no traffic, dry
  weather.
- Forward direction, from the packaged forward start scene.
- Measured window: from the first crossing of the start/finish line to the crossing that ends the
  second completed lap. An earlier out-lap is allowed and is not measured.

## Run matrix

Each run is a separate session in the same installation copy, in this order:

| Run | Renderer | Acceleration data | Purpose |
| --- | --- | --- | --- |
| `baseline` | DX11, original driver | absent | frame timing and images of the original rendering path |
| `accelerated` | DX11, original driver | present | frame timing and images of the accelerated path |
| `fallback` | alternate supported renderer | present | game rendering is preserved, circuit still listed and playable |
| `serve` | DX11, original driver | present | `LogLevel = 0` trace of the resources the engine requests |

The `fallback` run also covers the second fallback trigger: with acceleration data absent, the circuit
must render exactly as the `baseline` run does.

## Frame timing

### Method

Frame timing is captured externally, not from a video recording and not from an in-game counter:

1. Start the capture before the first start/finish crossing, for the process `Porsche.exe`, with a
   present monitor that writes one row per present to CSV (PresentMon is the reference; an equivalent
   present-timing recorder that logs per-frame present timestamps is acceptable). No frame limitation
   is applied by the capture tool.
2. Drive the two laps. Stop the capture after the second crossing.
3. Save the CSV as `frames.csv` and record the two lap times shown by the game after the run.

A video capture is not a measurement: its frame count reflects the recorder, not the game.

### Derived values

Computed over the measured window only, for each timed run:

- **Mean FPS** = presented frames / window duration in seconds. This is the headline number.
- **99th percentile frame time** and **1% low FPS** = `1000 / p99 frame time`.
- **Lap times** for both laps, from the game's after-race display.
- **Improvement** = accelerated mean FPS / baseline mean FPS.

### Comparability guard

The two laps must be comparable before any number is used: the slower lap may be at most **2%** slower
than the faster one, and both laps must be clean (no reset, no off-track recovery, no rewind). A run
that breaks the guard is void, gets a new run directory, and is repeated.

## Image acceptance

Images are checked at four fixed checkpoints along the route, each captured in the main view and in the
mirror: the start/finish straight, the entry of the first corner, a mid-lap corner, and the last corner
before the final straight. Files are named `<checkpoint>_main.png` and `<checkpoint>_mirror.png`.

### Main view

- Every surface the circuit has in the `fallback` run is present and textured; no missing surfaces, no
  untextured white or black geometry, no texture belonging to a stock circuit.
- No holes or gaps in terrain, no z-fighting flicker on flat ground, no geometry that disappears with
  distance.
- Track edges, environment and the top-view map belong to the reference circuit.
- Geometry and materials agree with the `fallback` run of the same package: the fallback run is the
  reference for what the circuit should look like.

### Rear view

- The mirror shows the road behind the car with the same orientation as the main view: a left-hand
  bend appears on the correct side, the horizon is level, and an approaching car appears behind rather
  than ahead. A horizontally flipped or rotated mirror image fails.
- No geometry leakage: no void or sky where ground should be, no geometry from another position, no
  smeared or trailing triangles, no missing car or scene.
- The mirror updates with the main view and stays correct in corners, over crests and under braking,
  at the start line and mid-lap.
- With acceleration data absent, the mirror is byte-for-byte equivalent in appearance to the
  `baseline` run.

## Pass and fail

All gates must pass. A run record states each gate as passed or failed, and names the failing gate when
the result is negative.

| Gate | Criterion |
| --- | --- |
| **P1** Frame rate | `accelerated` mean FPS over the two-lap window is **at least 60**, with both laps inside the comparability guard. The spec's floor is absolute; the improvement over `baseline` is reported, not gated. |
| **P2** Main view | All main-view criteria above hold in the `accelerated` run. |
| **P3** Rear view | All rear-view criteria above hold in the `accelerated` run. |
| **P4** Driver and installation | The original `dx11z.dll` is present and its hash is unchanged; `FEData/Data/nfs5.trk`, `SaveData/nfs5.trk`, the locale files and every `GameData/Track` file are byte-identical to the pre-run hashes; no stock asset was replaced. |
| **P5** Resource serving | The `serve` run's trace names every required resource class of the reference circuit - geometry, textures, edges, environment, map and both start scenes - as arriving from the package, and the session shows no missing-file fallback for them. |
| **P6** Fallback | In the `fallback` run the circuit renders through game rendering, every installed circuit is still listed and playable, and the session does not fail; the same holds with acceleration data absent on DX11. |

A failing gate stops the matrix: the run result is recorded, and the remaining runs are not started.

## Recording results

Run artifacts are machine-specific and stay out of version control, under
`.local/references/accelerate-rendering/<yyyy-mm-dd>-<commit>/<run-id>/`:

```text
system.txt            machine, driver, OS, display and game settings as recorded
package.txt           manifest id and version, file list and SHA-256 per package file
nfs5_custom_tracks.ini        the configuration used for this run
frames.csv            present log for the measured window
screenshots/          four checkpoints, main and mirror
nfs5_custom_tracks.log        the single session log
summary.md            the gate table below, filled for this run
```

`summary.md` carries one table row per run:

| Run | Renderer | Acceleration | Mean FPS | p99 frame time | 1% low FPS | Lap 1 | Lap 2 | P1-P6 | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |

The headline result of the matrix is also recorded as a note under the change's acceptance task:
commit, package identity, the `accelerated` mean FPS and lap times, the improvement over `baseline`,
each gate's state, and the run directory. A run directory is never overwritten; a repeated run gets a
new `run-id`.

## Sequence

1. Recreate the installation copy from the fixture and build the ASI from the commit under test.
2. Hash the renderer DLL, catalogue, locale and `GameData/Track` files; run the contract check on the
   reference package.
3. Write `system.txt`, `package.txt` and the `ini` for the run; start the session.
4. `baseline`: capture frames, drive two laps, capture images.
5. `accelerated`: same settings and same car, capture frames, drive two laps, capture images.
6. `fallback`: alternate renderer, confirm listing, playability and rendering.
7. `serve`: `LogLevel = 0` session, collect the trace.
8. Re-hash the files from step 2 and compare.
9. Fill `summary.md` for every run and record the headline result under the change's acceptance task.
