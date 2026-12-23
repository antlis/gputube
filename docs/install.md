# Install and run

Ways to get the app, what each one needs, and where it keeps its files.

Built for Linux, on X11 and on Wayland (see *Wayland* below), and for Windows x86_64 (see *Windows*
below); macOS is not supported (see [TODO](roadmap.md)). The Windows installer and portable zip
carry everything they need; the AppImage carries libmpv and expects `yt-dlp`/`deno` on `PATH` when
you need the features that use them; the plain Linux release archive expects `mpv` and `yt-dlp`
on your `PATH`. The app solves YouTube's stream JavaScript challenges with its built-in
QuickJS engine (Deno or Node is used automatically when installed, for speed); `deno` is also
yt-dlp's JavaScript runtime. At startup the app checks for these programs and shows a banner if one
is missing (`deno` is optional).

All builds use mpv. The optional [native SABR source](../tools/sabr-probe/README.md)
uses the bundled `sabr-probe` executable. Keep it beside `gputube` when copying a build.
Direct is the default. Choose the source under Settings → Playback → mpv source.
The standard packages use Direct playback.

## Wayland

Both run mpv as a library (`libmpv`) inside the app's own process. On X11 mpv draws into a child
window of the app's window (`wid`). Wayland has no such thing, so there the app draws the video into
a subsurface of its window with OpenGL. (On X11, if `libmpv` can't be loaded, the app starts the
`mpv` program instead, as it used to.) Nothing to set up: the app notices it is on Wayland. Needs
`libmpv` (the `mpv` package has it), `libEGL` and `libwayland-egl` (Mesa / libglvnd and wayland);
without them mpv opens in a window of its own, as it did before, and the app says so on stderr.
`GPUTUBE_LIBMPV=/path/to/libmpv.so.2` points it at a particular libmpv (the Nix package sets it).

What differs from X11, and what is not checked:

- Your own `mpv.conf` is not read in this mode (only the app's options and Settings → Playback →
  extra mpv options), because the library doesn't read it and a `vo` or `gpu-context` in it would
  break the embedding.
- The first video of a session blocks the window for a moment (a fraction of a second) while mpv
  starts. Picture-in-picture still opens mpv's own window.
- Tested in a headless sway (software rendering): playing, the hover bar, click, double click and
  fullscreen, resizing. Also tested on niri with a 1.25 display scale (no real GPU). Not tested: a
  real GPU and hardware decoding, other compositors, audio, right click and keys over the video,
  long sessions.

## Prebuilt binary

Releases on GitHub have a Linux x86_64 archive (built on Ubuntu 22.04, so it needs glibc 2.35 or
newer: Ubuntu 22.04+, Debian 12+, Fedora, Arch). Unpack it and run `gputube`; the
`.desktop` file and icon in it are for your launcher. Install separately:

