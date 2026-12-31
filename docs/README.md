# Documentation

Start with the [README](../README.md) for what the app is and how to install it.

- [features.md](features.md): everything the app does, and the keyboard shortcuts
- [install.md](install.md): packages, dependencies, Wayland, Nix, where files live
- [login.md](login.md): how the cookie login works, and its limits
- [network.md](network.md): bypassing a slowdown, using a proxy, troubleshooting the connection
- [integrations.md](integrations.md): command line, media keys (MPRIS), cast targets
- [roadmap.md](roadmap.md): what is not done yet, ranked, with the details of each item
- [App performance audit](research/app-performance.md) covers list loading, rendering and background work
- [Playback performance plan](playback-performance.md) covers mpv startup, seeking and native SABR
- [Local libmpv benchmarks](research/playback-benchmarks.md) compares startup and seeks
- [design-notes.md](design-notes.md): why it is built the way it is
- [opencode-review.md](opencode-review.md): setting up the automated OpenCode Go PR review workflow
- [../ARCHITECTURE.md](../ARCHITECTURE.md): the map of the code
- [research/](research/): measurements and decisions
  - [native-sabr.md](research/native-sabr.md) evaluates feeding Rust SABR segments to libmpv
  - [javascript-runtimes.md](research/javascript-runtimes.md): deno vs QuickJS vs the rest, for yt-dlp
  - [appimage-and-mpv.md](research/appimage-and-mpv.md): the AppImage, libmpv, and alternatives to mpv and yt-dlp
  - [gpu-video-textures.md](research/gpu-video-textures.md): opt-in GPU texture video path (experimental)
