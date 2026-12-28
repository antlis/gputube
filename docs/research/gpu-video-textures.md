# Experimental GPU video textures (`GPUTUBE_GPU_VIDEO=1`)

Status: opt-in experiment on Linux. Native X11/Wayland embedding stays the default and the
fallback. Opt in with `GPUTUBE_GPU_VIDEO=1 gputube`; `gputube status` prints the active video
backend (and a `video fallback:` reason when the opt-in was refused or fell back).

## Why

Native mpv windows/subsurfaces are separate presentation layers from GPUI. GPUI cannot draw
menus, Quick jump, help or transitions over moving video without hiding, moving or cutting a
shape hole in the video window. This experiment samples video textures inside GPUI's own scene.

## Path

1. **Texture slots.** The first time mpv requests a frame, the app creates two RGBA8
   (`Rgba8Unorm`) Vulkan images through the window's GPUI/Blade renderer. Each allocation is
   dedicated to its image and exported as an opaque file descriptor (`VK_KHR_external_memory_fd`)
   with its size and offset. Their sizes are the
   decoded video's physical dimensions (`dwidth`/`dheight`, observed through libmpv events), not the pane
   size.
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
  decoding, audible audio output, and visual HDR output. HDR is explicitly kept on the native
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
