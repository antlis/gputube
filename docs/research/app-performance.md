# GPUTube performance audit after 0.54.0

## Subscriptions

Opening Live used to queue channels alphabetically. The first 32 checks could all be offline channels even when the feed already identified a live stream. A cached list also hid newly discovered streams until the slowest check finished.

The scan now checks likely live channels and visible group members early. It deduplicates targets, preserves full coverage and updates cached rows by video ID. A cached row can remain visible until the scan finishes. The subscriptions feed can omit ongoing streams, so skipping the remaining checks would miss some videos. A 1,000-channel scan still takes at least 32 waves of work at 32 concurrent requests if all responses take the same time.

### Measuring group counts

One Linux microbenchmark compared `count_group` from v0.54.0 with `group_counts`. Both ran in the same optimized Rust executable on the same input. It checked the results for equality before timing 31 repetitions of each function, passing each result through `std::hint::black_box`. The table gives median elapsed time to compute all 20 badges.

| Filter | Before | Shared lookup |
| --- | ---: | ---: |
| Empty | 11.665 ms | 0.215 ms |
| `channel 4` | 13.988 ms | 0.468 ms |

The fixture used 1,000 channels numbered 0 through 999 with titles `Channel {i}` and IDs prefixed with UC followed by 22 zero-padded digits. Group g contained 100 members starting at index 50 × g, wrapping around at 1,000. This measures counting in isolation. Rendering, network requests and end-to-end startup are outside those timings.

## Other work on frequently executed paths

| Area | Change | What to check |
| --- | --- | --- |
| Startup and list refresh | The first row or completion wakes GPUI directly. Later bursts are batched over 75 ms. | Cold and cached opens, empty lists, account changes and pagination |
| Browsing and navigation | Live skips constructing the hidden channel list. Prefetch takes two borrowed rows and builds no playback queue. History reuses its filtered list. | Vim cursor, hidden words, Shorts, Continue watching, filtered downloads and playlist order |
| Seek previews | Lookup and parsing run off the UI thread. Ready sheets convert independently. Only three of eight download slots can be occupied by previews. | Missing first sheet, rapid video changes and thumbnails while seeking |
| Settings and persistence | Toggle and text rows read their own values. Unchanged playback positions skip periodic history writes. | Change settings, pause after a seek, resume, finish and reopen a video |
| Networking | Direct thumbnail retries share a connection pool. Subtitle cache migration runs once in the background. | Proxy changes, retry behavior and caption selection |

## Remaining measurements

- Compare first confirmed live stream and full scan duration separately on a signed-in account. Include total subscriptions, stale entries and any missed streams.
- Measure cold launch with a large local library. Reading startup stores and checking downloaded files still happen synchronously. Moving those checks needs a plan for unavailable files and restoring the previous video.
- Compare idle CPU, memory, frame times and click-to-visible-frame on X11, Wayland and Windows with identical videos. Include PiP, casting and sustained playback. The [local playback benchmark](playback-benchmarks.md) provides a separate libmpv baseline.
- Keep Direct as the baseline for [native SABR](../../tools/sabr-probe/README.md). Record the actual source and any fallback before comparing startup times.
