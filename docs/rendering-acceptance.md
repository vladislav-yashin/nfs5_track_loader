# Custom track rendering acceptance and optional benchmark

## Gameplay acceptance

Drive Brands Hatch Indy or a documented representative circuit with acceleration and the
mirror enabled on Enhanced DX11. Record the build, circuit and whether the player finds
the frame rate satisfactory. Check the [session logs](#arming-evidence) for accelerated
draws in both views. The player's assessment is sufficient for performance acceptance.
Only report numerical FPS when measured.

Check visual correctness in both views, the original driver and stock files, package
resource routing and native fallback separately. Record the scope of each check.

### Layered scenery

Use a circuit with non-solid FullAmbient textures, for example a fine fence
in front of billboard trees. Approach and pass the fence, check from both
sides and in the mirror, and compare the foliage and trunks as mip levels
change. Check solid occlusion, holes, the mirror border, and cars in front
and behind independently. Look for these once-per-scene submission notes:

- `Layered alpha: main WBOIT submitted.`
- `Layered alpha: mirror WBOIT submitted.`

The notes mean GPU commands were submitted, not that the image was accepted.
The layered path uses feature level 10.1 or later and up to 320 MiB of
additional logical render surfaces (9 bytes per sample, shared between
views). Unsupported surfaces must not cause a partial draw. An Opaque-only
circuit must not emit the notes or allocate the surfaces, including after a
track switch. Compare it to the same circuit on the previous build.

## Optional diagnostic benchmark

The remaining sections describe a repeatable comparison for investigating regressions.
The timed runs and full benchmark report are optional. A mean of 60 FPS is a reference
target. Gameplay acceptance does not depend on reaching it or measuring an improvement.

## Preconditions

- A **copy** of the Enhanced installation is used, never the fixture installation and never the stock
  assets. The copy is disposable and is recreated from the fixture before the first run of a session.
- The build under test is `dist/nfs5_track_loader.asi`, built from the commit being accepted. Copy it
  and the matching `dist/nfs5_track_loader.toml` next to `Porsche.exe` in that copy.
- The reference package is present in `<copy>/CustomTracks/` and passes the contract check:
  `cargo run -p nfs5-custom-tracks-cli -- check <copy>/CustomTracks --game <copy>` exits `0`.
- `FEData/Data/nfs5.trk`, `SaveData/nfs5.trk`, the locale files, every `GameData/Track` file and the
  renderer DLL are hashed before the runs and after the last run (see check P4).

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

Use a package that the native renderer can load for the matched baseline. Test HD-only
textures separately with acceleration enabled. Remove the old external ASI from the
staging directory before testing the integrated build.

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
- `nfs5_track_loader.toml` next to `Porsche.exe`; the legacy `nfs5_track_loader.ini` is not read:
  - `[loader]` sets `enabled = true` and `inject_catalogue = true` (both defaults) for every run;
  - `[renderer]` sets `accelerate_rendering = false` (the default) for the native baseline and
    `accelerate_rendering = true` for explicit experimental runs, including fallback tests;
  - `[renderer]` keeps `material_trace = false` (the default) for all timing runs; capture material
    diagnostics separately so synchronous trace writes do not affect the comparison;
  - `[loader]` sets `log_level = 2` for timing runs instead of the default `1`, because
    `log_level = 0` writes one line per track resource request and distorts frame timing;
  - `[loader]` sets `log_level = 0` only for the separate validation pass that checks resource
    serving;
  - every other key keeps its default as documented in the
    [README configuration](../README.md#configuration).
- One game session per run. The log file `nfs5_track_loader.log` is copied out and cleared between
  runs so each run directory holds exactly one session log.

### Arming evidence

At info level, check for `integrated package renderer armed` in the loader log.
This means the hooks installed. For each timed run, retain the matching
`nfs5-atlas-queue-<pid>.log` and verify the rendering evidence below.

- `Integrated package renderer ready` identifies the linked renderer.
- `Package geometry and textures ready` and `Package CRP mapping confirmed`
  establish that the current package was bound.
- `GPU frame composited` and increasing `Mirror cameras / submissions / GPU passes`
  counters confirm actual drawing in both views. Check the last counter for the mirror.
- A stock selection or opted-out package must have no accelerated track draws.
  A package rejection or a missing draw invalidates an accelerated timing run.

### Car, route and laps

- One car from the installation roster, fixed for the whole matrix, no opponents, no traffic, dry
  weather.
- Forward direction, from the packaged forward start scene.
- Measured window: from the first crossing of the start/finish line to the crossing that ends the
  second completed lap. An earlier out-lap is allowed and is not measured.

## Run matrix

Each run is a separate session in the same installation copy, in this order:

| Run | Renderer | `renderer.accelerate_rendering` | Purpose |
| --- | --- | --- | --- |
| `baseline` | DX11, original driver | `false` | frame timing and images of the original rendering path |
| `accelerated` | DX11, original driver | `true` | frame timing and images of the accelerated path |
| `fallback` | alternate supported renderer | `true` | game rendering is preserved, circuit still listed and playable |
| `serve` | DX11, original driver | `true` | `loader.log_level = 0` trace of the resources the engine requests |

Repeat on DX11 with the package opted out. Compare against the native baseline.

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
- When the package opts out, the mirror is byte-for-byte equivalent in appearance to the
  `baseline` run.

## Benchmark results

Record P1 as a measurement and P2–P6 as passed, failed or untested.

| Check | Criterion |
| --- | --- |
| **P1** Frame rate | Record mean FPS over two comparable laps, the difference from the 60 FPS reference target and the ratio to `baseline`. |
| **P2** Main view | All main-view criteria above hold in the `accelerated` run. |
| **P3** Rear view | All rear-view criteria above hold in the `accelerated` run. |
| **P4** Driver and installation | The original `dx11z.dll` is present and its hash is unchanged; `FEData/Data/nfs5.trk`, `SaveData/nfs5.trk`, the locale files and every `GameData/Track` file are byte-identical to the pre-run hashes; no stock asset was replaced. |
| **P5** Resource serving | The `serve` run's trace names every required resource class of the reference circuit - geometry, textures, edges, environment, map and both start scenes - as arriving from the package, and the session shows no missing-file fallback for them. |
| **P6** Fallback | In the `fallback` run the circuit renders through game rendering, every installed circuit is still listed and playable, and the session does not fail; the same holds with the package opted out on DX11. |

If a P2–P6 check fails, record the failure and stop the benchmark.

## Recording results

Run artifacts are machine-specific and stay out of version control, under
`.local/references/accelerate-rendering/<yyyy-mm-dd>-<commit>/<run-id>/`:

```text
system.txt            machine, driver, OS, display and game settings as recorded
package.txt           manifest id and version, file list and SHA-256 per package file
nfs5_track_loader.toml       the configuration used for this run
frames.csv            present log for the measured window
screenshots/          four checkpoints, main and mirror
nfs5_track_loader.log        loader log
nfs5-atlas-queue-<pid>.log    integrated renderer log when enabled
summary.md            the results table below, filled for this run
```

`summary.md` carries one table row per run:

| Run | Renderer | Acceleration | Mean FPS | p99 frame time | 1% low FPS | Lap 1 | Lap 2 | P1-P6 | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |

Include the commit and package identity in the summary. Give each repeated run a new
`run-id` to preserve earlier results.

## Sequence

1. Recreate the installation copy from the fixture and build the ASI from the commit under test.
2. Hash the renderer DLL, catalogue, locale and `GameData/Track` files; run the contract check on the
   reference package.
3. Write `system.txt`, `package.txt` and the TOML configuration for the run; start the session.
4. `baseline`: capture frames, drive two laps, capture images.
5. `accelerated`: same settings and same car, capture frames, drive two laps, capture images.
6. `fallback`: alternate renderer, confirm listing, playability and rendering.
7. `serve`: set `log_level = 0` under `[loader]`, then collect the trace.
8. Re-hash the files from step 2 and compare.
9. Fill `summary.md` for every run.
