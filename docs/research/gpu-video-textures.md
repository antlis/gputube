# Experimental GPU video textures (`GPUTUBE_GPU_VIDEO=1`)

Status: opt-in experiment on Linux. Native X11/Wayland embedding stays the default and the
fallback. Opt in with `GPUTUBE_GPU_VIDEO=1 gputube`; `gputube status` prints the active video
backend (and a `video fallback:` reason when the opt-in was refused or fell back).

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

With hardware decoding enabled, mpv's `auto-safe` selects a compatible decoder. If the
device query or open fails, playback proceeds without the DRM parameter. Actual decoder
selection depends on the codec and driver. Native X11 child windows keep `auto-copy`
to avoid black frames. Explicit mpv arguments still apply last. Set `--hwdec=auto-copy`
to compare the two paths without changing the GPUI renderer.

For the hardware suite, set `E2E_GPU_HWDEC=vaapi` on a VAAPI-capable machine. It checks
mpv's active decoder while paused on Xwayland and Wayland. The screenshot tests also
check for a visible, correctly oriented picture and updated pixels after seeking.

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

## Path

1. **Texture slots.** The first time mpv requests a frame, the app creates two RGBA8
   (`Rgba8Unorm`) Vulkan images through the window's GPUI/Blade renderer. Each allocation is
   dedicated to its image and exported as an opaque file descriptor (`VK_KHR_external_memory_fd`)
   with its size and offset. The producer uses mpv's display dimensions and the physical
   pane size to pick a fixed fraction of the source that covers the visible picture.
   Sources at or below 1920 × 1080 pixels in total stay at source size. In short Intel
   UHD 620 trials, downscaling 1080p60 added about 9 ms to median paused seek latency
   without consistently reducing GPU render time.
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
   `async_channel`. Before overwriting a used slot the GL thread waits until Blade marks the
   slot free after finishing its previous sample; shutdown sets a stop flag so that wait is
   interruptible.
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
  The paused resize test uses a 1920×1440 clip. It checks the 960×720 → 1280×960 →
  960×720 texture sizes and verifies the visible picture in each mode.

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
