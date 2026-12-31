# Experimental GPU video textures

Open **Settings → Playback → Video rendering** or search for **Video rendering**
in Quick Jump. The selected mode is saved in `settings.json` as `video_rendering`.
A switch between active renderers reloads local playback in place and preserves
the reported position and pause state. Casting and picture-in-picture keep
their own presentation paths.

| Mode | Saved value | Behavior |
|---|---|---|
| Native mpv | `native` | Uses a separate surface. Some overlays can hide the picture. |
| Automatic | `automatic` | Default for new profiles and profiles without a saved choice. Tries textures on Linux with Intel UHD Graphics 620. Other adapters and platforms use native playback. |
| GPU textures | `gpu_textures` | Tries to draw inside GPUI on Linux, so overlays can appear over moving video. Falls back when unavailable. |

Hardware decoding is a separate choice. HDR falls back for the affected
video. A GPU failure disables further automatic retries in that session.
Choose Native and then GPU textures to retry manually. Native playback remains
supported. Windows GPU work is tracked in #214 and macOS support in #76.

For troubleshooting, launch with `GPUTUBE_GPU_VIDEO=1` to request textures
or `GPUTUBE_GPU_VIDEO=0` to force native. These overrides win for the process
without changing the stored preference. Launch without the variable to try
the saved choice. Settings shows the session override, renderer, GPU device,
decoder when known and any fallback reason. The CLI exposes the active
backend and fallback reason via `gputube status`.

See the [release comparison and shutdown investigation](gpu-video-native-comparison.md)
for the latest Linux measurements and remaining rollout gates for #190.

## Loading and switching videos

The incoming thumbnail and spinner stay underneath the GPU canvas. With
reduced motion, a static “Loading…” label replaces the spinner. A themed
background stays visible while GPUI decodes the image and if the thumbnail
is missing or damaged. The canvas draws
the black bars and the first video frame together. A file-loaded event alone
doesn't guarantee that a picture is ready.

When switching clips, the player hides the outgoing picture immediately.
Before showing the reused surface, the render thread discards the previous
picture and replaces any texture pair with an outstanding signal. This keeps
old frames out of the new clip without reallocating every pair on every switch.

To check the transition, queue two local clips with distinct solid colors
and contrasting thumbnails. Sample a pixel inside the picture away from the
spinner and controls. Once the incoming thumbnail appears, the next color
should be the incoming clip. In a release build on Intel UHD 620 under
Xwayland, the old path showed a 56 ms black gap on first selection and a
return to the outgoing picture on five of eight switches. After the change,
the same check caught neither artifact on first selection or eight switches.
This checks local presentation only. Network startup time can vary.

To test delayed starts in a disposable profile, run
`E2E_GPU_POSTERS=1 TEST_APP=target/release/gputube python3 tests/ui_gpu_linux.py`
with the Linux GPU test prerequisites. The test delays local loads, supplies
invalid thumbnails, switches five times and checks the loading background
and final video.

## Chroma scaling for downscaled UHD video

When the GPU player is configured for VAAPI interop and fits a 3840×2160
or larger picture into half its size or less, it uses bilinear chroma
scaling. This includes portrait UHD. Only the color planes change. The
main scaler, picture downscaler and dithering retain their settings.
Moving to a larger target or lower-resolution source restores mpv's
inherited chroma scaler. A 1920×1080 source never triggers the switch.