- the tools above: `mpv`, `yt-dlp`, and optionally `deno` (the app has built-in QuickJS for its
  stream challenges; `deno` is yt-dlp's runtime)
- libraries the binary links against, which most desktops already have: xkbcommon (and its X11
  part, `libxkbcommon-x11`) and xcb. It also loads the Vulkan loader and Wayland client library
  at run time, so install those and a Vulkan driver for your GPU (Mesa's, or
  `mesa-vulkan-drivers`); under Wayland also EGL (`libglvnd` / `libegl1`) and `libmpv` (the
  `mpv` package has it, or `libmpv2` on Debian)

Check the download with the `.sha256` file next to it (`sha256sum -c`).

## Windows

Releases have `gputube-X.Y.Z-setup-x86_64.exe` (with a `.sha256`): one installer that puts the
app and a private `runtime\` folder in `C:\Program Files\GPUTube`. That folder holds mpv,
yt-dlp, ffmpeg and deno, so nothing else has to be installed or put on `PATH`. On first run the app
copies yt-dlp to `%APPDATA%\gputube\bin\` and updates that copy itself (at most once a day),
so it stays current without writing into Program Files. Uninstalling leaves that copy alone.

A portable `gputube-X.Y.Z-x86_64-windows.zip` is published too: unpack it and run
`gputube.exe`; it carries the same runtime. Normal playback draws into a child window of GPUTube's
own window, like the X11 build; there is still no in-process player or `libmpv` on Windows. If that
child window cannot be created, playback falls back to mpv's own window. “Play in separate window”
always opens mpv's own window. This MVP has no media keys, no single-instance command forwarding
and no Unix yt-dlp prefetch helper; browser sign-in reads cookies through yt-dlp as on Linux.
Neither artifact is signed, so Windows may warn about an unknown publisher. Check downloads with
the `.sha256` files.

Quick check after an install: play a video, drag the splitters and resize the window; the picture
should follow the player pane. Hover controls, the right-click menu, fullscreen, PiP, high-DPI
changes and “Play in separate window” should all still work.

## AppImage

Download `gputube-X.Y.Z-x86_64.AppImage` from the release along with its
`.sha256` checksum. A `.zsync` file is available for updates. Replace X.Y.Z
with the release version.

```sh
sha256sum -c gputube-X.Y.Z-x86_64.AppImage.sha256
chmod +x gputube-X.Y.Z-x86_64.AppImage
./gputube-X.Y.Z-x86_64.AppImage
```

The AppImage bundles a minimal libmpv, FFmpeg libraries and the SponsorBlock
script with its GPL-3.0 license. SponsorBlock uses `curl` from your PATH.
Install `yt-dlp` for fallback playback, captions, comments, downloads and
account sign-in. Deno is optional.

You need glibc 2.35 or later, libxkbcommon and its X11 library, EGL/OpenGL,
the Vulkan loader and a GPU driver. Without FUSE 2, run the AppImage with
`--appimage-extract-and-run`. On NixOS use the flake.

## NixOS

To install it with Nix, the repository is a flake. Its package (`package.nix`) puts mpv, yt-dlp
and deno on the app's `PATH` and installs the desktop entry and icon; they come from a pinned
nixpkgs-unstable.

```sh
nix profile install github:antlis/gputube
nix run github:antlis/gputube
```

In a flake-based NixOS / home-manager config, add it as an input and the package to
`home.packages` (or `environment.systemPackages`):

```nix
inputs.gputube.url = "github:antlis/gputube";
# …
home.packages = [ inputs.gputube.packages.${pkgs.system}.default ];
```

Without flakes, `nix-build` (or `nix-env -f . -i`) builds the same package through `default.nix`.

The first build compiles all ~730 crates (about 25 minutes on 2 cores, with several GB of disk);
the flake builds them as a separate derivation (crane), so after that an update recompiles only
the app, in about a minute and a half (a release that changes `Cargo.lock` compiles the
dependencies again).

### Prebuilt binary (binary cache)

Every release is built by CI and pushed to a public Cachix cache, `antlis`, so Nix can download
the app instead of compiling it. Tell Nix about the cache once; it is read-only and needs no
token. On NixOS, in your configuration:

```nix
nix.settings.extra-substituters = [ "https://antlis.cachix.org" ];
nix.settings.extra-trusted-public-keys = [
  "antlis.cachix.org-1:OutAVhWPSk0V9YHf4Il10wMjJmDAvGnAT+mzedJKaLs="
];
```

Elsewhere, put the same two lines in `nix.conf` (`/etc/nix/nix.conf` or `~/.config/nix/nix.conf`;
your user must be a trusted user for the first one to count):

```
extra-substituters = https://antlis.cachix.org
extra-trusted-public-keys = antlis.cachix.org-1:OutAVhWPSk0V9YHf4Il10wMjJmDAvGnAT+mzedJKaLs=
```

To use it for a single command, without changing any configuration, pass them as options, e.g.
`nix profile install github:antlis/gputube --option extra-substituters https://antlis.cachix.org --option extra-trusted-public-keys "antlis.cachix.org-1:OutAVhWPSk0V9YHf4Il10wMjJmDAvGnAT+mzedJKaLs="`.

What to know:

- The cache has what CI built from each release tag and each push to master (a few minutes after
  the push), using the flake's own pinned nixpkgs. If you
  use the flake as an overlay on a different nixpkgs, the package comes out different and Nix
  compiles it locally.
- CI pushes it a few minutes after a release is tagged (about 8). A rebuild before that compiles
  locally, as without the cache. `nix path-info --store https://antlis.cachix.org <path>` says
  whether a given build is there.
- Other install methods (AppImage, tarball, `.deb`/`.rpm`, AUR) are prebuilt binaries already and
  don't use it.

For development, `shell.nix` provides the same tools:

```sh
nix-shell --run 'cargo build --release'
./run          # launcher: caches the nix-shell environment, so starts take <1 s
```

`./run` captures the nix-shell environment into `.nix-env` once (and again when
`shell.nix` changes) and starts the newest build, so you can bind it to a key or a desktop
entry.


## Files

- `~/.config/gputube/`: `config.toml` (optional login override), `auth.json` (the app's own login choice, set from Settings), `oauth.json` (Google sign-in tokens, visible only to you), `settings.json` (everything from the Settings page)
- `~/.local/share/gputube/`: watch history with resume positions, seen videos, groups, channel flags, Up next, recent searches
- `~/.cache/gputube/`: thumbnails, cached lists, external mpv stderr in `mpv.log`.
  Set `GPUTUBE_MPV_LOG=1` to enable detailed embedded libmpv logging to
  the same file for troubleshooting. This can produce large logs containing
  signed URLs. Remove the variable when finished and keep the file private.

Folders from the app's old names (`unbloatedtube`, `unbloated-youtube`, `jtube`) are moved over
automatically on first start.
