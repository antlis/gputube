# GPUTube

[![Latest release](https://img.shields.io/github/v/release/antlis/gputube)](https://github.com/antlis/gputube/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/antlis/gputube/total)](https://github.com/antlis/gputube/releases)
![Status: alpha](https://img.shields.io/badge/status-alpha-orange)

> **Alpha software.** It works day to day for its author, but it is young: expect rough edges, bugs
> and changes between versions (settings, shortcuts and files may change). Linux (X11 and Wayland)
> and Windows x86_64; macOS is not supported. Bug reports and feedback are welcome.

A configurable YouTube desktop client, written in Rust with
[GPUI](https://crates.io/crates/gpui) (the UI framework behind the Zed editor), with
[mpv](https://mpv.io) for playback and [yt-dlp](https://github.com/yt-dlp/yt-dlp) for data.

**[Choose what shows up in Recommended](docs/features.md#custom-recommendations).**
Enter `woodworking, jazz guitar, space documentaries` and GPUTube mixes videos from all
three topics in the Recommended tab, even when you're signed out. Switch back to your YouTube
home feed or hide the tab anytime. GPUTube remembers your topics.

It is **keyboard-driven**: playback, lists, tabs, panes and column layout all have shortcuts;
`Tab` moves a visible focus ring through every button, row and switch (`Enter` presses it); and an
optional Vim mode adds Vimium-style [hint mode](docs/features.md#vim-mode) to click anything without the mouse.

> **Renamed to GPUTube (0.49.0)** from *UnbloatedTube*, itself renamed from
> *unbloated-youtube* in 0.34.0. The command is `gputube`; `ubt`, `unbloatedtube` and
> `unbloated-youtube` still work. Settings, history, downloads and caches move to the new folders
> by themselves on first start. Arch: the package becomes `gputube-bin`, with `unbloatedtube-bin`
> moving you over on the next upgrade. Nix: the flake output is `gputube` (`unbloatedtube` and
> `unbloated-youtube` stay as aliases).

![GPUTube: History on the left; the player, its buttons and the Description and Comments tabs on the right](docs/screenshot.png)


## Why

I wanted YouTube as **its own app**, so that YouTube tabs stop piling up in my browser, and
with a UI that does what I need and nothing else.

The YouTube web UI gets in the way of the basics:

- **Playlists are hard to manage.** Adding a video to a playlist opens a small popup with no
  search, so with many playlists you scroll and hunt. Seeing a playlist's contents, or
  removing a video, is several clicks deep.
- **Subscriptions are buried.** The channel list is tucked away in a sidebar or a separate
  page, and the subscriptions feed mixes everything into one endless scroll.
- **Shorts everywhere.** I'm usually not interested in them, and the web UI keeps pushing them.
- **Recommendations and ads.** The home page is a recommendation feed, and videos have
  sponsor reads in them.

So here most things can be turned off in Settings: Shorts, recommendations, whole tabs, every
button under the player, and sponsor segments (via SponsorBlock). What's left is a channel
list, your playlists, your history, search and a player.


## What it does today

- **Video left, menu right by default**: the player and Description/Comments sit on the left, menu tabs and lists on the right; **Settings → Appearance → Column layout** switches back to the previous menu-left layout.
- **Custom recommendations** let you mix topics evenly and skip videos you've watched.
  Try **Settings → Recommendations → Custom topics**.
- **Recommended search and filters**: filter the Recommended list as you type, and pick YouTube's own
  filter chips when signed in.
- **Subscriptions as a channel list**, with groups, a New uploads feed, muted channels, hidden
  words and upload notifications. Shorts and whole tabs can be switched off.
- **Playlists done right**: a search-as-you-type Save picker, remove from a playlist, and create,
  rename, delete and set the privacy or description of your own playlists; save the Up next queue
  as a playlist; clear watched videos out of Watch later; icons show which playlists are private,
  unlisted or public.
- **A player that stays out of the way**: Up next, picture-in-picture or a separate window,
  chapters, transcript, comments, quality and speed pickers, subtitles, sleep timer, SponsorBlock,
  DeArrow titles and thumbnails, downloads.
- **Keyboard first**: shortcuts everywhere, a focus ring on `Tab`, and an optional Vim mode with
  Vimium-style hints.
- **Plays and casts links**: `gputube <youtube link>`, media keys (MPRIS), cast to other
  devices.
- **Works on networks that block or slow YouTube**: TLS-split bypass, or a proxy (Tor, ByeDPI).

The full list is in [docs/features.md](docs/features.md).

## Install

| How | Notes |
|---|---|
| **AppImage** | one file from the [Releases](https://github.com/antlis/gputube/releases): `gputube-…-x86_64.AppImage`; carries libmpv, uses `yt-dlp`/`deno` from `PATH`; `chmod +x` and run |
| **Prebuilt archive** | Linux x86_64 from the Releases (glibc 2.35 or newer) |
| **Windows installer** | x86_64 setup from the Releases: one file, with mpv, yt-dlp, ffmpeg and deno inside |
| **Windows zip** | the same files without an installer |
| **Arch (AUR)** | `gputube-bin` |
| **Nix / NixOS** | `nix run github:antlis/gputube`; a binary cache avoids the long build |
| **From source** | `cargo build --release` builds GPUTube and the [experimental SABR helper](tools/sabr-probe/README.md) |

It needs `mpv` and `yt-dlp` at run time (Linux also `libmpv`), except where a package brings them:
the Windows installer carries everything, and the AppImage carries libmpv (ordinary playback works
without `yt-dlp`; it uses `yt-dlp` from `PATH` for the rest). YouTube's stream JavaScript challenges
are solved by the built-in QuickJS engine (Deno or Node is used automatically when installed, for
speed; `deno` is also yt-dlp's JavaScript runtime when present). On Windows
the video plays inside GPUTube; media keys and single-instance command forwarding are not there
yet. Details and the Wayland notes are in [docs/install.md](docs/install.md).

## Getting started

1. Start it. Search and public playlists work without an account.
2. For your subscriptions, playlists and history, choose a path on the welcome screen (also in
   Settings → Account / **Sign in**): **Sign in with Google** (approve a short code at
   youtube.com/activate in any browser), **Use browser cookies** (read a signed-in browser or
   import a `cookies.txt`), or **Import data** (bring FreeTube, YouTube Takeout or NewPipe
   subscriptions, playlists and history into the local stores, which turns **Local only** on).
   See [how the login and import work](docs/login.md).
3. Press `?` for the shortcuts. Almost everything can be turned off in Settings.

## Documentation

| Document | Covers |
|---|---|
| [Features](docs/features.md) | everything the app does, and the keyboard shortcuts |
| [Install and run](docs/install.md) | packages, dependencies, Wayland, Nix, where files live |
| [Logging in](docs/login.md) | Google sign-in, browser cookies, and their limits |
| [Blocked or slow YouTube](docs/network.md) | bypass, proxy, troubleshooting the connection |
| [Command line, media keys, casting](docs/integrations.md) | `gputube <link>`, MPRIS, cast targets |
| [Roadmap](docs/roadmap.md) | what is next, ranked |
| [Design notes](docs/design-notes.md), [Architecture](ARCHITECTURE.md) | how it is built |
| [Research notes](docs/research/) | measurements and decisions (JavaScript runtimes, AppImage, libmpv) |
| [Changelog](CHANGELOG.md) | version history |

## Files

- `~/.config/gputube/`: `config.toml` (optional login override), `auth.json` (the app's own login choice, set from Settings), `oauth.json` (Google sign-in tokens, visible only to you), `settings.json` (everything from the Settings page)
- `~/.local/share/gputube/`: watch history with resume positions, local subscriptions and playlists (`local_subscriptions.json`, `local_playlists.json`), seen videos, groups, channel flags, Up next, recent searches
- `~/.cache/gputube/`: thumbnails, cached lists, `mpv.log`

Folders from the app's old names (`unbloatedtube`, `unbloated-youtube`, `jtube`) are moved over
automatically on first start.

## License

[GNU AGPLv3](LICENSE) (`AGPL-3.0-only`): you may use, change and share it, and anything you
distribute (or run for others over a network) from this code must come with its source under the
same license. Contributions are welcome, and are licensed under the same terms. Versions up to
0.21.3 were released under the MIT license and stay available under it.
