# Native SABR experiment

Run `rtk cargo run --locked --manifest-path tools/sabr-probe/Cargo.toml -- VIDEO_ID`
with an 11-character public VOD ID. Requires Rust 1.95 or later and a C compiler.
The probe contacts YouTube anonymously using the library's network settings.
It does not load the app's account or network configuration. Only use it where
direct access is intended. It prints timing and format information for one piece
per track. An index signature alone does not establish a seekable timeline.

The separate Cargo project isolates the upstream QuickJS dependency from the
app and keeps the default build unchanged. The manifest pins the MIT-licensed
[innertube-rs](https://github.com/moderntube/innertube-rs) dependency. Its
transitive dependencies and source revisions are recorded in Cargo.lock.

During initial testing two public videos failed during bootstrap. The upstream
client reported a player script failure before media delivery. A successful
build or offline test does not demonstrate current YouTube compatibility.

Use `--index` in place of the ID and pipe an indexed WebM or fragmented MP4
file to stdin for an offline index check. This reads at most 8 MiB from the
beginning of the stream. WebM needs a finite Segment size and Cues before the
clusters. MP4 needs a global, flat sidx before the fragments.

## Local transport test

Build the helper with `rtk cargo build --locked --manifest-path tools/sabr-probe/Cargo.toml`.
Run `rtk python3 -B tests/native_sabr.py` from the repository root with FFmpeg
(libvpx-vp9 and AAC) and libmpv. Set GPUTUBE_LIBMPV if needed. The test generates
two independent files, checks byte ranges and plays both tracks using mpv EDL.
The fixture substitutes for segment retrieval and makes no YouTube requests.

The app can start the helper as `--serve VIDEO_ID HEIGHT`. It prints a unique
loopback base URL on stdout after indexing the two tracks. The only paths are
`/v` and `/a` under that URL. Each line on stdin reports the playhead in
milliseconds and the playback rate separated by a space. Closing stdin ends
the session. Seeking uses each track's own index. An unexpected representation,
offset or length aborts the session so the app can retry with direct playback.

## Experimental app integration

1. Build the helper as above and build the app with
   `rtk cargo build --locked --features native-sabr` in the project environment.
2. Quit the running app and launch `./run`. It discovers the newest local
   debug or release helper. With another launcher, set `GPUTUBE_SABR_HELPER`
   to the absolute path of a trusted sabr-probe executable. This variable
   also enables the experiment until you explicitly pick a source.
3. Select mpv, then Settings → Player → mpv source → Native SABR (experimental).
   Choose Direct to switch back. Play a public VOD while logged out on a
   Direct network connection.
   The helper runs in a separate process. Its network client does not share
   the app's proxy or account. Live, audio-only, local files, a selected dub,
   configured proxies and signed-in sessions retain their existing paths.

The helper is experimental. It must return a loopback URL within eight seconds.
Missing media, helper termination or a mismatched representation sends playback
back to the normal resolver at the last confirmed position. A video that fails
bootstrap can therefore start later than ordinary mpv. Use GPUTUBE_TIMING=1
to see fallback. This fixed-representation path cannot switch quality seamlessly.
The helper is built separately and is not included in release packages.

On Linux with Xvfb, i3, ImageMagick, libmpv and the two debug builds, run
`rtk python3 -B tests/playback_x11.py`. This starts a disposable GPUI instance
and checks for visible test colours, a seek and paused recovery after the helper
exits. It uses generated media for both sources and seeds the resolver cache.
The app can still make background requests. Use TEST_APP to select another
app build. Set GPUTUBE_MPV_LOG=1 to also check diagnostic logging.

Use `TEST_X11_GPU=1 GPUTUBE_MPV_LOG=1 rtk python3 -B tests/playback_x11.py`
to generate H.264 in fragmented MP4, exercise the default GPU video output,
and check that the X11 copy-back option reaches mpv. Requires libx264.
Hardware decode availability depends on the host. The test samples rendered
colours even if libmpv falls back to software decoding.
