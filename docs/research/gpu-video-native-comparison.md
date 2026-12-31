# Native mpv and GPUI textures on Intel UHD 620

[Issue #190](https://github.com/antlis/gputube/issues/190) · 2026-12-30 ·
[Implementation notes](gpu-video-textures.md) · [Per-launch data](gpu-video-native-comparison.csv)

## Current decision

[Release benchmark at `1aca4b9`](gpu-video-release-benchmark.md) covers
the current Automatic default on Linux with Intel UHD 620. Keep other
devices on native playback until tested. The earlier recommendation below
predates the scaling fixes and the introduction of the renderer setting.

## Initial decision

**Keep GPU video opt-in.** For windowed 1080p60 at normal speed the
texture path used about 53% less process CPU, averaged 27 MiB less RSS,
and recorded zero mpv drops across two eight-second samples. Native
recorded eleven. Both kept pace. Before the [chroma change](#image-quality-and-automatic-selection),
4K60 textures kept the clock moving
but dropped 228 and 202 frames in eight seconds, roughly 45% of the source
frames. That rules out a general smooth-playback claim.

## Time to visible picture at 1080p60

| Measurement | Native median | Texture median | Native p95 | Texture p95 |
|---|---:|---:|---:|---:|
| Play to first picture | 409 ms | 321 ms | 974 ms | 1,028 ms |
| Paused exact seek | 345 ms | 102 ms | 714 ms | 178 ms |
| Odd-second targets | 258 ms | 86 ms | 396 ms | 125 ms |
| Even-second targets | 453 ms | 135 ms | 748 ms | 186 ms |

Ten launches per mode include two playback runs and eight extra latency
runs in alternating order. Each mode contributed 120 seeks. Nearest-rank
p95 for ten launches is the maximum. Textures started faster in eight
pairs, but the p95 regression of 54.6 ms exceeds the 16.7 ms investigation
threshold. Both slower pairs occurred in the first three extra runs, when
startup varied widely. Repeat at least 30 pairs on an idle system and trace
input, decoder readiness, texture import and first presentation separately.
These timings alone cannot locate the delay.

The CSV uses AB and BA for the two playback passes in opposite order.
Latency rows have blank playback counters. The exit column records whether
the process quit cleanly after the measurements.

### Startup follow-up · 2026-12-31

[Thirty additional pairs](gpu-video-startup.csv) on AC with the shutdown
fix, alternating which backend ran first, showed a faster first picture
with textures in 29 pairs. Native median / p95 was 329 / 371 ms. Texture
median / p95 was 227 / 274 ms. The earlier p95 regression did not repeat,
although the slowest texture launch still took 490 ms.

| Texture startup interval | Median ms | p95 ms |
|---|---:|---:|
| Send Return to first recorded mpv frame request | 160.9 | 193.8 |
| Request to render call | 0.5 | 0.6 |
| Render call to texture ready signal | 46.1 | 61.9 |
| Ready signal to GPUI adoption | 9.4 | 40.0 |
| Adoption to visible marker | 11.1 | 16.5 |

The intervals use Linux monotonic timestamps from `GPUTUBE_FRAME_TRACE=1`
on the texture backend and the same external pixel check on both backends.
Percentiles are independent. “Ready” means the producer queued a GPU signal,
so work can still be in flight. On the slowest launch, 347 ms elapsed before
the first request and 112 ms in the render interval. To narrow that first
interval, time input dispatch, EGL initialization, mpv initialization and
file loading separately before adding preload work.

## Playback results

Each pair is **native / texture**. CPU, GPU engines, RSS and drops are
arithmetic means across runs. Minimum achieved speed and maximum sampled
absolute A/V offset show the worst run. Small values round to zero.
Compare drops only when playback advanced at a similar rate.

Most cells have two runs. Native 4K60 has one because the first run timed
out waiting for a visible marker while paused. The harness emitted no row
for that attempt. The first 4K60 texture row includes all measurements
before the shutdown crash described below. All completed measurement
windows recorded zero decoder drops.

### 1× playback

| Source | CPU % | Render % | Decode % | RSS MiB | Drops/run | Min speed | Max A/V ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1080p24 | 19.2 / 12.2 | 27.8 / 24.6 | 3.2 / 4.4 | 210 / 186 | 0.0 / 0.0 | 1.00 / 1.00 | 0.4 / 0.4 |
| 1080p30 | 25.3 / 13.9 | 33.9 / 24.9 | 4.0 / 4.2 | 214 / 187 | 0.0 / 0.0 | 1.00 / 0.79 | 0.1 / 0.1 |
| 1080p60 | 40.0 / 18.8 | 58.8 / 48.5 | 6.7 / 7.2 | 216 / 189 | 5.5 / 0.0 | 1.00 / 1.00 | 0.0 / 0.0 |
| 2160p24 | 76.9 / 19.1 | 62.1 / 51.0 | 10.1 / 10.4 | 343 / 240 | 51.0 / 0.0 | 0.92 / 1.00 | 680.8 / 0.4 |
| 2160p30 | 66.1 / 16.4 | 81.7 / 62.8 | 13.0 / 27.8 | 357 / 240 | 93.5 / 5.0 | 1.00 / 1.00 | 129.9 / 0.1 |
| 2160p60 | 105.0 / 14.3 | 42.4 / 73.2 | 22.1 / 60.8 | 372 / 252 | 330.0 / 215.0 | 0.83 / 1.00 | 1440.6 / 0.0 |

### 2× playback

| Source | CPU % | Render % | Decode % | RSS MiB | Drops/run | Min speed | Max A/V ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1080p24 | 33.9 / 17.2 | 50.5 / 41.3 | 5.7 / 6.6 | 215 / 189 | 0.0 / 0.0 | 2.00 / 2.01 | 0.0 / 0.0 |
| 1080p30 | 50.0 / 18.0 | 58.6 / 29.6 | 6.7 / 4.4 | 218 / 190 | 3.5 / 0.5 | 1.99 / 0.64 | 0.0 / 2.3 |
| 1080p60 | 69.3 / 20.9 | 73.9 / 45.9 | 13.2 / 13.4 | 223 / 192 | 271.5 / 243.0 | 2.00 / 2.00 | 8.7 / 0.2 |
| 2160p24 | 104.8 / 17.7 | 34.7 / 77.9 | 14.8 / 56.7 | 364 / 252 | 91.0 / 55.0 | 1.09 / 2.01 | 4376.2 / 1.6 |
| 2160p30 | 104.9 / 16.2 | 37.8 / 81.8 | 22.7 / 62.6 | 376 / 253 | 154.5 / 81.5 | 1.49 / 2.00 | 2429.0 / 0.0 |
| 2160p60 | 106.2 / 22.5 | 46.6 / 67.0 | 21.0 / 80.9 | 401 / 261 | 167.0 / 379.0 | 0.83 / 2.00 | 5481.2 / 1.3 |

### What needs another look

- One texture 1080p30 run advanced only 6.3 s in 8.025 s at 1× and 2.57 s
  in 4.018 s at 2×. It also had a 2.15 s seek. System load and I/O pressure
  were high around this time. The cause is unresolved. The tables include
  this run, so the low CPU value here cannot establish efficiency.
- At 4K60 and 2×, native advanced at only 0.83×. Its lower drop count
  reflects much less playback progress. Texture playback used substantially
  more render and decode engine time. Profile the decode, scaling and
  presentation stages separately before changing frame pacing again.
- Median paused CPU was 1.0% native and 1.75% texture. Median paused render
  and decode activity rounded to zero for both. Two seconds is too short
  to settle an idle-power regression.
- Repeat on a quiet machine with physical X11 and Wayland displays, audible
  audio, full-screen playback, and real VP9 and AV1 streams. Run ten-minute
  paused, minimized and audio-only checks. The initial battery playback
  test below leaves the 5% power gate, other GPU vendors and Windows open.

## Where 4K60 frames went · 2026-12-31

**Test bilinear chroma scaling first.** A video frame has a brightness
plane and separate color planes. In this clip the color planes have fewer
samples. Changing how mpv reconstructs those colors had a larger effect
than changing the final picture downscaler. It may soften fine color
boundaries. The synthetic pattern cannot establish visual quality.

[All 22 scaling trials](gpu-video-scaling.csv) used the same AC-powered
texture setup with first-frame tracing, direct VAAPI and eight seconds of
1× playback per trial. Each trial covers about 480 source frames. The table
lists every drop count for each option in test order. All decoder drop
counters stayed at zero.

| mpv arguments | Frame drops in each trial |
|---|---|
| Defaults | 92, 171, 84, 211 |
| `--dscale=bilinear --correct-downscaling=no` | 112, 191 |
| `--linear-downscaling=no` | 115, 222 |
| `--dither=no` | 173, 195 |
| `--profile=fast` | 0, 0 |
| `--scale=bilinear` | 0, 5, 0, 0 |
| `--scale=bilinear --dscale=bilinear --correct-downscaling=no --linear-downscaling=no` | 0, 0 |
| `--scale=bilinear --cscale=lanczos` | 234, 164 |
| `--cscale=bilinear` | 7, 0 |

With just `--cscale=bilinear`, mpv still reported Lanczos for the main
scaler, Hermite for the downscaler, linear downscaling enabled and fruit
dithering. Median request-to-render time fell from 18.6–28.8 ms by default
to 15.4–15.5 ms. At 60 fps the budget is 16.7 ms. The interval includes
waiting for a free texture and other work. It does not measure isolated
shader time. Restoring Lanczos specifically for chroma while keeping the
main scaler bilinear brought back the drops.

### Longer check with tracing disabled

Run the default first, then repeat with just the chroma override. For
each setting, seek to zero five times, allowing 600 ms of playback before
measuring ten seconds each time. Both paths advanced at 1× and reported
zero decoder drops over approximately 3,000 source frames each.

| Setting | Drops by interval | Total | CPU % | Render % | Decode % |
|---|---|---:|---:|---:|---:|
| Default | 161, 172, 192, 225, 256 | 1,006 | 16.7 | 79.6 | 62.6 |
| Bilinear chroma | 0, 1, 0, 0, 0 | 1 | 21.7 | 55.0 | 28.0 |

The app used more CPU while presenting more frames. This single ordered
pair does not establish a power saving.

### Image quality and automatic selection

The Linux texture player now switches only for a UHD or larger source
when the fitted image is at most half the original size in each dimension.
It checks the validated display dimensions and the actual render target,
including black bars. The test is orientation independent. It requires
`gpu-hwdec-interop=vaapi` in the launch options. That selects an interop
path but cannot guarantee that every codec will be hardware decoded.
The switch is asynchronous and only runs on transitions. A larger target
restores the inherited scaler using an empty `cscale` value.

For the comparison, render the same synthetic 4:2:0 clip twice with
inherited and bilinear chroma. The moving test pattern contains cyan,
red, magenta and white text at several sizes, a fine grid and thin yellow
edges. Compare paused frames at 0.50 and 1.25 seconds with FFmpeg RGB
SSIM. A score of 1 means the captures match. The reference is the old
renderer output, so this measures similarity rather than fidelity to
the original scene.

| Input | Decode | Small pane SSIM | 1920×1080 SSIM |
|---|---|---:|---:|
| 3840×2160 H.264 | VAAPI | 0.9981 | 0.9970 |
| 1920×1080 VP9 | VAAPI | 0.9901 | 0.9770 |
| 1920×1080 AV1 | Software | 0.9902 | 0.9775 |

Each cell averages two frame comparisons. The small-pane crop was
656×366 inside the 827×372 canvas, excluding the side bars. Early captures
550 ms after a seek sometimes showed the preceding frame even with the
correct IPC position. Repeated pane captures after 1.6 s showed the
expected moving markers. The cause of the earlier delay remains open.

The UHD samples retained readable text and thin edges. Bilinear chroma
softened saturated edges more at native 1080p, so HD and smaller sources
keep their existing settings. These fixtures do not establish quality on
real-world 4K VP9 or AV1 streams, HDR, or other GPUs.

### Release verification of automatic switching

On the UHD 620 with AC power, compare the previous release binary and the
rebuilt app in old, new, new, old order. Each launch contributed two ten-second
samples after exact seeks to zero with 600 ms of playback warmup. Both used
the same local 4K60 H.264 pattern, direct VAAPI and an 827×372 canvas.
This rerun encoded the fixture with one thread. Neither app had a manual
scaling override. IPC confirmed that only the chroma scaler changed among
the checked scaling and dithering options.

| Build | Frame drops by interval | CPU % of one core | Render % | Decode % | RSS MiB |
|---|---|---:|---:|---:|---:|
| Previous | 213, 323, 172, 238 | 13.9 | 74.2 | 62.4 | 248 |
| Automatic | 0, 0, 0, 0 | 25.8 | 53.9 | 26.8 | 246 |

Both kept pace with zero decoder drops. The automatic path used more CPU
while delivering more frames. This test cannot establish battery savings.
First-picture timings varied from 439–538 ms before and 352–774 ms after.
Two launches each are insufficient to estimate a startup regression.

With playback paused, two round trips between a 1115-pixel-wide pane and
2560×1440 fullscreen switched chroma to bilinear and back to inherited as
expected. Explicit `--cscale=lanczos` and `--scale=bilinear` won in separate
UHD launches. The 1080p VP9 and AV1 fixtures retained inherited chroma.

## Battery playback follow-up · 2026-12-31

**Process CPU fell consistently. Battery savings remain uncertain.**
[Raw samples](gpu-video-battery.csv) cover the release build with the
shutdown fix. The laptop discharged throughout. Each run used the same
looping 1080p60 fixture at 1×, an 827×372 canvas and null audio. Ten seconds
after checking the backend and decoder, sample every two seconds for five
minutes. Both modes advanced at 1× across the loops. Each received ten
minutes of playback in total.

| Run | Backend | Backlight | App CPU (% of one core) | Render % | Decode % | Other CPU (cores) | Mean battery W | Energy used (Wh) |
|---|---|---|---:|---:|---:|---:|---:|---:|
| 1 | Native | On | 53.7 | 55.2 | 5.8 | 2.02 | 17.83 | 2.26 |
| 2 | Texture | Off at 290 s | 26.1 | 47.6 | 6.9 | 1.77 | 18.14 | 1.98 |
| 3 | Texture | On at 220 s | 25.7 | 51.1 | 7.4 | 1.82 | 13.73 | 1.55 |
| 4 | Native | On | 64.7 | 52.6 | 6.3 | 2.82 | 24.79 | 2.71 |

The first pair shared the same brightness for seconds 0–288. Mean
`power_now` was 17.76 W native and 18.15 W texture (+2.2%). For seconds
120–288, after allowing two minutes to settle, the direction reversed
to 19.25 W and 17.79 W (−7.6%). Other work averaged 2.06 versus 1.68 CPU
cores over that interval. The second pair had only 80 seconds of matching
brightness and substantially different background activity.

`energy_now` fell faster than the sampled wattage predicts. In the first
run, 2.26 Wh in five minutes implies 27.12 W, while the mean reported
power was 17.83 W. The cause is unknown. Avoid projecting runtime from these
readings. Repeat with the screen held at fixed brightness and the system
otherwise idle. Check that integrated power agrees with energy loss before
using a 5% threshold. System busy ticks include the compositor and other
apps. Subtract process CPU seconds to estimate other work (100 ticks/s).
The mpv drop counter can reset when the clip loops.

## Shutdown investigation

Two of 20 texture launches segfaulted on CLI quit after all measurements,
one each at 4K60 and 1080p60. The 4K core showed libc exit handlers running
while the video thread was in `mpv_render_context_free` via `ra_buf_free`.
The second core showed the main thread in `__eglTeardownVendors` and
`dlclose` while the video thread was deleting a Mesa shader program inside
the same libmpv cleanup path.

```mermaid
sequenceDiagram
    participant UI as Main thread
    participant W as Window cleanup
    participant V as Video thread
    UI->>V: Request stop
    UI->>W: Schedule renderer cleanup
    W->>W: Wait for GPU work
    V->>V: Free mpv and OpenGL resources
    Note over UI,V: Previously the main thread could exit here
    UI->>UI: After the event loop, signal stop and wait
    W->>W: Independently wait for video cleanup
    V-->>UI: GL cleanup complete
    UI->>UI: Allow library finalizers to run
```

Window cleanup runs asynchronously. Previously its wait took all handles out of
the live registry, so a second waiter could see an empty list during cleanup.
Each waiter now snapshots handles without holding the registry lock while it
waits. Workers remove themselves after GL cleanup. On Linux the main thread
also checks the registry after the event loop returns. If a worker still has
not finished after five seconds, the app logs the timeout and exits with code
1 via `_exit`, skipping process finalizers to avoid unloading drivers under a
live worker. This last resort applies only after the app's quit handlers.

### Verification after the fix

Release build at `d6921b6` passed **14 of 14** CLI shutdown checks on
the texture path with direct VAAPI. Two 4K60 launches repeated both
playback speeds and the seek sequence. Twelve 1080p60 launches repeated
the latency and seek sequence. From CLI quit to process exit took
127–280 ms (median 209 ms), with exit code zero throughout. These checks
exercise the observed race without proving that every driver shuts down
safely. The forced timeout path was not triggered. The unit suite passed
249 tests with three ignored, including a regression check that a timed-out
first wait leaves the worker visible to the next waiter.

## How to interpret the experiment

- Both modes used the same Linux release executable before the shutdown fix
  (runtime source at `0c5e63e`, test additions at `ec646df`). SHA-256
  `4a39eb14249ce1e0dd1b4775eba65dd384b7036e91eb2b8b3c66920056c57bff`.
  The laptop ran on AC with other applications active. Treat differences
  between individual runs as noisy.
- A private, GL-rendered Weston session hosted Xwayland and i3 at 1920×1080.
  Each launch used a fresh profile based on `tests/ui_gpu_linux.py`, a shared
  warm cache, reduced motion, hover controls enabled, and a local download.
  The mpv canvas was 827×372. A 4K row measures decoding a 4K source into
  that window. Full-screen 4K rendering needs its own test.
- The harness checked the selected file, height, backend, and hardware decoder
  through status and mpv IPC. Native X11 used `vaapi-copy`. Textures used
  direct `vaapi`. These numbers compare the complete paths, including that
  decoder difference. They cannot isolate the cost of GPUI compositing.
- For each resolution and frame rate, run both modes, alternate which goes
  first, then reverse the order of the six pairs. Reset to zero before each
  speed. After 550 ms of playback, sample eight seconds at 1× and four seconds
  at 2×, then pause and sample two seconds. Use `--ao=null --loop-file=inf`.
  The audio clock runs, but this cannot establish audible lip sync.
- Measure CPU from process user and system ticks (100% means one logical
  core). Read i915 render and video engine time from process fdinfo, counting
  each DRM client once. Those engines overlap. Never add their percentages.
  RSS is process resident memory at the end of the interval. DRM residency
  can include shared allocations and should stay separate. Compositor and
  display power are outside these counters.
- Record changes in mpv's frame and decoder drop counters, the change in
  playback position divided by elapsed time, and the largest absolute
  `avsync` sample taken once per second. At 60 fps and 2× there are 120
  source frames per second. A 60 Hz surface cannot display all of them.
  Normal position advance alone also cannot prove smooth playback.

### Recreate the input

Use H.264 SDR with a two-second GOP and alternate a central red/cyan patch
every second. Repeat with heights 1080 and 2160 and rates 24, 30 and 60.

```sh
h=1080
r=60
ffmpeg -f lavfi -i "testsrc2=size=640x360:rate=$r:duration=12" \
  -f lavfi -i sine=frequency=440:duration=12 \
  -vf "drawbox=x=240:y=120:w=160:h=120:c=red:t=fill,drawbox=x=240:y=120:w=160:h=120:c=cyan:t=fill:enable='mod(floor(t+0.001),2)',scale=-2:$h:flags=bilinear" \
  -c:v libx264 -preset ultrafast -threads 3 -g "$((2*r))" -crf 22 \
  -c:a aac "final$h-$r.mp4"
```

Start the timer just before sending Return to an idle app. Poll the marker
with XGetImage at roughly 2 ms intervals until it turns red. This includes
input dispatch and excludes launching the app, resolving a URL, network
buffering and physical scanout. For seeks, pause at zero and send mpv
`absolute+exact` requests to 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5 and 0 seconds.
Stop timing on the expected color change and check position within 60 ms
of the target after another 90 ms. This measures a visible response in
Xwayland. The color alone cannot identify a particular frame.