To choose a scaler yourself, set an explicit mpv argument such as
`--cscale=lanczos`. The app also leaves chroma alone for explicit
`scale`, `dscale`, `cscale-*`, `profile`, `config`, `config-dir` or
`include` options. Native playback uses its existing settings.
See the [quality checks and limits](gpu-video-native-comparison.md#image-quality-and-automatic-selection).

## Why

Native mpv windows/subsurfaces are separate presentation layers from GPUI. GPUI cannot draw
menus, Quick jump, help or transitions over moving video without hiding, moving or cutting a
shape hole in the video window. This experiment samples video textures inside GPUI's own scene.

## Hardware decoding on the texture path

There are two different places where video pixels move. Sharing the finished picture
between OpenGL and Vulkan solves the second transfer. It leaves the first transfer
between the decoder and mpv's OpenGL renderer.

```mermaid
flowchart LR
    A[Compressed video] --> B[VAAPI decoder]
    B -->|vaapi-copy| C[CPU-readable frame]
    C -->|Upload| D[mpv OpenGL renderer]
    B -->|vaapi via DMA-BUF| D
    D -->|Shared RGBA texture| E[GPUI Vulkan]
    E --> F[Display]
```

The offscreen context has no window-system display to give mpv. The render thread
queries its selected EGL device for `EGL_DRM_RENDER_NODE_FILE_EXT` and passes the open
render node through `MPV_RENDER_PARAM_DRM_DISPLAY_V2`. It keeps the descriptor open
until after the mpv context is destroyed. No display control or hard-coded device
number is needed. See [mpv's DRM parameters](https://github.com/mpv-player/mpv/blob/v0.41.0/include/mpv/render_gl.h)
and [VAAPI interop](https://github.com/mpv-player/mpv/blob/v0.41.0/video/out/hwdec/hwdec_vaapi.c).

### Decoder selection (#210)

`gputube status` separates two jobs. The **video decoder** decompresses the stream
(`vaapi`, `vaapi-copy`, or `software`, for example). The **video backend** puts the
picture on screen. Software decoding can still feed GPU textures. A missing CUDA
library during startup can simply mean libmpv tried an unused interop driver.
Check the active decoder after playback starts. During loading there may be none.

```mermaid
flowchart TD
    A[Hardware decoding enabled] --> B{One DRM card and render node, supported driver, no overrides?}
    B -->|No| C[Keep automatic selection and user options]
    B -->|Yes| D{Output}
    D -->|Render context| E[Prefer VA-API, initialize VA-API interop only]
    D -->|Native X11 child| F[Prefer VA-API copy to avoid black frames]
    D -->|PiP or separate window| C
    E --> G[mpv checks codec and driver support]
    F --> G
    G -->|Unavailable| H[Automatic decoder fallback, then software]
```

Linux checks sysfs once per process for `i915`, `xe` or `amdgpu`. This is a hint.
It never chooses a render node for mpv, runs a subprocess, or assumes codec support.
The existing EGL query still identifies the actual device. Without a usable DRM
descriptor mpv proceeds without that parameter. GPU routing variables, ambiguous
topology, and custom hwdec, interop or VA-API device options bypass the preference.
Explicit arguments apply last. Use `--hwdec=auto-copy` to compare copy decoding
without changing the renderer. With hardware decoding disabled, render contexts
skip hardware interop initialization unless a user option takes precedence.

For the hardware suite, set `E2E_GPU_HWDEC=vaapi` on a VAAPI-capable machine. It checks
mpv's active decoder while paused on Xwayland and Wayland. The screenshot tests also
check for a visible, correctly oriented picture and updated pixels after seeking.

#### Decoder selection measurements on Intel UHD 620

Compared the release build at `0c98e05` with the #210 changes under a private
1920×1080 Xwayland session with i3 and headless Weston. Local synthetic H.264
and VP9 clips ran at 1080p60. Each cell shows the median of three fresh player
launches per build, alternating order. These are warm filesystem tests on a
shared machine. Startup runs from Return to the first positive mpv timestamp
sampled over IPC, a proxy for playback progress that excludes application startup
and cannot establish screen presentation time. CPU is process time over the next
two seconds as a percentage of one core. Drops are mpv's cumulative
`frame-drop-count` at that point. Each arrow goes from baseline to new build.

| Output | Codec | Startup (ms) | CPU (%) | Frame drops |
| --- | --- | ---: | ---: | ---: |
| GPU textures | H.264 | 492 → 420 | 29.5 → 36 | 9 → 12 |
| GPU textures | VP9 | 387 → 399 | 29.5 → 30 | 10 → 10 |
| Native X11 | H.264 | 438 → 538 | 58.5 → 56 | 2 → 2 |
| Native X11 | VP9 | 587 → 369 | 55 → 46.5 | 5 → 0 |

All 24 runs reported zero decoder drops. The GPU path used `vaapi` throughout.
The native X11 path used `vaapi-copy`. The six baseline GPU launches each logged
one missing CUDA library. All six new GPU launches were clean. Neither native
build produced a CUDA warning on these SDR clips. Eight additional Next transitions
on distinct local paths retained their expected decoder. A separate VP9 Profile 2
PQ clip triggered native X11 playback with `vaapi-copy` on both builds. The original
Vulkan queue errors did not reproduce. Driver messages remain visible.

A follow-up H.264 GPU check excluded the first 800 ms after the clock advanced
and measured the next four seconds. Across four fresh launches per build, median
CPU was 24.25% → 22.3% of one core. Neither build added any frame drops in those
windows. The higher short-run CPU reading did not persist in this check.

The sample shows less probing, with mixed startup and CPU results. It does not
establish a general speedup. AMD, NVIDIA, hybrid systems, and live YouTube
streams were not available for this offline comparison.

### Release comparison on Intel UHD 620

Same release binary and adaptive texture policy in both columns. The comparison forced
`--hwdec=auto-copy` for one run and used the app default for the other. The test read
`hwdec-current` from mpv to verify `vaapi-copy` or `vaapi` each time. The release app
loaded synthetic local H.264 clips from the downloads library under Xwayland on a
private 1280×900 Weston display. The player stayed in split view. No network was involved.

| Metric | 4K24 copy | 4K24 direct | 1080p60 copy | 1080p60 direct |
| --- | ---: | ---: | ---: | ---: |
| Process CPU (% of one core) | 95.6 | 15.8 | 58.0 | 18.7 |
| Process RSS (MiB) | 321 | 224.5 | 214.5 | 189 |
| Paused seek to visible change (ms) | 110.2 | 45.0 | 37.8 | 29.9 |
| Seek to mpv playback restart (ms) | 80.3 | 15.1 | 21.5 | 9.9 |
| Restart to visible change (ms) | 32.8 | 29.6 | 15.4 | 19.9 |
| Visible updates per second | 21.5 | 23.8 | 52.1 | 56.1 |
| Total mpv frame drops over two 4 s samples | 13 | 7 | 66 | 24 |

Each cell except frame drops is a median. Two playback samples per configuration
measured process CPU for four seconds, then sampled a changing pixel for three seconds.
One interrupted 1080p60 copy trial was repeated. Each seek series measured 12 jumps
across two launches. Timing ended at the first changed marker pixel. The phase medians
are independent and need not sum to the total. The mpv restart event is a software
milestone and does not measure a GPU fence directly.

The largest 4K saving occurred before the restart event. Keep the existing scaling
quality and frame ownership checks. The remaining drops and the longer 1080p interval
after restart warrant a longer frame-pacing test on a physical display. These short
samples include compositor scheduling and background load. They do not measure YouTube
startup, total GPU memory or power use.

### First-frame scheduling on a fresh texture player

A new player starts behind the thumbnail. On the Intel test laptop the first
render request arrived before mpv published usable video parameters. Waiting
for those parameters before servicing mpv took about 200 ms. Allowing a hidden
texture allocation alone left that delay in place.

```mermaid
sequenceDiagram
    participant M as mpv
    participant R as Render thread
    participant U as GPUI
    M->>R: First render request
    opt Metadata is incomplete
        R->>M: Acknowledge once without an output surface
        M->>R: Video dimensions and transfer function
    end
    alt PQ or HLG
        R->>U: Request native playback
    else Valid SDR
        R->>U: Wake the playback check
        R->>R: Render first texture behind thumbnail
        R->>U: Frame ready
        opt Another render request blocks confirmation
            R->>M: Acknowledge one hidden follow-up
        end
        U->>U: Show only after confirming current load
    end
```

The first incomplete request uses libmpv's `MPV_RENDER_PARAM_SKIP_RENDERING`
and reports the swap. It produces no displayable texture. The redraw remains
pending so a paused clip can still show its picture when metadata arrives.
The normal gamma deadline applies. A hidden player can service one follow-up
request without writing to the prepared texture. This targets fresh render contexts. Replacing a
clip in a running player uses the existing path.

Release comparison against `04031b6` on Intel UHD 620 with VA-API, a private
1920×1080 Xwayland session, i3, and headless Weston. Each row uses four fresh
launches per build with alternating order and local 1080p60 clips. The machine
was under variable background load. Values are medians, baseline → new.

| Clip | Request to render start (ms) | Return to first GPUI draw submission (ms) | mpv frame drops |
| --- | ---: | ---: | ---: |
| H.264 | 206.6 → 1.4 | 707.5 → 613.8 | 16.5 → 15.5 |
| VP9 | 208.9 → 1.0 | 794.1 → 682.5 | 17.5 → 12 |
| H.264 with silent AAC and null audio output | 205.7 → 1.4 | 900.7 → 528.6 | 28 → 12 |

With `GPUTUBE_FRAME_TRACE=1`, subtract the first request timestamp from the
render start in `video-frame 1`. Compare the first `video-draw` completion
timestamp with the monotonic time immediately before injecting Return. This
measures app submission. Panel scanout and network startup were outside the
test. Read mpv's cumulative frame and decoder drop counts 1.3 seconds after
observing a positive playback timestamp. Decoder drops were zero in all 24
launches. The initial no-output acknowledgement is excluded from screen
submissions and need not register as an mpv drop.

The reliable change is the removal of the metadata wait. End-to-end results
varied, and the first actual render still took a median 198–303 ms on this
busy machine. Investigate initial GL rendering cost separately before drawing
conclusions about sustained 60 FPS.

### First OpenGL draw and handoff to GPUI

Two different waits affect the first picture. In a warm-cache H.264 trace,
mpv spent about 57 ms between starting dithering and preparing its final
shader. Dithering spreads small rounding errors across nearby pixels to
reduce banding. The GPU texture player now asks mpv to generate a 32×32
fruit dither pattern on startup. The old pattern was 64×64. Output depth,
scaling and decoder selection stay the same. Explicit mpv settings apply
last. Set `--dither-size-fruit=6` to restore the previous pattern.

Reducing that cost alone exposed a second wait. GPUI could have a finished
frame behind the thumbnail and be waiting for confirmation that the requested
file was playing. Meanwhile mpv could block that reply waiting for another
render. In one trace the first texture took 37 ms to prepare, then waited
240 ms for adoption.

The first render request now wakes the existing playback poller. If the
first follow-up frame arrives while the initial texture is still hidden and
unadopted, the render thread acknowledges that request once without drawing.
The prepared texture stays intact, and a redraw stays pending. The trade-off
is that this intermediate frame can go unseen. mpv's drop counter need not
include that acknowledgement. The normal visible render loop is unchanged.

Compared the release at `e09aa7d` with both changes on Intel UHD 620 and
mpv 0.41.0, using the same private Xwayland setup described above. All 30
launches used VA-API and shared a warm XDG graphics cache. The previous
experiment used fresh cache directories and a different background load,
so compare results within each table. Each cell below shows the median of
five fresh app launches per build, alternating order.

| Local 1080p60 clip | First GL render (ms) | Return to first GPUI submission (ms) | mpv frame drops |
| --- | ---: | ---: | ---: |
| H.264 | 118.0 → 48.8 | 442.0 → 354.2 | 8 → 5 |
| VP9 | 111.6 → 57.7 | 432.9 → 297.4 | 6 → 5 |
| H.264 with silent AAC, null audio output | 132.2 → 67.5 | 388.0 → 311.5 | 5 → 2 |

The GL interval runs from render start to texture ready in `video-frame 1`.
It includes libmpv, semaphore signaling and the GL flush. The other columns
use the timestamps and sampling procedure above. All decoder drop counts
were zero. Three of the 15 baseline launches waited over 150 ms from texture
ready to GPUI adoption, compared with zero of 15 after the change. Shorter
waits still occurred. For H.264 without audio the median adoption wait went
from 22.4 to 47.5 ms even as total startup time fell. The test measures
local startup, with no network or physical display timing.

Compared paused fullscreen RGB screenshots of a 1920×1080 test pattern
and a smooth color gradient at time zero. With the new default, each channel
differed by at most one 8-bit level. The previous setting reproduced both
baseline screenshots exactly. These two samples cannot rule out visible
pattern repetition on other content or displays.

### Frame pacing during keyboard input

GPUI normally keeps presenting the last scene for one second after input so a
display can stay at its active refresh rate. Repeated keystrokes can keep that
timer active indefinitely. A paused video then submits the identical picture
on every refresh. At 30 fps on a 60 Hz display, many submissions repeat frames.

Linux windows showing a GPU texture now skip a presentation when the input timer
is its only cause. A new texture, an overlay change, a dirty view, a forced redraw
or an expose event still triggers presentation. Frame completion callbacks still
run, including Wayland surface commits. Windows without video textures retain
the normal GPUI behavior.

Release comparison against `777f77c`, using the same Intel UHD 620 and a private
Xwayland display. A modifier key was pressed every 250 ms without changing the UI.
The paused samples lasted three seconds. During playback, CPU and GPU samples ran
for four seconds followed by six seconds of polling a changing pixel every ~2 ms.
Results are medians, with six paused samples, two 30 fps samples and four 60 fps
samples per build. CPU is a percentage of one core. GPU is this process's render
engine time from DRM fdinfo, excluding decoding and other processes.

| Repeated input | Before | Skip unchanged presentations |
| --- | ---: | ---: |
| Paused CPU | 7.65% | 1.50% |
| Paused GPU render time | 21.27% | 0.00% |
| 1080p30 CPU / GPU | 22.45% / 30.84% | 15.71% / 28.63% |
| 1080p30 p95 interval | 43.70 ms | 39.24 ms |
| 1080p60 CPU / GPU | 24.32% / 47.74% | 27.81% / 43.95% |
| 1080p60 p95 interval | 22.38 ms | 22.79 ms |
| 1080p60 intervals over 25 ms per sample | 5 | 7.5 |

The clearest benefit is lower paused resource use. The 60 fps samples showed
slightly worse pacing during repeated input, with 59.63 visible updates per second
versus 59.76 previously. Background load and compositor scheduling varied. A longer
test on a physical display is needed before drawing conclusions about 60 fps.
This change does not affect the normal refresh path outside the input timer.

Two timing experiments were discarded:

- Immediately presenting a finished texture on X11 doubled the median number
  of gaps over 25 ms from 9 to 18 in seven seconds of 1080p60 playback.
- A shorter mpv render lead initially looked promising. Across six release runs
  per build, the 8 ms lead reduced the median count of long gaps from 9 to 8 but
  increased the 99th-percentile gap from 26.7 to 28.4 ms. The production code
  leaves mpv's timing and GPU synchronization intact.

### 1080p60 on a physical X11 desktop

Release `dcd62e7`, Intel UHD 620, VAAPI, local 60 fps H.264 test pattern,
null audio, 1920×1080 texture slots. The laptop ran i3 and Picom on a 60 Hz
panel. The control used i3 in Xwayland on headless Weston. Both used a test
profile with 78% of the right column allocated to the player. Each row is
one 8–9 second sample after settling, in playback order.

| Desktop and window | Non-skipped presents/s | X11 skips | p95 gap | Gaps >25 ms | mpv frame drops | App CPU (one core) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Laptop tiled 1920×1062 | 59.62 | 1 | 16.68 ms | 3 | 3 | 17.3% |
| Laptop floating 1280×900 | 55.97 | 36 | 33.33 ms | 35 | 0 | 19.2% |
| Laptop tiled again (lost focus) | 58.17 | 12 | 16.68 ms | 16 | 4 | 22.4% |
| Control tiled 1920×1080 | 59.80 | 0 | 17.01 ms | 2 | 1 | 16.3% |
| Control floating 1280×900 | 59.29 | 0 | 18.79 ms | 17 | 5 | 13.0% |
| Control tiled again | 59.57 | 0 | 16.93 ms | 5 | 3 | 18.9% |

Count X Present pixmap completions on the app window, excluding Skip mode,
and divide by elapsed time. Measure gaps between those remaining events using
their server timestamps. The laptop used Copy mode. The control switched from
Flip to Copy when floating. Completions can repeat content or share a refresh.
They do not measure final panel scanout. All six samples had zero decoder drops.

At 60 Hz a frame has about 16.7 ms. In the floating laptop sample, counting
all 514 events would suggest 60/s. Only 478 completed without a skip, and
35 gaps lasted longer than 25 ms. mpv alone missed this symptom. The next
timing test should correlate texture readiness, GPUI submissions and X Present
completion serials before changing the decoder or render lead.

**Keyboard check.** In a separate focused, tiled run, eight seconds without
input averaged 59.41 non-skipped presentations/s with five gaps over 25 ms.
Eight seconds of targeted Shift key events roughly four times per second
averaged 59.57/s with four such gaps. Both had a 16.68 ms p95. The run
terminated before the second pair. This single pair cannot establish a
keyboard effect or a regression against the previous build.

**Separate resize failure.** With the UI test fixture's usual 45% player
allocation, a long title and wrapped controls left almost no visible video at
1280×900. Two floating samples fell to roughly one presentation per second.
In one run the rate went from 59.2 to 0.9 and back to 59.1 when tiled again.
X11 reported the floating window as unobscured. Increasing the allocation to
78% restored a visible picture at the same window size. The picture was the only flexible child
with a zero minimum height. Wrapped controls could consume all available space.

The split player now reserves at least 35% of its inner height for the picture
and scrolls overflowing details and controls below it. A private Xwayland
replay at 1280×900, 1.6× scale and 45% player allocation showed no picture on
the old release. The updated debug build kept a moving test pattern visible
while scrolling to the transport controls. The GPU suite checks picture
orientation, aspect and a minimum 50 px pattern height at 900×550 before
resizing back. This verifies layout recovery. The physical display timing
table above predates the fix.

### Tracing frame pacing on Linux

Set `GPUTUBE_FRAME_TRACE=1` for one playback session. The default is off.
Redirect stderr to a local file. Writing to a slow terminal can stall playback.
Keep the file private because other app diagnostics also use stderr.

```sh
GPUTUBE_GPU_VIDEO=1 GPUTUBE_FRAME_TRACE=1 target/debug/gputube 2>frames.log
python3 scripts/frame_trace.py frames.log
```

On X11, optionally record Present completions in another terminal. Use the
numeric window ID of the player. Stop the observer with Ctrl+C after sampling.
This helper requires the xcb and xcb-present development packages.

```sh
cc scripts/x11_present.c -o /tmp/x11-present $(pkg-config --cflags --libs xcb-present xcb)
/tmp/x11-present "$WINDOW_ID" >present.times
python3 scripts/frame_trace.py frames.log --present present.times --start "$START" --end "$END"
```

For native mpv, observe the child window that presents video and omit
`frames.log` from the command. For GPU textures, observe the GPUI window.
The analyzer excludes skipped completions from intervals and uses the X
refresh counter to count missing refreshes and same-refresh repeats.
These counts describe window presentations, not unique decoded frames.

For a controlled Vulkan comparison, unset `MESA_VK_WSI_PRESENT_MODE` and
launch a fresh process for each variant. Keep the same profile settings
and window dimensions.

```sh
GPUTUBE_GPU_VIDEO=1 GPUTUBE_FRAME_TRACE=1 GPUTUBE_TRACE_FIFO=0 ./run 2>default.log
GPUTUBE_GPU_VIDEO=1 GPUTUBE_FRAME_TRACE=1 GPUTUBE_TRACE_FIFO=1 ./run 2>fifo.log
grep '^blade-swapchain ' default.log fifo.log
```

The second command asks Blade to use FIFO on surfaces that normally use
`DisplaySync::Recent` when FIFO is available. The switch only works with
frame tracing enabled. It affects all such surfaces in the test process.
Check every `blade-swapchain` line, including after resizing. Each line
records the mode passed to a successful Vulkan swapchain creation.
It cannot detect a hidden driver override or a compositor's queue.

Use the same interval for both logs. START and END are monotonic seconds
(`python3 -c 'import time; print(time.monotonic())'`). Exclude startup and
resize transitions for steady-state tests. Analyze one player session at a
time because sequence numbers restart. The app records use microseconds.

```text
mpv update observed -> slot available -> render + GL flush -> UI adopts
                                                        | texture sequence
                                                        v
                      Blade draw -> acquire -> encode -> submit -> prior GPU wait

X11 observer         pixmap completions, skips and refresh counters
```

- `video-frame` records sequence, first pending update, render start, texture
  publication time and adoption. A zero update timestamp can occur on a resize
  redraw. The first interval includes scheduling, metadata and slot waits.
  mpv can pace inside render. GL flush queues work and leaves GPU completion
  to the semaphore.
- `video-draw` records sequence, draw number, draw start, acquired, submit
  start, submit return and end of the prior-frame wait. Repainting an overlay
  can reuse a sequence. A draw can include time blocked inside the driver.
- `video-dirty` records the first Linux GPUI notification or refresh that
  changes a clean window to dirty, with its source location. Later requests
  coalesce. The analyzer lists these transitions separately from redraws
  matched to a refresh callback. Keyboard dispatch can rebuild the scene
  synchronously before that callback. A trigger identifies the first request,
  not every UI change included in the resulting draw. Use one window per log.
- `video-decision` records when GPUI chose a path after running next-frame
  callbacks, followed by full redraw, presentation requested and input
  keep-alive flags. The analyzer counts the path only if Blade actually drew.
- `video-tick` records X11 window ID, timer callback start, lateness relative
  to its scheduled deadline, end of refresh, end of X event processing and
  nominal refresh period. Subtract lateness from start to recover the deadline.
  A callback finishing beyond the next deadline can make the timer skip a tick.
  The analyzer matches decisions to draws inside the refresh interval and
  skips attribution when multiple X11 windows appear. It reports long gaps
  with an intervening refresh separately from late callback starts.
- The observer records local receipt seconds, server timestamp in microseconds,
  refresh counter, mode and X11 serial. The analyzer uses receipt time to select
  the interval and server timestamps for gaps. It excludes Skip completions.
  X11 serials and texture sequences are independent. Compare distributions
  across stages without pairing individual events by index.

#### Follow-up after the resize fix

The instrumented debug build played a local 1080p60 H.264 pattern through
VAAPI with 45% player allocation. Both laptop samples were unfocused, on the
same Intel UHD 620 and 60 Hz desktop. The 1280×900 screenshot confirmed the
picture remained visible. Focus, build profile and tracing differ from the
earlier release samples, so use this run for diagnosis only.

| Window | Seconds | Draws | X non-skipped/s | Submission gaps >25 ms | X gaps >25 ms | mpv drops |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1920×1062 tiled | 8.71 | 517 | 59.33 | 6 | 5 | 4 |
| 1280×900 floating | 8.65 | 511 | 59.10 | 10 | 8 | 7 |

Every draw matched a distinct frame sequence. Neither sample had decoder
drops or X11 skips. In all 16 long submission gaps, the next texture was
ready within 1.72 ms of the previous submission. For 15 of them, adoption
followed within 0.2 ms and the wait from adoption to Blade draw lasted
23.6–34.3 ms. In the remaining case adoption took 33.74 ms. Typical
adoption-to-draw time was 14.2 ms. Pipeline stages overlap across frames,
so summing median waits would give a misleading frame time.

These results point to draw scheduling. Trace the X11 refresh deadline,
actual callback time and GPUI redraw decision next. Check whether a late
timer, a busy UI thread or a deferred redraw accounts for each gap before
changing refresh policy. Repeat in focused release builds. The earlier
X11 skips did not recur here and their cause remains open.

#### Release timing by refresh path

Same Intel GPU, local 1080p60 VAAPI pattern, 45% player allocation and tracing.
Each row covers 12.1–12.5 seconds after warmup. The isolated Xwayland window
held focus at 1.6× scale. The laptop test started focused but had lost focus
by both sample starts. Use the rows to localize delays within each environment.

| Release run | Callback lateness p95 | Full redraw median | Existing scene median | Long submissions ending in redraw / total | X11 skips |
| --- | ---: | ---: | ---: | ---: | ---: |
| Xwayland tiled | 0.17 ms | 10.69 ms | 0.06 ms | 11 / 12 | 0 |
| Xwayland floating | 0.16 ms | 10.46 ms | 0.07 ms | 10 / 10 | 0 |
| Laptop tiled | 0.17 ms | 7.44 ms | 0.04 ms | 6 / 7 | 26 |
| Laptop floating | 0.64 ms | 11.37 ms | 0.07 ms | 9 / 10 | 134 |

Redraw and existing-scene times measure the decision through entry into
Blade, excluding GPU work. A long submission interval exceeds 25 ms.
The next refresh generally starts on time, but the UI work can delay submission
by another 7–11 ms. The longest laptop redraw took 27.40 ms. Only two of 39
long intervals had an intervening refresh without a video submission.

Full redraws came about once a second. `GpuTube::tick` currently notifies the
root view when the integer playback second changes. Isolate that progress
update next. Check the timestamp, seek bar, timed overlays and subtitles
before and after. Keep pause, seek, chapter and loading changes immediate.
The trace establishes the cost of the redraw, but does not identify which
notification triggered each one.

X11 also skipped 134 presentations during the floating laptop sample with
only ten long app-side intervals. That requires a separate presentation
experiment. The display server can discard an older queued picture even
when the app submits at a steady cadence.

#### FIFO screening experiment

Blade requests `DisplaySync::Recent` by default. The Vulkan backend prefers
MAILBOX where supported. For a short comparison, only the child test process
requested FIFO via `MESA_VK_WSI_PRESENT_MODE=fifo`. The app did not query the
driver to verify the effective mode. FIFO queues pictures in order and may
increase latency or block image acquisition.

| Focused Xwayland | Default X gaps >25 ms / second | FIFO request X gaps >25 ms / second | FIFO request app gaps >25 ms |
| --- | ---: | ---: | ---: |
| Tiled | 14 / 12.34 s = 1.13 | 0 / 9.27 s = 0 | 2 |
| Floating | 35 / 12.38 s = 2.83 | 2 / 9.32 s = 0.21 | 8 |

Tiled acquisition p95 with FIFO requested reached 3.16 ms. All ten remaining
long submission gaps ended in full redraws. In the unfocused laptop tiled
sample there were zero skips and one long completion gap over 9.48 s.
The workspace changed during the floating sample, so it was discarded.
These single short runs do not establish input latency or consistent gains.
Keep the default until repeated alternating trials cover floating playback,
pause/seek response and UI latency. Avoid a system-wide Mesa override.

#### Progress-only repaint

On ordinary consecutive playback seconds the GPU player reuses the layout,
hitboxes and event listeners. GPUI records the paint ranges for the clock,
seek fill and active thumbnail during a full draw. It replays the surrounding
scene into a scratch scene, paints the changed values under the original
clip and opacity, sorts the batches and swaps the completed scene in. It
still submits the scene through the usual renderer. This saves CPU layout
work without changing how frames reach the display.

```text
mpv state changes
  ├─ controls, seek, timed picker, history boundary or minute → normal redraw
  └─ consecutive playback second
       ├─ dirty window or missing video surface → normal redraw
       ├─ no progress paints in a clean video scene → keep the scene
       └─ repaint fixed-size controls
            ├─ wider label or changed paint count → discard and redraw
            └─ same layout → present updated scene on the usual refresh
```

The thumbnail uses history progress. A transition into Continue Watching
or the finished state can change the list itself and takes the full path.
An open chapter or transcript picker still updates its active line normally.
mpv continues to render the video and subtitles. A full layout at each minute
limits the lifetime of per-second shaped text retained by the window cache.

**Initial release comparison.** Focused Xwayland on Intel UHD 620 with VAAPI,
a local 1080p60 H.264 pattern, 1.6× scale and a 78% player allocation to keep
inline controls visible. Each build ran twice, in A/B then B/A order. Each
run had about 12 seconds tiled and 12 seconds floating. Tracing was enabled.
These samples precede the follow-up for the Continue Watching countdown.

| Across four intervals per build | Before | Progress repaint |
| --- | ---: | ---: |
| Full redraws during playback | 50 | 5 |
| App submission gaps over 25 ms | 16 | 2 |
| X non-skipped completion gaps over 25 ms | 80 | 22 |
| Tiled CPU, mean % of one core | 19.68 | 16.75 |
| Floating CPU, mean % of one core | 17.22 | 19.20 |

CPU varied by layout and X completion gaps varied between runs. One floating
baseline accounted for 63 of the 80 long X gaps. The clearest result is fewer
full draws. No change was made to the X11 refresh timer or Vulkan present mode.

**Follow-up verification.** The active Continue Watching row now reserves
space for a countdown alongside the truncated metadata. In a separate
72-second fixture on the final debug and release builds, the row appeared after 30 seconds. Weston output
showed 0:39, 0:35 and 0:33 remaining as the seek fill and both thumbnail
strips advanced. Three external SRT cues appeared in order and cleared.
Direct X11 window captures occasionally repeated an entire old frame under
Xwayland, so use compositor screenshots for this check. The automated GPU
suite also compares the elapsed clock and inline seek fill across two
screenshots with no intervening input.

#### Alternating presentation trials after the progress repaint

Tested the same optimized release binary with the Mesa override unset and
with `MESA_VK_WSI_PRESENT_MODE=fifo` set only for the test client. The
override requests FIFO. The effective driver mode was not independently
queried. All samples used a focused window in private i3 on Xwayland under
headless Weston, Intel UHD 620, VAAPI, 1.6× scale, 78% player allocation,
null audio and frame tracing. Nothing changed in the desktop configuration.

Four paired runs used the order default/FIFO, FIFO/default, FIFO/default,
default/FIFO. One interrupted pair was restarted and only complete pairs
were counted. Each launch played a local 1080p60 H.264 pattern at 1×.
After warmup, sample roughly nine seconds tiled (1920×1080), then nine
seconds floating (1280×900) after allowing two seconds to settle. Count
server gaps over 25 ms between consecutive non-skipped X Present
completions. CPU is process time divided by measured wall time, as a
percentage of one core. The two window sizes used Flip and Copy respectively.

| Window and mode | Presents/s | X gaps >25 ms | App gaps >25 ms | mpv drops | CPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| Tiled default | 59.97 | 3 | 3 | 2 | 23.76% |
| Tiled FIFO request | 59.88 | 2 | 5 | 5 | 23.11% |
| Floating default | 59.72 | 47 | 13 | 12 | 24.41% |
| Floating FIFO request | 59.91 | 4 | 5 | 3 | 26.13% |

Each row covers about 37.5 seconds. There were no decoder drops or
X11 Skip completions. Long gaps can occur when completions bunch up.
The four floating gap counts were 1, 26, 10, 10 for the default and
1, 0, 2, 1 for FIFO. Removing the most extreme pair still leaves 21
versus 4. In that extreme default run, 25 of the 561 completions shared
a refresh counter with another completion. App submission gaps over 25 ms
were zero in that same run.

**Keyboard response.** While playing in the floating window, time from
starting `xdotool key --delay 1` to an X11 root pixel changing at the
expected location. Test eight open/close cycles and eight forward/back
cycles per launch. Quick Jump covers the bright test patch and Escape
reveals it. For seeks, use the Vim bindings period and comma. A central
patch alternates white and green every ten seconds in the local clip,
with H.264 keyframes every second. Require the destination color and
record mpv's position. Reset to one second before each group. Poll with
a 1.5 ms sleep between reads. Each cell below shows median / p95 in ms
over 32 observations. These timings include key injection and X reads.
They measure client-visible changes and exclude network delay and physical
panel scanout.

| Action | Default | FIFO request |
| --- | ---: | ---: |
| Open Quick Jump | 84.9 / 97.4 | 81.0 / 94.6 |
| Close Quick Jump | 61.1 / 88.3 | 63.6 / 116.6 |
| Seek forward 10 s | 81.3 / 115.7 | 81.4 / 124.5 |
| Seek back 10 s | 74.4 / 113.1 | 75.8 / 110.4 |

**Space key.** In a separate set of four launches (default, FIFO, FIFO,
default), detect the switch between the Play triangle and Pause bars at a
calibrated pixel, then confirm the expected mpv state. For 20 presses per
direction per mode, the median pause/resume icon delays were 264/252 ms
with the default and 254/261 ms with FIFO requested. The fixed 190 ms wait
after each icon change can synchronize key events with the polling loop.

A follow-up varied the wait between about 110 and 357 ms and queried
mpv's pause flag over local IPC roughly every 5 ms until it changed.
Each mode had ten pause and ten resume events. The medians below pool
both directions. The last column is the median of paired differences.

| Mode | Key to mpv state | Key to icon change | State to icon |
| --- | ---: | ---: | ---: |
| Default | 28 ms | 181 ms | 146 ms |
| FIFO request | 24 ms | 209 ms | 182 ms |

This measures the transport icon and mpv state, not the time when the
picture or audio stopped. The normal player poll in `src/app/mod.rs` has
a 250 ms cadence. `toggle_play` in `src/app/playback.rs` delegates to the
player, and the icon reads the sampled state. The lag fits that cadence.
The [pause experiment](#event-driven-pause-feedback) below isolates this
delay and checks how the icon behaves when mpv changes state externally.

**Decision.** Keep the current default. FIFO deserves a physical floating
window trial. It reduced long X gaps in this setup, but increased floating
CPU by 1.72 percentage points of one core. Tiled results were close and
there was no consistent keyboard advantage. A focused hardware run should
verify the active swapchain mode and measure input through display output
before changing the policy. No global or application override was installed.

#### Event-driven pause feedback

Pressing Space reached mpv quickly. The icon could spend another quarter
second waiting for the app to ask mpv what happened. On the GPU texture
path, mpv now wakes the existing reader when its `pause` property changes.
This also covers changes from another controller.

```mermaid
flowchart LR
    A[Space or external control] --> B[mpv changes pause]
    B --> C[Queue one wake]
    C --> D[Read latest state in background]
    D --> E{Same active video?}
    E -->|Yes| F[Update pause flag and redraw]
    E -->|No| G[Discard stale result]
    H[250 ms timer] --> I[Regular player and history updates]
```

The render thread never waits for the UI. Several changes can share one
pending wake because the reader asks for the latest value. The app checks
the load generation and file path. For native SABR it checks the active
transport address because the displayed URL has already been converted
to the YouTube URL. The regular timer still handles history and feed work
and recovers missed notifications. No faster idle timer is required.

| Measured interval | Before median | After median | Before p95 | After p95 |
| --- | ---: | ---: | ---: | ---: |
| Space to observed mpv state | 24.8 ms | 23.9 ms | 37.5 ms | 35.0 ms |
| Observed state to icon | 152.6 ms | 46.4 ms | 280.0 ms | 74.2 ms |
| Space to icon | 177.8 ms | 72.2 ms | 298.7 ms | 100.8 ms |

Each row summarizes individual samples independently. At p95, 95% of
keypresses had visible feedback within about 101 ms in the new build.
The slowest took 114 ms, down from 330 ms.

**Method.** Four release launches in old/new/new/old order, each with
12 pause/resume pairs at varied intervals. All 48 samples per build
captured both transitions. A focused 1280 × 900 floating window played
the same local 1080p60 H.264 clip with VA-API and null audio on Intel
UHD 620 under nested Xwayland. The presentation policy stayed unchanged.
The probe timed simulated Space input, queried mpv over IPC and sampled
a pixel that distinguishes the play triangle from the pause bars.
These numbers include input injection and sampling delay. They measure
client pixels and player state, leaving physical display timing, audio
latency, live SABR and frame pacing unmeasured.

**Additional checks.** All six bursts (34 presses total) settled on the
expected icon and player state after 450 ms. Four external IPC changes
appeared in 29–69 ms. An invalid pause value left both unchanged.
A unit test covers matching and stale SABR addresses, idle samples and
preserving unrelated state. The SABR address check was added after the
local clip measurements.

#### Where pause feedback spends time

The previous 46 ms median from observed mpv state to icon varied between
runs. Two fresh release launches with the same window and an independently
generated 1080p60 fixture measured **29.5 ms** for that interval. Only
diagnostics changed for this local path. These runs do not establish a
speedup. The useful comparison is between stages of the same keypress.

```mermaid
flowchart LR
    E[libmpv event drained] -->|5.1 ms| N[GPUI notified]
    N -->|7.0 ms| V[Changed view starts]
    V -->|4.8 ms| B[Blade starts draw]
    B -->|0.4 ms| S[Submission returns]
    S -->|9.1 ms| P[Icon pixel observed]
```

| Stage, 48 measured toggles | Median | p95 |
| --- | ---: | ---: |
| Simulated input to application toggle | 10.67 ms | 24.75 ms |
| Toggle to pause event on render thread | 1.20 ms | 17.14 ms |
| Event to UI wake | 0.11 ms | 13.35 ms |
| Dispatch background query | 0.06 ms | 0.16 ms |
| State IPC including parsing | 1.08 ms | 2.47 ms |
| Reply to UI notification | 0.14 ms | 9.60 ms |
| Notification to changed view | 7.02 ms | 14.67 ms |
| View start to Blade draw | 4.77 ms | 12.22 ms |
| Draw through submission return | 0.43 ms | 0.96 ms |
| Submission return to sampled pixel | 9.13 ms | 15.21 ms |
| **Pause event to sampled pixel** | **29.93 ms** | **42.57 ms** |
| **Simulated input to sampled pixel** | **47.41 ms** | **73.66 ms** |

Each percentile is computed independently. Long waits can occur on
different sides of the query, so adding the individual medians misses
some delay. The last stage includes queued GPU work, nested Xwayland
presentation and pixel sampling. It does not isolate scanout. The event
timestamp is when the render thread reads the change. The external IPC
probe samples state independently and can observe it earlier or later.

**Reproduce the internal trace on Linux.** Run one local GPU video in one
window with `GPUTUBE_FRAME_TRACE=1` and stderr redirected to a file. Wait
for steady playback, then alternate Space presses, letting each icon
settle. Run `python3 scripts/frame_trace.py frames.log`. The pause section
matches a toggle to the next property wake, query, notification, changed
view and video submission. It reports the matched fraction. Use isolated
inputs because events have no command IDs. An unrelated timer can update
the icon first. The external key and pixel timings require a separate
probe as described above. The table excludes two calibration presses per
launch that also appear in the internal trace.

**Next experiment.** Keep IPC and the presentation policy. Compare the
current full view redraw with invalidating just the playback controls.
Check whether the changed view reaches the same refresh deadline more
often, and track CPU, video submission gaps and stale icons alongside
latency. At 60 Hz one missed refresh costs about 16.7 ms. Reducing the
1 ms state query alone offers little benefit unless it avoids that miss.

#### Inline pause icon experiment

The experiment reused the progress painter for the play/pause SVG. The
existing button kept its hit area. If the scene was dirty, the app requested
a full redraw. In two sets of four release launches (ABBA then BAAB) the
specialized path ran on 81 of 96 measured keypresses. Each launch used the
same local 1080p60 fixture, 1280 × 900 floating window and 1.6× Xwayland
scale. Each included seven seconds of steady playback followed by twelve
pause/resume pairs. Delays between keypresses varied on a fixed schedule.

| Metric | Baseline e71cd90 | Experimental build |
| --- | ---: | ---: |
| Space to icon, median | 39.21 ms | 39.75 ms |
| Space to icon, p95 | 63.27 ms | 92.15 ms |
| Pause event to icon, median | 24.97 ms | 24.21 ms |
| Steady X Present gap, p95 | 17.01 ms | 17.76 ms |
| Steady gaps over 25 ms | 17 / 1846 | 46 / 1799 |
| Steady CPU, range in % of one core | 14.41–19.35 | 15.33–25.73 |

**Decision.** Discard the SVG optimization. The CPU ranges overlap, the
median gain is negligible and the slowest responses got worse. Background
load varied and one experimental run included a 191 ms presentation gap.
These short runs cannot establish the cause. The experimental build also
included the delayed metadata fix below. The fixture played from disk.

#### Delayed first frame

A localhost server sent the first 32 KiB of a fast-start MP4 and held the
rest for three seconds. During replacement mpv exposed width and height
without gamma or pixel format. Its output parameters still described the
previous picture. Using those as a fallback would risk displaying HDR
through the SDR path.

The old one-second deadline forced native playback. Allow up to ten
seconds while waiting for the first decoded pixel format. Once available,
limit any remaining wait for gamma to one second. Repeated updates cannot
extend the deadline. The delayed H.264 fixture now stays on shared textures
and reports VA-API and bt.1886. The Linux GPU suite exercises the delay
and verifies the SDR → HDR → SDR transition. A PQ or HLG video uses
native playback for that video ID, including any reload of the same
video. A different video gets a fresh texture host and a cleared fallback
reason. A genuine renderer error still disables textures for the session.

#### Inline video and hover controls (#208)

The native and GPU players share the same inline layout. The title,
channel and actions keep their space. A wide, shallow pane leaves black
bars beside the centered picture to preserve its aspect ratio. Reserving
the full 16:9 height first pushed the actions out of view on a desktop
with fractional scaling, so we reverted that experiment.

With hover controls enabled, mpv draws into a texture the size of the
whole player in physical pixels. It fits the picture and draws its own
black bars, just as on a native surface. The original Lua layout now sees
the same canvas for drawing and hit testing. The seek bar can span the
side bars, and the buttons stay along the bottom even with a bar below
the picture. The earlier picture-only approach made the buttons too
large and dropped controls that would have fit the full pane.

The renderer keeps the previous texture pair during a drag and switches
120 ms after the last pane change, even when paused. The source-sized
policy remains available for oversize panes beyond the texture limits.
A large window with a low-resolution video can now require more texture
memory when hover controls are enabled. Decode resolution is unchanged.

A local 1080p60 fixture at 1.675× X11 scaling produced matching mpv
`osd-dimensions` on native and GPU playback. A 1099×493 pane had 111
and 112 pixels of side padding. A 617×423 pane had 38 pixels above and
below. The wide-pane button positions matched in both screenshots,
including ten-second skips and PiP. The same click set volume to 59.21%
on both paths. This checks geometry, not frame pacing or energy use.

The Linux GPU test checks both wide and tall panes and seeks from the
black margins of a paused video. The delayed-start test uses only loopback.

### Adaptive texture sizes with hover controls off

For a 1920×1080 stream in an 827×372 physical pane, the visible picture fits
within 662×372. Two 960×540 textures cover that picture with room for text.
The decoder still produces 1080p. A 2560×1440 source can now use the same
size via the new three-eighths step. A 1280×720 source keeps its original size.

```mermaid
flowchart TD
    A[Physical pane] --> B{Hover controls enabled?}
    B -->|Yes| C[Keep the full pane including black bars]
    B -->|No| D[Find exact aspect ratios covering the visible picture]
    D --> E[Require at least 960 pixels on the long edge]
    E --> F{Source at most 2,073,600 pixels?}
    F -->|Yes| G[Only shrink if at least 75% of texture pixels are saved]
    F -->|No| H[Allow intermediate steps]
    G --> I[Grow immediately and shrink with headroom]
    H --> I
```

With hover controls enabled, the example pane already uses two 827×372
textures, about 2.35 MiB of RGBA8 pixels. The controls need that canvas for
native-sized drawing and click targets. The table covers hover controls off.

Compared release `31703ea` with the adaptive policy using a local H.264
1080p60 fixture, Intel UHD 620, VA-API and a private Xwayland session with
i3 and headless Weston. Four launches per build alternated order. Each run
sampled three seconds of playback after one second of warmup, then 12 exact
paused seeks. Figures are medians, with seeks pooled by build.

| Metric | Previous | Adaptive |
| --- | ---: | ---: |
| Shared RGBA8 texture pair, logical size | 15.82 MiB | 3.96 MiB |
| Sum of i915 resident memory across app DRM clients | 292.4 MiB | 281.0 MiB |
| Process RSS | 182.0 MiB | 183.2 MiB |
| GPU render-engine busy time | 48.6% | 43.8% |
| CPU, one core | 25.1% | 24.5% |
| GPUI video submissions in three seconds | 179.5 | 180 |
| Paused seek to next video submission, median | 24.6 ms | 22.7 ms |
| Paused seek to next video submission, p95 | 38.0 ms | 39.7 ms |

The 75% reduction applies to texture pixel storage. Driver counters include
intermediate buffers and can count shared allocations across clients. RSS
also includes unrelated allocations. The test did not measure physical
memory bandwidth or screen scanout. Earlier downscaling trials increased
median seek latency by about 9 ms. This sample did not reproduce that
median regression, though p95 was slightly higher.

### Memory after seeking

On glibc the renderer counts mpv seek events, including jumps issued via IPC. After
four or more seeks, it waits for 750 ms without a render message or pending picture,
then asks glibc to return free pages once. Frames and new commands postpone this
work. The thread goes back to a blocking receive after cleanup. Other libc
implementations use the ordinary blocking receive throughout.

A rapid sequence can still raise peak resident memory. Resizing a paused 4K frame
25 times without seeking kept RSS around 217 MiB after warm-up. Repeated seeks
grew RSS on direct VAAPI, copy decoding and software decoding. An allocator probe
showed over 300 MiB of free heap with about 84 MiB in use. Reclaiming the free
pages cost up to 20 ms in that probe, so doing it after each frame or seek would
hurt responsiveness. With cleanup enabled in the release build, 60 rapid 4K seeks
reached 549 MiB RSS, then fell to 218 MiB within one second of idling.

### Recovering after a broken local download

Run the release-compatible check in a private Weston/Xwayland session.

```sh
TEST_APP=target/release/gputube E2E_GPU_HWDEC=vaapi E2E_GPU_RECOVERY=1 \
  python3 -u tests/ui_gpu_linux.py
```

The test alternates corrupt MP4 files and valid local downloads. Once mpv
is idle it selects Next immediately, after four seconds and after sixteen
seconds. Those delays cover the initial failure, retry and timeout. Each
successful load must match its title and path, use GPU textures and show the
test pattern after a window resize. With playback paused, a white patch must
appear at 22 seconds and disappear at 10 seconds. Playback must then resume.

An earlier run on `b024f77` reported a paused position of 22 seconds while
the patch was missing. The trace showed GPUI adopting sequence 94 just
before the video was hidden. Blade never submitted that sequence. On the
next load Blade submitted sequence 95 repeatedly (122 draws) while the
producer waited for the other slot. The 50 ms recovery timer could only
redraw the same picture.

```text
Producer signals texture → GPUI adopts it → Blade samples it → GPU releases it
                                  │
                        player hidden before draw
                                  ↓
                     ready signal remains unconsumed
                                  ↓
                  retire the pair on visibility refresh
```

The UI clears its ready index when it adopts a texture. The renderer tracks
whether a draw has actually sampled the texture. On visibility refresh the
producer now checks both pieces of information. If a signal is still waiting
for a draw, it retires the pair instead of trying to reuse that signal.
Ordinary playback and already sampled pairs keep the existing path.

### Playback and resource stress test

Run this from the repository root in the development shell after a release build.
A positive duration selects the stress run instead of the usual screenshot tests.
Use the hardware ICD and decoder for the machine under test.

```sh
TEST_APP=target/release/gputube E2E_GPU_HWDEC=vaapi E2E_GPU_STRESS_SECONDS=300 \
  python3 -u tests/ui_gpu_linux.py
```

The test creates a private Weston/Xwayland session, profile and local downloads.
Each item points to a different hard link to one 14-second H.264 1080p60
pattern. This exercises the real player replacement path without network
variability or storing 121 copies of the video. The test verifies both the
title and mpv path on every switch. It samples the app process, excluding the
compositor and test driver.

```text
Loop playback → pause → 120 seeks → idle → 20 fullscreen transitions
   → resume → 3 × (40 video changes → pause → measure)
   → 5 seeks → idle → resume → quit → check IPC cleanup
```

Each JSON sample reports Linux resident memory (RSS) in KiB, open file
descriptors, threads, and unique DRM clients. Driver memory counters appear
when available. Shared buffers can appear in more than one DRM client, so
do not add those counters to RSS or interpret them as physical VRAM.
The guard compares switches 10 and 120, allowing four extra descriptors,
four threads and one DRM client for transient work. Memory is reported
separately because allocator and driver behavior vary across machines.

**Release measurements on Intel UHD 620 with direct VA-API, commit
`0c5e63e`.** The initial five-minute run sampled the player 59 times after
startup. All samples had 57 open descriptors, 50 threads and four DRM
clients. The first and last playback RSS samples were 195 and 249 MiB.
After 120 paused seeks RSS went from 263 to 199 MiB in two seconds.
After 40 switches RSS fell from 323 to 271 MiB on pause and stayed there
after another five seeks. This first run used a 40-item queue. The regular
UI regression suite ran concurrently for part of the playback window.

**Extended replacement run.** With a 15-second initial playback window,
the extended test performed 120 paused seeks, 20 fullscreen transitions
and 120 verified Next operations in one process. It paused for three seconds
at each checkpoint. The last column is i915 resident memory summed over DRM
clients, rounded to MiB.

| Replacements | Playing RSS (MiB) | Paused RSS (MiB) | Paused FDs | Threads | DRM clients | Driver MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 40 | 308 | 268 | 53 | 54 | 4 | 211 |
| 80 | 312 | 265 | 53 | 54 | 4 | 217 |
| 120 | 318 | 266 | 53 | 54 | 4 | 212 |

The paused baseline stayed about 75 MiB above the 191 MiB measured after
the initial seek test. It did not grow consistently between checkpoints.
Five more seeks and a pause left RSS at 266 MiB. The player resumed,
exited successfully and removed the CLI, mpv and helper sockets. A separate
SIGTERM test also verified cleanup of the player and private compositor.
These results cover a single local codec, driver and display path. They
cannot rule out slow leaks or explain which buffers account for the higher
baseline. No allocator or rendering policy was changed.

#### Release verification after the hidden-frame fix

[Resource samples](gpu-video-recovery-stress.csv) cover the patched release
on Intel UHD 620 with direct VA-API, the default presentation mode, local
1080p60 H.264 and private Weston/Xwayland. Frame tracing was off. Three
separate recovery launches passed all nine corrupt-to-valid transitions,
including 18 checks of the paused seek marker.

The `soak-fixed` process completed 300 seconds of playback, 120 paused seeks
and 20 fullscreen transitions. Across 59 playback samples, RSS rose from
194.4 to 243.9 MiB. Two seconds after the seek burst it was 199.6 MiB.
The playback samples had 57–60 file descriptors, 51–52 threads and four
DRM clients. Recovery tests ran concurrently for part of this phase.
The runner received SIGTERM after the switch-100 sample. The source of
the signal is unknown. This run cannot verify shutdown.

The independent `switch-fixed` run used `E2E_GPU_STRESS_SECONDS=15` and
passed the complete sequence including 120 verified switches, five final
seeks, resume, exit and socket cleanup.

| Switches | Playing RSS MiB | Paused RSS MiB | Paused FDs | Threads | DRM clients | Driver resident MiB, paused |
|---|---:|---:|---:|---:|---:|---:|
| 40 | 309.2 | 260.9 | 53 | 51 | 4 | 212.6 |
| 80 | 315.0 | 262.0 | 52 | 51 | 4 | 212.6 |
| 120 | 314.8 | 262.8 | 53 | 51 | 4 | 214.6 |

The final pause after five more seeks measured 261.7 MiB, compared with
190.4 MiB after the first seek burst. No sustained descriptor, thread or
DRM client growth appeared. The following experiment investigates the
higher RSS at matched pauses.

### Memory retained after video switches

**Keep the current allocator settings for this PR.** The extra resident
memory appears to come mostly from glibc retaining reusable heap space.
The measurements do not show a large leak per video ID. They cannot rule
out smaller leaks or identify which library made each allocation.

#### Where the memory went

[Allocation samples](gpu-video-allocator.csv) come from the Linux release
build at `b1d739f` on Intel UHD 620 with direct VA-API and private
Weston/Xwayland. Each run started on the same initial clip and used 40
Next operations. The two-ID queue alternated between two hard links.
The distinct queue used 40 links to the same 14-second H.264 1080p60 file.

| Queue | Initial RSS | After 20 fullscreen transitions | Final RSS | Arena space in use, initial → final | Free arena space, initial → final |
|---|---:|---:|---:|---:|---:|
| Two IDs | 190.0 | 190.9 | 259.4 | 61.4 → 66.3 | 11.8 → 99.0 |
| 40 IDs | 189.9 | 191.1 | 260.8 | 61.6 → 67.2 | 10.4 → 101.1 |

All memory values are MiB. In the two-ID run, anonymous mappings outside
the main heap grew from 54.1 to 125.4 MiB. File-backed code mappings were
almost unchanged. Driver-reported resident memory ended below its initial
value in both runs. Free heap capacity includes nonresident pages, so it
cannot be added to RSS or subtracted from it to estimate live data.

With fullscreen transitions omitted, the two-ID run still rose from 189.7
to 254.1 MiB. A separate `malloc_trim(0)` after the existing quiet-period
cleanup brought it to 254.0 MiB. More frequent trimming has little support
from this result. Two diagnostic launches changed one glibc setting each.
Two arenas ended at 203.6 MiB and a 128 KiB mapping threshold at 194.1 MiB
before the extra trim.

#### Switching speed without the allocation probe

[Per-switch measurements](gpu-video-allocator-switches.csv) cover two
launches of each configuration, 20 switches per launch using the two-ID
queue and no fullscreen transitions. The order was default, two arenas,
mapping threshold, then the reverse. Only the test app received the
allocator setting. Each launch resumed for eight measured seconds with
zero mpv drops.

| Setting | Mean final RSS, MiB | Switch median / p95, ms | Mean CPU time per switch, ms | Mean playback CPU, one core = 100% |
|---|---:|---:|---:|---:|
| Default | 249.7 | 802 / 815 | 216 | 29.1% |
| `MALLOC_ARENA_MAX=2` | 199.6 | 756 / 822 | 204 | 27.1% |
| `MALLOC_MMAP_THRESHOLD_=131072` | 193.9 | 803 / 901 | 232 | 23.0% |

The two-arena setting saved about 50 MiB with similar p95 timing. The
mapping threshold saved another 6 MiB, but the slowest switches took
longer. The switch timer includes CLI startup and polling every 80 ms
until the title, path, active GPU backend and advancing mpv position
matched. It cannot resolve small differences or measure first visible
pixels. Playback CPU samples are short. Both settings affect the whole
process, including GPUI and decoding. Test two arenas under concurrent
browsing, live playback and repeated seeks before considering a default.

#### Measurement details

A temporary variant of `run_stress` in `tests/ui_gpu_linux.py` took a
paused baseline after two seconds of playback. At switches 2, 10, 20
and 40 it sampled playback after 650 ms, paused for two seconds, then
repeated exact seeks to 4, 9, 2, 8 and 3 seconds. Each target had to match
within 60 ms. The initial, post-resize and settled checkpoints all used
this seek burst followed by two seconds idle. The final measurement
repeated the burst once more. In runs without fullscreen changes the
`after-resize` row represents a second baseline.

The allocation probe sampled glibc `mallinfo2` every 200 ms in a diagnostic
thread. The nearest sample supplied arena bytes in use, free arena bytes
and independently mapped bytes. Linux process status supplied RSS and
`smaps` supplied the mapping breakdown. Those reads were asynchronous.
The `gpu` column counts CPU mappings named under `/dev/dri`. The separate
`drm` column sums driver resident counters by client. The unprofiled runs
used process CPU ticks and the same playback and seek checks. All eleven
launches completed and passed the shutdown checks.

## Adaptive texture sizing results (before direct VAAPI)

Compared with the previous GPU texture build in a 1280×900 Xwayland session on Intel
UHD 620. Both used the optimized development profile, a local synthetic H.264 4K24
clip in split view, and VAAPI copy decoding. These are medians from two playback trials
and 12 paused seeks per build. The seek timer stopped when the displayed pixel changed.

| Measurement | Previous | Adaptive |
| --- | ---: | ---: |
| Two RGBA8 images, pixel data only | 63.3 MiB | 4.0 MiB |
| Process resident memory | 312 MiB | 295.5 MiB |
| Launch to first visible frame | 1211 ms | 1149 ms |
| Paused seek to visible change | 86.5 ms | 106 ms |
| Visible updates per second | 24 | 24 |
| Reported frame drops over four seconds | 0 | 0 |
| CPU as a percentage of one core | 77.2% | 87.7% |

The reliable gain is smaller render targets. CPU varied from 64% to 90% on the previous
build alone. Treat short timing samples as preliminary. These runs used the copy path throughout.

## Keeping controls responsive during texture reuse

At 60 fps a new frame arrives about every 16.7 ms. The previous producer spent
about 15 ms of that interval waiting for a texture and checked it every 10 ms.
That left pause events queued behind the picture. The new producer handles those
events during the wait. The next frame still needs the same GPU completion check.

Release build comparison against `0400302` on Intel UHD 620 with Mesa and VA-API,
local 1080p60 H.264, nested Xwayland, frame tracing enabled. Three alternating
pairs per setting, five seconds of playback per run after warmup, then 12 paused
seeks and 12 pause cycles per run. Each cell shows previous → new.

| Measurement | Hover on (827×372) | Hover off (960×540) |
| --- | ---: | ---: |
| Median pause event (ms) | 7.05 → 1.11 | 6.56 → 0.71 |
| 95th percentile pause event (ms) | 15.96 → 9.40 | 17.02 → 6.66 |
| Median voluntary context switches/s on GL thread | 246 → 187 | 242 → 190 |
| Median frame submission interval (ms) | 16.68 → 16.68 | 16.68 → 16.68 |
| 95th percentile submission interval (ms) | 17.50 → 17.85 | 18.28 → 17.64 |
| mpv drops across three playback windows | 3 → 9 | 12 → 2 |
| Median paused seek to next draw (ms) | 22.41 → 22.74 | 23.59 → 27.30 |
| Median CPU (% of one core) | 19.8 → 20.6 | 22.7 → 22.4 |
| Median GPU render engine busy (%) | 44.4 → 44.5 | 48.7 → 44.7 |

Pause timing starts just before sending mpv the IPC pause request and ends at
`video-pause event` on the GL thread. It excludes keyboard handling and display
latency. Submission intervals use consecutive `video-draw` submission timestamps.
The first draw after a seek can still show the old picture. These short runs
support faster event handling. Drops varied from zero to seven per run, and the
results do not establish smoother playback, faster seeks or lower CPU use.

### Skipping an empty progress repaint

With mpv hover controls there is no inline clock. If no changing thumbnail
or countdown is visible either, GPUI has no progress paint callbacks. It
used to report failure on every ordinary second, forcing a full redraw.
A clean scene with one video surface and no progress paints now returns
success without requesting a presentation. Dirty windows and layout changes
retain their normal redraw path. The app still handles history boundaries,
seeks and pause changes separately.

Release comparison against `16144cf` on Intel UHD 620 with VA-API and nested
Xwayland. Each row totals two eight-second windows per build in opposite
orders, after a one-second warmup. A local 1080p60 H.264 clip ran for 15 s
or was repeated to 45 s. The player treats the last 15 s as finished for
history, so the short clip has no changing thumbnail. Only complete pairs
are included. An interrupted pair was repeated.

| Scene | Full redraws, old → new | Submission gaps over 25 ms | mpv drops |
| --- | ---: | ---: | ---: |
| Short, hover controls | 18 → 3 | 27 → 11 | 21 → 10 |
| Short, inline controls | 9 → 3 | 55 → 10 | 82 → 15 |
| Long, hover controls | 6 → 5 | 17 → 14 | 18 → 17 |

Both short hover runs avoided the recurring full redraw. System load varied.
One old inline run alone accounted for 77 drops. Inline controls still paint
progress, so their numbers illustrate variability and cannot establish a
speedup from this change. Submission timing does not measure physical scanout.

### Combining progress and video in the same refresh

At 60 Hz each refresh has about 16.7 ms. The progress painter sometimes
finished just before a video frame arrived. GPUI used one flag for both a
pending repaint and a new scene. A pending repaint could therefore block
texture replacement and trigger a full layout. In one baseline trace the
clock update and video work overlapped. The full redraw took 20.5 ms from
the refresh decision to Blade, and the submission gap reached 37.3 ms.

The window now records what it needs to present. A progress-only repaint
keeps the existing video texture. If another frame is ready before the
refresh, GPUI updates the texture in both the scene and its replay record.
If no frame arrives, the progress update still goes to the display.

```text
Idle ── progress repaint ──► Progress ── matching frame ──► Scene
  │                             │                             │
  └── new frame or full draw ───┼────────────────────────────►│
                                └── present ──► Idle ◄── present
```

A progress tick never changes Scene back to Progress. This protects the
one-shot semaphore of an unpresented frame. Dirty windows and unmatched
textures still take the normal paint path. The change leaves the X11 and
Wayland refresh schedules, GPU completion checks and texture count intact.
With tracing enabled, `video-progress-merged` identifies the frame sequence
and timestamp. The analyzer counts its first submission once, even when
the same scene is later presented again.

**Release comparison with `47fff6f`.** Intel UHD 620 with Mesa, VA-API and
nested Xwayland. The same 1080p60 H.264 testsrc2 clip (x264 ultrafast, GOP
120, CRF 23, a 14 s clip repeated three times) played in each run. Each row
totals two ten-second windows per build, alternating the order. The small
player started measurement one second after playback began and the large
player after 350 ms. Compare builds within each row. Tracing was enabled.

| Texture and controls | Full redraws | Submission gaps >25 ms | mpv drops | 99th percentile interval (ms) |
| --- | ---: | ---: | ---: | ---: |
| 827×372 hover | 5 → 1 | 4 → 1 | 5 → 0 | 19.92 → 19.10 |
| 960×540 inline | 2 → 1 | 1 → 0 | 1 → 1 | 19.09 → 18.73 |
| 1422×728 hover | 5 → 5 | 2 → 4 | 2 → 2 | 18.79 → 19.56 |
| 1920×1080 inline | 13 → 4 | 9 → 0 | 9 → 0 | 23.31 → 18.02 |

All 17 combined updates reached submission without a full layout. The
pooled median interval stayed at 16.68 ms. The 95th percentile moved from
17.41 to 17.45 ms. The five remaining gaps over 25 ms all coincided with
full redraws in the first 2.1 s of the measurement windows. The larger
hover case had two additional gaps. These short runs support avoiding
redundant redraws but cannot establish a universal drop rate or measure
physical scanout. Profile early layout invalidations separately.

## Paused seeks and long submission intervals

A seek can update mpv's reported position while the old picture is still visible.
To measure that difference, the test used a local 15-second 1080p60 H.264
testsrc2 clip (x264 ultrafast, CRF 23, GOP 120). A central patch alternated
black and white every second. ffprobe confirmed a keyframe on every even
second. In isolated Xwayland, the probe paused the release build on VA-API,
primed it at zero, then sent 24 alternating exact absolute seeks via mpv IPC
per launch. It checked the center pixel with XGetImage about every 2 ms and
verified the resulting position. It waited another 230 ms after each change.
Two launches per hover setting gave 96 marker changes on the Intel UHD 620.
These are X server observations, which exclude physical display scanout.

| Target | Hover | Median request to marker | Request to mpv frame update | Waiting to start render | Render and flush |
| --- | --- | ---: | ---: | ---: | ---: |
| Keyframe | on | 23.6 ms | 6.27 ms | 0.08 ms | 2.18 ms |
| Keyframe | off | 22.1 ms | 6.02 ms | 0.09 ms | 2.57 ms |
| 60 frames after keyframe | on | 97.1 ms | 62.21 ms | 0.08 ms | 16.74 ms |
| 60 frames after keyframe | off | 100.6 ms | 63.58 ms | 0.08 ms | 16.62 ms |

These measurements used `16144cf`. Stage medians exclude two ambiguous
off-keyframe matches with hover off. The largest delay precedes the renderer
receiving a frame update. Interframe video can require decoding from an
earlier keyframe to reach the exact target. The test cannot separate demux
from decode or predict network delay. Keep exact seeking for precise jumps.
A useful follow-up is to measure bursts of scrub requests separately.

To analyze another probe, record one pair of monotonic timestamps in seconds
per line, request first and observed target marker second. Use one player per
log, isolate requests, and keep keyframe and mid-GOP probes in separate files.

```sh
python3 scripts/frame_trace.py frames.log --seek-times marker.times
```

All completed observations inside the selected window contribute to marker
latency. The analyzer splits stages only for a single fresh submission whose
update followed the request. Repeated presentations of the same texture do
not count as new frames. For playback gaps over 25 ms the report also shows
the preceding submission's cleanup time. This includes the prior GPU wait
and can overlap work on the next picture. Do not add it to the other stages.

### Rapid keyboard and inline seeks

For GPU playback of a video with a known duration, the first keyboard step,
inline ±10 button or inline seek-bar click goes to mpv immediately. Later
inputs inside the next 80 ms share one timer. The deadline stays fixed as
more keys arrive, so holding a key still produces intermediate pictures.
The UI updates its preview for every input. An absolute click replaces older
queued steps. Relative steps use mpv's current clock, with an absolute
target after clamping at a clip edge or selecting a point on the bar.

```text
Paused at 22 s       0 ms       13 ms       26 ms       39 ms       ~80 ms
Left key               ↓           ↓           ↓           ↓
Preview               17          12           7           2
mpv seek              −5                                           −15
```

A new load attempt, a cleared preview or a newer explicit seek invalidates
the pending request. A click inside the video flushes pending keyboard steps
before forwarding pointer input to mpv. The Lua hover bar, CLI, chapter jumps,
casting, live streams and native playback retain their own direct seek paths.
The interval is a scheduling choice, not a bound on decoding or display time.

A debug-build comparison against `7f169c2` used the paused 30 s H.264 GPU
fixture on Xwayland with VA-API, xdotool key delay 13 ms and mpv IPC events.
The probe read mpv time-pos 500 ms after each burst. Counts are observed
seek events. They do not measure display latency or network traffic.

| Start and key sequence | Old position | New position | Old events | New events |
| --- | ---: | ---: | ---: | ---: |
| 2 s, Right ×4, two runs | 22, 22 | 22, 22 | 3, 3 | 2, 2 |
| 22 s, Left ×4, two runs | 0, 0 | 2, 2 | 3, 4 | 2, 2 |
| 2 s, Right ×3 then Left ×2 | 6 | 7 | 3 | 2 |

A separate release-build replay using the same local file produced 21 seek
events before and 10 after across the five bursts. Both rewinds went from
0 s to the intended 2 s, and the mixed sequence went from 5 s to 7 s.
The GPU suite checks both directions against mpv's actual paused position
and checks it again after settling. The new path requests exact seeks, which
can cost more decoding work than seeking to the nearest keyframe.

## Path

1. **Texture slots.** The first time mpv requests a frame, the app creates two RGBA8
   (`Rgba8Unorm`) Vulkan images through the window's GPUI/Blade renderer. Each allocation is
   dedicated to its image and exported as an opaque file descriptor (`VK_KHR_external_memory_fd`)
   with its size and offset. With hover controls enabled the slots follow the player
   as described above. Without hover controls the producer uses mpv's display dimensions and the physical
   pane size to pick a fixed fraction of the source that covers the visible picture.
   At or below 1920 × 1080 pixels in total, resizing requires at least a 75% reduction
   in pixel count to justify the extra downscale pass. See the adaptive sizing results above.
   It preserves the exact aspect ratio and keeps the long edge at least 960 pixels for
   subtitles, capped at source size. Larger panes grow immediately. Shrinking requires
   12.5% headroom to avoid repeated allocations near a boundary.
   For example, two 3840×2160 RGBA8 images contain 63.3 MiB of pixels. In a 640×360 pane
   the two 960×540 images contain 4.0 MiB. This excludes decoder surfaces, driver overhead
   and temporary overlap during a resize. The stream and decode resolution stay unchanged.
2. **Producer context.** A `gpu-video` thread owns a surfaceless EGL desktop OpenGL context
   (`EGL_EXT_platform_device`, GL 4.5 core, with a 3.3 fallback), on the EGL device whose
   `EGL_DEVICE_UUID_EXT` matches the renderer's Vulkan adapter (`VkPhysicalDeviceIDProperties`),
   rejecting the GPU path when no EGL device matches. It imports both Vulkan
   allocations with `GL_EXT_memory_object_fd`, attaches each to a texture (`GL_RGBA8`) and
   framebuffer, and creates libmpv's OpenGL render context (`vo=libmpv`).
3. **Frames.** The client and render callbacks share a coalesced wakeup. The GL thread
   drains client events without waiting, observes dimensions and gamma, and submits commands
   asynchronously. Synchronous mpv queries can stall a seek while mpv itself waits for a
   render. A paused frame stays pending until its metadata arrives. The thread renders into a free
   framebuffer with `MPV_RENDER_PARAM_OPENGL_FBO` and `MPV_RENDER_PARAM_FLIP_Y=0` (the shared
   Vulkan texture is sampled directly with normal UVs, so this flip gives an upright image),
   signals the slot's Vulkan exportable `ready` semaphore (`glSignalSemaphoreEXT`) and calls
   `mpv_render_context_report_swap`; an external semaphore carries the release to Vulkan (no
   per-frame `glFinish`/readback). The slot is marked ready and the UI is woken over an
   `async_channel`. If Blade is still using the next slot, the GL thread leaves the picture
   pending and returns to its message queue. Claiming a free slot and asking for a one-time
   release notification use the same lock, so the producer cannot miss a release. Blade
   finishes the last sample before the callback queues a retry. The callback carries no
   texture handle. The producer checks visibility, generation and ownership again, even if a
   resize or stop arrived in between. A 50 ms deadline requests a redraw if GPUI skipped one.
   It never grants permission to overwrite a texture.
4. **Consumption.** `GpuVideo::paint` (called from the player's canvas paint) adopts the ready
   slot as `current` and calls `Window::paint_gpu_texture`, which fits the frame into the pane
   and paints a black backdrop behind it. For subsequent frames with unchanged geometry,
   a clean window can replace the existing texture ID and frame sequence in both the scene
   and its replay record. This requests another presentation without rebuilding the app view.
   When the target size changes, GPUI keeps the old picture until the producer has
   drawn the first replacement frame. This also redraws paused video without seeking.
   Registration, resizing and UI changes still take the full paint path. GPUI inserts a `GpuTextureQuad` primitive; Blade
   samples it with a dedicated shader pipeline and content mask. Slots are never sampled and
   written at once: the producer only picks a slot that is neither `current` nor `ready`, and the
   UI clears `ready` when it adopts the frame. Each adopted frame carries a monotonic frame
   sequence in the quad, so Blade waits the producer `ready` semaphore once per produced frame;
   GPUI's repeated presentation of the same scene (it re-presents the last frame for one second
   after input) does not wait a binary semaphore twice. Blade takes exclusive ownership of the
   external image from `VK_QUEUE_FAMILY_EXTERNAL` before the render pass and releases it back
   before `wait_for_gpu`, then marks the sampled slots free once that frame completes; `paint`
   releases a ready slot that was never sampled. The GL side signals in
   `GL_LAYOUT_GENERAL_EXT` so both APIs agree on the `GENERAL` layout. Slot
   creation and import acknowledge back to the UI asynchronously; the UI thread only destroys
   old textures once the render thread confirms the new ones are imported, and never waits for
   the render thread.
5. **Overlays and input.** Because video is now an ordinary GPUI primitive at the back of the
   player canvas, the existing loading/PiP overlays, Quick jump, help, player menus and dialogs
   draw above it without holes or visibility toggles. The pointer layer still forwards hover
   positions/buttons to mpv (its coordinates map through the same aspect-fit rectangle as the
   painted texture), so the mpv hover controls keep working.
6. **Fallback.** Software Vulkan devices are rejected before playback (missing/opaque external
   memory is not reliable there); HDR transfer functions (`pq`/`hlg` from
   `video-params/gamma`) are refused so HDR stays on the native path; and EGL/OpenGL import,
   slot creation or render failures set a shared error that `GpuTube::tick` handles once by
   stopping the GPU thread, destroying its GPUI textures, recreating the native `Embed` and
   restarting playback from the current position/paused state. Missing libmpv/EGL remains the
   native path.

## Code map

- `vendor/gpui/src/gpu_texture.rs`: `GpuTextureId` and Linux `ExternalGpuTexture`.
- `vendor/gpui/src/scene.rs`, `window.rs`, `platform.rs`: `GpuTextureQuad` primitive,
  `Window::create_gpu_texture`/`destroy_gpu_texture`/`paint_gpu_texture`, platform hooks.
- `vendor/blade-graphics/src/vulkan/{init,mod}.rs`: patched Blade copy that enables
  `VK_KHR_external_semaphore`/`_fd` and adds encoder wait/signal hooks and external image
  ownership barriers for video frames (see `vendor/blade-graphics/PATCHES.md`).
- `vendor/gpui/src/platform/blade/blade_renderer.rs`, `shaders.wgsl`: external texture/semaphore
  creation, GPU texture pipeline and draw batch.
- `vendor/gpui/src/platform/linux/{x11,wayland}/window.rs`: platform texture creation.
- `src/platform/gpu_video.rs`: EGL/GL interop, render loop, two-slot state machine and
  `GpuVideo`.
- `src/platform/libmpv.rs`: nonblocking property events, async commands and FBO render target.
- `src/platform/embed.rs`, `src/platform/mod.rs`: `VideoHost` trait and `Embed::Gpu` variant.
- `src/app/mod.rs`, `playback.rs`, `view/mod.rs`, `menus.rs`, `commands.rs`: opt-in, wake
  channel, scene painting, overlay visibility, pointer mapping, fallback and `gputube status`.
- `tests/ui_x11.py` (`gpu-fallback` case): software-Vulkan pre-flight fallback on Xvfb/lavapipe.
- `tests/ui_gpu_linux.py`: hardware X11/Xwayland and Wayland playback check under private
  headless Weston: orientation/letterbox, Quick jump above video, 100 Quick jump cycles,
  pause/play/seek, window resize and OpenGL/EGL device handoff.
  The paused resize tests check 960×720 → 1280×960 → 960×720 for a 1920×1440 clip
  and 960×540 → 1920×1080 → 960×540 for a 1080p clip. Both verify the visible
  picture and unchanged playback position in each mode.

## Verified environment and results

Tested locally on 2026-12-27:

| Item | Value |
| --- | --- |
| GPU / driver | Intel UHD Graphics 620 (KBL GT2), Mesa 26.2.5 |
| Display servers | X11 via Xwayland and native Wayland, both under private headless Weston 16 (`--renderer=gl --fake-seat --xwayland --debug`) |
| libmpv | 0.41.0, client API 2.5, OpenGL render API |
| Test pattern | 30 s, 320×240, 4:3 quadrants (red top-left, lime top-right, blue bottom-left, yellow bottom-right), moving white box, 440 Hz audio (`--ao=null` for headless tests) |

Verified directly:

- `video backend: gpu-texture [Mesa Intel(R) UHD Graphics 620 (KBL GT2); slots 320x240]` on
  both X11 and Wayland; asymmetric test pattern is upright, 4:3 aspect fit with black bars (no
  thumbnail showing through), and the moving box advances in real time.
- Quick jump opens above the playing video (video remains visible through the scrim), closes,
  and survives 100 open/close cycles while looping playback: `rss 186600->186912 kB`,
  `fds 57->57`, `threads 55->55` in an earlier run and `rss 187400->187676 kB`, `fds 57->57`,
  `threads 52->52` on the final external-semaphore build; no panic and backend stays
  gpu-texture.
- Pause/play/seek through the CLI (`gputube pause`, `play`, `seek`) updates position and frames;
  history-row clicks switch source; window resize scales the video without losing aspect or
  colors; end-of-file leaves the last frame paused.
- Wayland path works without `DISPLAY`: same test pattern verification plus pause/seek.
- Software Vulkan fallback (`tests/ui_x11.py` `gpu-fallback`) passes under Xvfb/lavapipe:
  `video fallback: software Vulkan device (...); GPU textures need a hardware GPU`.
- HDR fallback: an H.265 HDR10 (`smpte2084`/bt2020) clip is refused by the GPU path with
  `video fallback: HDR video (gamma pq) uses native playback`; native embedding/mpv window is
  used instead. (Runtime GL-import failure fallback was also exercised during bring-up by a
  wrong GL handle constant, before fixing it to `GL_HANDLE_TYPE_OPAQUE_FD_EXT = 0x9586`.)
- 100 rapid history-row replacements (same 320×240 file, UI reload only): file descriptors
  stayed in the 61–66 range (62 after settling) and GPU slots stayed 320×240, but RSS grew
  about 89 MB (203→292 MB) and threads went 55→85 (libuv/GPUI blocking pool and mpv helpers
  responding to row-click metadata work). This is not isolated from the UI click path and is
  why the issue's "bounded over 100 replacements" gate is **not** claimed as met.

Not implemented or not verified (remaining #190 acceptance work):

- Native X11, Wayland and Windows baselines for overlays/resize/focus/idle/battery; Windows
  D3D11 path.
- Vulkan/GL external queue-family ownership transitions are explicit (`VK_QUEUE_FAMILY_EXTERNAL`
  acquire/release barriers around each sampled frame, `GENERAL` layout on both sides) but only
  validated on Mesa Intel; other drivers are untested.
- p50/p95 first-frame and seek latency vs native; 24/30/60 fps, 1×/2×, 1080p/4K, A/V drift and
  dropped-frame measurements; 10-minute playback/paused/minimized/audio-only CPU and power runs.
- Subtitles (including embedded/external tracks), live streams, tab restoration, hardware
  decoding on other GPUs, audible audio output, and visual HDR output. HDR is explicitly kept on the native
  path, but HDR rendering itself was not visually checked.
- Video-resolution-changing slot reallocation (dynamic `dwidth`/`dheight` changes), suspended
  producer, deliberate bad-import injection, and device-loss recovery.
- Full isolated X11 UI e2e suite: 35/36 cases passed; the one failure was `dark-side-picker`
  (timing assertion in the docked picker animation). An isolated rerun of `dark-side-picker`
  was intermittent (one pass, two failures in three runs, with different timing assertions),
  and the unmodified master debug binary showed the same 1-of-3 intermittent failure, so this
  is a pre-existing animation timing flake rather than a GPU-path regression. Both themes'
  added `gpu-fallback` cases passed.
- `tests/ui_gpu_linux.py` passed twice on the final build for X11/Xwayland and Wayland
  (`x11-100-quick-jump-cycles`, `x11-playback-pause-seek-resize`,
  `wayland-playback-pause-seek`, `GPU texture playback on X11/Xwayland and Wayland`).
