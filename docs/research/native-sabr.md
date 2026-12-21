# Native SABR playback with GPUI and mpv

Keep the current mpv default. Prototype SABR as another source for mpv, behind an
opt-in switch. The player can consume a local DASH manifest. The open question is
whether we can describe real SABR segments in that manifest accurately enough
for random access. No change to GPUI or the renderer is required for this trial.

## What works locally

I ran a headless test on Linux against libmpv 0.41.0 and 0.42.0 using the C API.
FFmpeg generated a 90-second static DASH presentation with separate fragmented
MP4 audio and video tracks. A loopback HTTP server logged requests. Both versions
reported H.264 and AAC, advanced the playback clock and handled both exact seeks.

| Action | Observed time after playback resumed | Segment numbers requested on both tracks |
|---|---:|---|
| Start | 0.315 s | 1 |
| Seek to 70 s | 70.357 s | 35, 36 |
| Seek back to 12 s | 12.315 s | 6, 7 |

These are playback positions, not latency measurements. Null outputs excluded
GPU presentation and sound hardware. The test did not use YouTube, GPUI,
adaptive switching or a real SABR session. It establishes that mpv can request
the target fragments directly given a correct timeline.

Run `rtk python3 tests/segmented_playback.py` from the repository root with FFmpeg
and libmpv installed. Set `GPUTUBE_LIBMPV` to the shared library path if needed.
The test uses temporary files and a loopback port. Its elapsed time includes
waiting for the playback clock to advance at least 300 ms beyond the target.
Use it to check routing and seeking, never to estimate first-frame latency.

To reproduce the fixture and request pattern with the mpv CLI, run in an empty
temporary directory with FFmpeg, Python and mpv installed.

```sh
rtk ffmpeg -f lavfi -i testsrc2=size=320x180:rate=24 -f lavfi -i sine=frequency=440 \
  -t 90 -c:v libx264 -preset ultrafast -g 48 -sc_threshold 0 -c:a aac \
  -f dash -seg_duration 2 -use_timeline 1 test.mpd
rtk python3 -m http.server 8765 --bind 127.0.0.1
```

In another terminal, run the following and enter `seek 70 absolute+exact` then
`seek 12 absolute+exact` in the mpv console (backtick) while watching the HTTP log.
For headless use, send the same commands via mpv JSON IPC with null outputs.

```sh
rtk mpv --no-config --no-ytdl --cache=no --demuxer-readahead-secs=1 http://127.0.0.1:8765/test.mpd
```

## Candidate implementation

[innertube-rs](https://github.com/moderntube/innertube-rs/tree/40a419174d39b78838e739107b0a29d12bf1b494)
is an MIT-licensed Rust candidate. Its CLI already pipes a Matroska mux through
FFmpeg to mpv. That is a useful sequential playback check. A pipe alone gives
mpv no way to request a distant uncached segment. The upstream
[design](https://github.com/moderntube/innertube-rs/blob/40a419174d39b78838e739107b0a29d12bf1b494/DESIGN.md)
leaves overlap, ordering and decoder reinitialization to the consumer.

Start with a standalone harness pinned to that revision. Upstream requires Rust
1.95 and its lockfile uses rquickjs-sys 0.12.0. This tree uses 0.14.0. Check
native linking and exercise both JS runtimes before embedding the dependency.
The version difference alone does not establish a build failure. Also verify
upstream's session, attestation and network routing independently of the app's
existing direct URL resolver. A WebView-free path still runs some JavaScript.

## Decisive experiment

1. Open a public VOD with one audio language and a pinned video height. Read
   both [SegmentTrack cursors](https://github.com/moderntube/innertube-rs/blob/40a419174d39b78838e739107b0a29d12bf1b494/crates/innertube/src/segment_vod.rs)
   off the UI thread. Record container, format ID, initialization data and
   timestamps. Check whether each track supplies a complete index (for example
   MP4 sidx) before downloading the whole video. SegmentPiece exposes itag,
   start_ms and bytes. It does not supply a complete future timeline.
2. If indexed, generate a static MPD with separate audio and video timelines.
   Split off initialization bytes, which can recur after repositioning. Validate
   media timestamps and keyframes against the index. Never assume equal segment
   lengths or matching track numbers. Even a pinned height may return a different
   format after a timeout. Reject incompatible changes in this trial.
3. Give mpv a loopback URL scoped to a random session ID. Serve only the manifest
   and known fragments. Keep upstream requests on the configured network route
   and exclude loopback from mpv's HTTP proxy. Translate fragment requests into
   cursor positions. Drive set_playhead_ms from actual playback, independently
   of read-ahead. Bound memory, interrupt stale reads and stop on video changes.
4. Repeat the two seeks outside the cache, then test resume, rapid replacement,
   end of file and network failure. If no reliable index exists, test reopening
   the stream at a requested timestamp with a fresh mux and explicit time offset.
   That requires app-level seek handling. Avoid fabricating a DASH timeline.

## Integration boundary

Own the session alongside [Mpv](../../src/backend/mpv.rs) so it survives for the
whole load and works with both libmpv and the external mpv process. The existing
[stream resolver](../../src/backend/stream.rs) returns metadata bytes and cannot
alone own that lifecycle. Preserve the original video ID for history, captions
and fallback. On unsupported media or session failure, retry the normal mpv path
once at the current position. Keep live, DVR and automatic format switching out
of the initial experiment.

Before changing defaults, compare the same videos, codecs, resolution and hardware
decode settings across direct mpv, native SABR and Shaka. Measure first frame,
uncached seek latency, dropped frames, CPU, total process-tree memory and bytes
transferred. There is no performance conclusion from the headless test.
