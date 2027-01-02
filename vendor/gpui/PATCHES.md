Patched from crates.io gpui 0.2.2 (see git diff against the crate):

- `src/platform/linux/x11/window.rs`: pick the opaque X11 visual instead of the ARGB one.
  GPUTube's window is opaque, and on a non-composited X11 server (Xvfb) Mesa 23.2's
  software Vulkan WSI (lavapipe) presents with `xcb_put_image` depth 24 onto the depth-32
  window, which fails and leaves it black. This lets the AppImage run on Ubuntu 22.04.
- `src/window.rs`: on Linux, skip input keep-alive presentations when the current
  scene contains a shared video texture. New video frames request presentation
  explicitly. Dirty UI, forced draws and platform presentation requests still run.
- `src/gpu_texture.rs` and `src/platform/blade/blade_renderer.rs`: opt-in Linux
  frame timings for shared video textures. `src/window.rs` records redraw decisions
  and `src/platform/linux/x11/client.rs` measures periodic refresh lateness and
  event processing. See the texture research note for
  `GPUTUBE_FRAME_TRACE=1` and interpretation of the timestamps.
- `src/window.rs`: record fixed-layout video progress painters with the current
  frame. For a clock-only update, replay the scene around those ranges, restore
  clipping and opacity, and swap only after validating the paint counts. No
  changes to element layout, hit testing or texture ownership on this path.
  Keep a pending progress-only repaint distinct from an unpresented scene.
  A matching video frame can join the former. A pending scene keeps its
  original texture until normal presentation or a full paint.
- `src/platform/windows/directx_renderer.rs` and `src/platform/mac/metal_renderer.rs`:
  ignore the Linux-only `PrimitiveBatch::GpuTextures` batch so the shared scene
  type still compiles for Windows and macOS builds.
