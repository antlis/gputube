Patched from crates.io gpui 0.2.2 (see git diff against the crate):

- `src/platform/linux/x11/window.rs`: pick the opaque X11 visual instead of the ARGB one.
  GPUTube's window is opaque, and on a non-composited X11 server (Xvfb) Mesa 23.2's
  software Vulkan WSI (lavapipe) presents with `xcb_put_image` depth 24 onto the depth-32
  window, which fails and leaves it black. This lets the AppImage run on Ubuntu 22.04.
