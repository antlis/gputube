# Local libmpv measurements

Run from the repository root with Python 3, FFmpeg with libx264 and libmpv.
Set GPUTUBE_LIBMPV to the library path if needed.

```sh
rtk python3 -B tests/playback_bench.py --pairs 100 --candidate cache-pause-wait=0.25
rtk python3 -B tests/playback_bench.py --delay-ms 30 --kib-sec 512 --candidate cache-pause-wait=0.25
```

Linux, mpv 0.41.0, FFmpeg 9.0.1. Each run creates a fresh libmpv instance,
disables config and yt-dlp, sets request_size to 1 MiB and uses null audio
and video outputs with software decode. It opens a generated 90 s DASH VOD
(320×180 H.264 at 24 fps and AAC, two-second segments) over loopback, then seeks
exactly to 70 s and 12 s. Pairs alternate order. Times in ms end at playback
restart. The harness checks position, both codecs and buffering 100 ms later.
This measures neither screen presentation nor sustained rebuffering. Server
bytes approximate writes, including read-ahead. There is no app, account,
proxy, media preload or upstream SABR session in these runs.

## Startup screen of individual options

30 pairs each with 10 ms added per request and no bandwidth cap. Background
builds and variation across baselines make these exploratory measurements.
Compare within each row. All 300 runs passed the checks.

| Single change | Baseline median / p95 | Candidate median / p95 |
| --- | ---: | ---: |
| cache-secs=8 | 117.48 / 174.07 | 122.98 / 157.70 |
| cache-pause-wait=0.25 | 140.34 / 173.22 | 111.86 / 167.67 |
| demuxer-lavf-probesize=32768 | 102.18 / 185.71 | 111.72 / 181.19 |
| demuxer-max-bytes=8MiB | 102.44 / 202.37 | 105.50 / 217.57 |
| demuxer-max-back-bytes=8MiB | 180.52 / 292.59 | 195.66 / 265.98 |

## Repeat of cache-pause-wait=0.25

| Per request | Pairs | Setting | Startup median / p95 | Forward median | Back median | Median KiB |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| 10 ms | 100 | Default | 123.59 / 151.23 | 70.66 | 70.63 | 3037.5 |
| 10 ms | 100 | Candidate | 124.50 / 152.57 | 69.78 | 69.99 | 3038.1 |
| 30 ms, 512 KiB/s | 30 | Default | 370.75 / 390.02 | 567.20 | 515.98 | 867.3 |
| 30 ms, 512 KiB/s | 30 | Candidate | 372.38 / 380.03 | 565.85 | 518.00 | 867.3 |

All 260 repeat runs passed. The early startup improvement disappeared.
Keep existing cache and probing defaults. Repeat with representative hardware,
rendering and real streams before changing defaults.
