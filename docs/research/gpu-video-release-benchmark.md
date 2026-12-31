# Playback benchmark on battery · 2026-12-31

[Issue #190](https://github.com/antlis/gputube/issues/190) · Release build `1aca4b9` · [Earlier AC and battery runs](gpu-video-native-comparison.md)

**Keep Automatic limited to the tested Intel UHD 620 on Linux.** GPU textures
cut process CPU use by 54% at 1080p60 and saved about 26 MiB of resident
memory. Native mpv delivered more evenly spaced frames in the headless
test. Both modes averaged close to 60 presentations/s on the laptop desktop. Keep the manual Native mpv option for users who notice judder.

## Sustained 1080p60 playback

| Metric | Native mpv | GPU textures |
|---|---:|---:|
| App CPU, 100% = one logical core | 53.5% | 24.8% |
| GPU render engine busy | 55.4% | 47.5% |
| GPU decode engine busy | 5.7% | 6.8% |
| Process resident memory | 211.8 MiB | 186.0 MiB |
| GPU resident system memory | 304.2 MiB | 260.9 MiB |
| Other CPU activity, including compositor | 1.83 cores | 1.77 cores |
| Battery power from sampled wattage | 18.28 W | 17.18 W |
| Battery power inferred from energy loss | 24.00 W | 19.12 W |

These are equal-weight means of two 48-second runs per backend, after a
seven-second warm-up. CPU and engine utilization use counter deltas.
Memory and power use 25 readings per run, two seconds apart. GPU engines
can work simultaneously, and shared memory can appear in both memory
counters. Keep each row separate.

### Battery evidence

| Order | Mode | Mean reported W | Energy loss, Wh | Equivalent W | CPU, % of one core |
|---|---|---:|---:|---:|---:|
| 1 | Native | 18.17 | 0.33 | 24.75 | 51.6 |
| 2 | Textures | 17.69 | 0.24 | 18.00 | 23.3 |
| 3 | Textures | 16.66 | 0.27 | 20.25 | 26.2 |
| 4 | Native | 18.39 | 0.31 | 23.25 | 55.3 |

[Battery samples](gpu-video-release-battery.csv) show a constant backlight
reading of 1515. The laptop was discharging throughout. Both readings favor
textures, but they disagree about the size of the difference. The battery
measures the whole laptop, including unrelated work. These short intervals
and the earlier counter disagreement leave the 5% power target unresolved.
Avoid projecting battery runtime. Repeat with longer matched trials and an
independent power meter if power is a release criterion.

## How evenly did frames arrive?

At 60 fps, a frame lasts about 16.7 ms. Two players can average 60 fps
while one holds a picture longer and then catches up with a short interval.

| Observed spacing at 1080p60 | Native mpv | GPU textures |
|---|---:|---:|
| Intervals observed | 956 | 959 |
| Median | 16.66 ms | 16.70 ms |
| 95th percentile | 21.00 ms | 23.76 ms |
| Longer than 25 ms | 2 (0.2%) | 28 (2.9%) |
| Longer than 50 ms | 0 | 0 |
| Longest | 25.87 ms | 29.27 ms |

[Run summaries](gpu-video-release-cadence.csv) and [marker changes](gpu-video-release-changes.csv)
cover two eight-second windows per mode in native, texture, texture, native
order. Textures had 15 and 13 long intervals. Native had one in each run.
The threshold of 25 ms is 1.5 frame periods. A long interval alone does
not prove a missing frame.

The test used a changing grayscale patch on the 1080p60 clip. Before
scaling, draw a 120×180 box at (115, 90), cycling through gray levels
20, 146, 52, 178, 84, 210, 116 and 242 on successive frames. Read the
blue channel at (1320, 244) on the Xwayland root window with XGetImage,
sleeping 2 ms between reads. Count changes greater than 32 levels. Compute
intervals between consecutive changes within each run. The first reading
sets the baseline and includes setup time in the maximum polling delay.
This sampling adds overhead and cannot establish physical scanout timing.
The resource runs use no pixel polling during steady playback.

### Physical X11 follow-up

On the laptop desktop, **GPU textures used 52% less process CPU**. Typical
presentation intervals were nearly identical. Occasional gaps lasted two
refreshes (33.34 ms) in both modes.

| Two 10-second samples per mode | Native mpv | GPU textures |
|---|---:|---:|
| Decoder | vaapi-copy | vaapi |
| Mean CPU, 100% = one logical core | 52.55% | 25.25% |
| Mean non-skipped presentations/s | 59.95 | 59.85 |
| 95th percentile interval in each run | 16.68 ms | 16.68 ms |
| Intervals over 25 ms, total | 1 | 3 |
| mpv drops / decoder drops, total | 1 / 0 | 1 / 0 |

Each texture run had one long gap between app submissions (29.16 and
25.97 ms). Both coincided with a full redraw around 9 seconds into the
24-second clip, when it crosses the watched threshold (15 seconds left).
Only one skipped presentation was close to that redraw. The trace gives
no reason to suppress history updates.

#### Does requesting FIFO help?

FIFO queues frames in order for display. We repeated the texture test with a
40-second clip so the measurement ended before the watched threshold. Four
12-second runs per policy alternated in two blocks, default/FIFO/FIFO/default
and the reverse. Only FIFO runs set `MESA_VK_WSI_PRESENT_MODE=fifo`.

| Texture presentation | Default | FIFO requested |
|---|---:|---:|
| Mean CPU | 28.75% | 26.02% |
| Mean non-skipped presentations/s | 59.41 | 60.00 |
| Refreshes without a completion per run | 2, 0, 25, 1 | 0, 0, 0, 0 |
| Skipped presentations, total | 25 | 0 |
| App submission gaps over 25 ms, total | 2 | 0 |
| mpv drops, total | 2 | 0 |

In the worst default run, X skipped 24 presentations while the app had
only one submission gap over 25 ms. Investigate presentation timing before
tuning the decoder. No run had an X interval over 50 ms.

**Keep the current policy.** One run accounts for 25 of 28 missed refreshes.
We did not independently verify which present mode Mesa used or measure
the latency of queued frames. Repeat longer runs with the selected mode
logged and measure seek-to-visible-frame latency before changing defaults.

#### Method and limits

[Per-run measurements](gpu-video-physical-pacing.csv) cover the UHD 620 on
battery, i3 with Picom, eDP-1 at 1920×1080 at 60 Hz. Each launch used an
isolated profile, local 1080p60 H.264 pattern, null audio, a 783×369 video
area with controls visible and frame tracing enabled. Sampling began about
2.25 seconds into playback. The first block ran textures/native/native/textures.

We observed X Present on the GPUI window for textures and the mpv child
window for native. The CSV counts all completions in `present`, including
`skips`. Intervals (ms) and rates use non-skipped server timestamps.
`missed` counts intervening refreshes from the X refresh counter.
`submit_*` measures app submissions for textures only. X completions cannot
establish whether each frame had new content or reached the panel after
compositing. The headless test sampled pixel changes, so the two methods
cannot isolate the effect of switching desktops.

### Verified swapchain comparison on AC power

**Keep MAILBOX as the default for now.** FIFO had fewer missed refreshes
overall and showed no consistent seek penalty. In the first pair both
modes missed one refresh. The second pair had substantially different
redraw workloads. One MAILBOX run accounts for 39 of its 40 misses.

| Run in order | CPU | Presentations/s | Missed refreshes | mpv drops | Full UI redraws | App gaps >25 ms |
|---|---:|---:|---:|---:|---:|---:|
| MAILBOX 1 | 27.00% | 59.98 | 1 | 1 | 6 | 2 |
| FIFO 1 | 24.31% | 59.98 | 1 | 0 | 7 | 3 |
| FIFO 2 | 25.38% | 59.98 | 1 | 1 | 364 | 4 |
| MAILBOX 2 | 26.29% | 59.36 | 39 | 16 | 106 | 23 |

All 32 long app submission gaps matched full redraws. In the last run,
95% of redraws reached Blade within 16.69 ms, roughly the entire budget
at 60 Hz. FIFO 2 had more redraws but its corresponding time was 9.20 ms.
The trace cannot identify what triggered them. No decoder dropped frames.
Next, replay the same hover and menu actions at fixed times in both modes
and trace which UI updates invalidate the whole window.

#### Paused seek latency

| Action | MAILBOX median / p95 (ms) | FIFO median / p95 (ms) |
|---|---:|---:|
| Right arrow, +5 s | 124.16 / 130.34 | 110.16 / 127.15 |
| Left arrow, −5 s | 68.94 / 79.89 | 58.73 / 73.92 |
| Direct mpv, +5 s | 109.08 / 120.43 | 93.28 / 108.24 |
| Direct mpv, −5 s | 59.59 / 62.43 | 43.79 / 60.92 |

Each cell includes 24 samples. All 192 seeks showed the expected color
and landed within 60 ms of the target. Each direction used a different
position relative to the preceding keyframe, so compare modes within a row.
Keyboard timings include launching xdotool. These are client-window pixel
changes, excluding compositor and physical panel latency.

#### Reproduction

Use the same laptop, X11 setup and video area as the battery test. Run the
release build with [swapchain tracing](gpu-video-textures.md) and no Mesa
present-mode override. Check the mode on every successful swapchain creation.
Two attempts failed workspace/window checks and were discarded. The four
completed launches used an 85-second local 1080p60 H.264 clip, direct VA-API,
a two-second GOP and null audio. Measure about 60 seconds after settling.
The X observer remains running during seeks, which are excluded from pacing.

Pause at 10.25 s. Alternate between 15.25 and 10.25 s for 24 round trips per
launch. Use a targeted arrow key with xdotool (1 ms delay) for one direction
and an absolute exact mpv IPC seek for the other. Swap their order each round.
Sample the red/cyan marker at window pixel (850, 225) with a 2 ms sleep
between reads. After the change, wait 250 ms and verify pause and position.

See [per-launch timing](gpu-video-swapchain-pacing.csv) and
[per-seek latency](gpu-video-swapchain-latency.csv). These AC results
are separate from the earlier short battery trials.

### Which interactions trigger redraws?

**The player opened its context menu twice.** The GPUI parent handled the
right-click immediately. The child also forwarded it to in-process mpv,
whose MBTN_RIGHT binding requested the same menu later. That second request
could reopen the menu after Escape. The child now forwards motion and left
clicks only. Native mpv retains its own right-click binding.

[Interaction traces](gpu-video-redraws.csv) cover two launches before and
two after the fix. Each launch used the same local 1080p60 clip, direct
VA-API, MAILBOX, reduced motion and a floating 1280×900 window with an
808×489 player inside a private Weston/Xwayland desktop. These are app
measurements, separate from the laptop display comparison.

| Player context menu, 16 open/close cycles per build | Before | After |
|---|---:|---:|
| Clean-to-dirty transitions | 50 | 34 |
| First requests attributed to menu opening | 24 | 8 |
| First requests attributed to menu closing | 16 | 16 |
| Full redraws matched to refresh callbacks | 34 | 20 |
| All submission gaps over 25 ms | 19 | 16 |

Eight clicks per build first dirtied the window through GPUI pressed styling.
Multiple requests can merge. Counting only the menu-opening source misses
those clicks. The short runs establish fewer redundant requests. They give
limited evidence about sustained frame pacing.

**Escape regression check.** Pause the clip, place the pointer at (840, 190)
and sample a 320×220 area starting at (775, 140) every ten pixels. Right-click,
wait alternately 35 or 250 ms, sample the open menu, press Escape and sample
again 400 ms later. All eight opens changed 499 samples in each build.
The old menu remained visible after three of four fast dismissals. The
patched window returned to baseline on all eight attempts.

**Other interactions.** Each phase lasted four seconds. Idle, moving across
the video or lower player area at 30 Hz, holding still and crossing the player
boundary four times per second caused zero dirty transitions across all four
runs. Moving through list rows produced 14–15 hover changes per run plus
one app state update. Eight Quick Jump open/close cycles caused 16 focus
changes per run. These changes have visible effects, so keep them. The
patched Quick Jump runs also had three and six GPU frame replacement
fallbacks. Investigate these with matched workloads before attributing
any difference to the patch.

CSV `dirtyTest` rows precede the fix and `fixedTest` rows follow it.
`requests` lists first invalidations and `triggers` lists those matched to
video draws inside refresh callbacks. Source line numbers refer to the
worktree at measurement time. The key handler can redraw synchronously,
so the counts can differ. The replay cannot identify the cause of an
earlier physical display stall retroactively.

### Quick Jump and late frame notifications

**Keep MAILBOX and skip notifications for frames the UI already painted.**
A key event can make GPUI rebuild the scene while the render thread is
sending a frame notification. If that rebuild picks up the frame first,
the receiver finds no ready slot. It previously requested a second redraw.
The renderer now remembers an ordinary frame wake until the receiver
checks it. The check consumes the flag once. A newer ready frame still
takes the normal path. Errors, new texture registrations and the 50 ms
slot recovery timer retain their redraw paths.

[Six scripted launches](gpu-video-wake-replay.csv) used the same private
desktop, window, local clip and AC power as the interaction test. Run
order was baseline MAILBOX, patched MAILBOX, patched FIFO twice, patched
MAILBOX and baseline MAILBOX. Each launch measured four seconds idle,
four seconds moving over video at 30 Hz, 24 Ctrl+K/Escape cycles at 200 ms
per key, four seconds moving across rows at 30 Hz and eight player menu
cycles at 250 ms per action. Each column covers two launches (51.2 s).
CPU is time-weighted process usage with 100% equal to one logical core.
Other values are totals.

| Metric | Baseline MAILBOX | Patched MAILBOX | Patched FIFO |
|---|---:|---:|---:|
| CPU | 29.84% | 25.37% | 29.80% |
| Focus changes during Quick Jump | 96 | 96 | 96 |
| GPU wake notifications that dirtied the window | 7 | 0 | 0 |
| Already painted wakes handled | untracked | 9 | 26 |
| Full redraws matched to refresh callbacks | 51 | 43 | 51 |
| App submission intervals over 25 ms | 44 | 29 | 49 |
| mpv drops | 13 | 12 | 28 |
| Decoder drops | 0 | 0 | 0 |
| X completion intervals over 25 ms | 122 | 100 | 32 |
| Same-refresh X repeats | 118 | 94 | 0 |

All 35 `video-wake-painted` records matched a prior adoption and a Blade
submission for that sequence. Quick Jump accounted for 27 of them. The
trace analyzer reports the adoption-to-wake delay. Counts of already
painted wakes vary by timing and cannot be equated to saved redraws.

FIFO spaced X completions more evenly but increased app submission gaps
and mpv drops in this workload. Xwayland sometimes reported multiple
completions on one refresh. These timestamps cannot establish panel
scanout. Two launches per configuration are too few to predict a sustained
CPU saving or explain the earlier laptop stalls.

## Playback and seeking

[Per-launch data](gpu-video-release-matrix.csv) cover 16 fresh launches.
Each row below averages two eight-second windows per mode, reversing the
order on the second pass. Drops are totals across both windows. The
decoder drop counter stayed at zero throughout.

| Source | Mode | First picture | CPU | Render | Decode | RSS | Playback rate | mpv drops |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 1080p30 | Native | 567 ms | 34.4% | 37.1% | 3.7% | 208 MiB | 1.00× | 0 |
| 1080p30 | Textures | 530 ms | 15.5% | 36.4% | 6.4% | 183 MiB | 1.00× | 0 |
| 1080p60 | Native | 610 ms | 52.1% | 55.7% | 6.1% | 210 MiB | 1.00× | 16 |
| 1080p60 | Textures | 440 ms | 25.3% | 50.3% | 7.3% | 186 MiB | 1.00× | 0 |
| 2160p30 | Native | 897 ms | 65.0% | 91.1% | 10.3% | 350 MiB | 1.00× | 36 |
| 2160p30 | Textures | 547 ms | 18.4% | 37.5% | 22.5% | 241 MiB | 1.00× | 0 |
| 2160p60 | Native | 1,073 ms | 105.2% | 49.0% | 20.0% | 377 MiB | 0.75× | 576 |
| 2160p60 | Textures | 617 ms | 28.6% | 53.0% | 25.0% | 247 MiB | 1.00× | 2 |

- **Startup.** Textures reached the first visible marker sooner in seven of
  eight pairs. The exception was the second 1080p30 pair. Timings start
  when sending Return to an idle app and exclude process launch and network
  lookup. With only two samples per cell, individual means can move a lot.
- **Seeking.** At 1080p60, issue paused exact seeks to seconds 7, 2, 9, 4,
  11 and 6 per run. Confirm the marker changed and the position is within
  60 ms of the target. Median time across 12 seeks per mode fell from
  472 ms to 115 ms. The slowest seek fell from 705 ms to 142 ms.
- **Pausing.** Two-second snapshots at 1080p60 averaged 1.74% CPU native
  and 2.48% textures. Render engine time stayed flat for both. Longer idle
  trials are needed to distinguish a real CPU cost from sampling noise.
- **4K60.** Native advanced at 0.73× and 0.77× in the two runs and fell
  behind the audio clock by about two seconds. Its lower render utilization
  reflects less work presented. Textures kept up in both runs. The 4K
  sources were downscaled to the same window as the 1080p sources.

## Test setup and limits

Intel Core i7-8650U, Intel UHD Graphics 620, Linux, battery power, release
binary SHA-256 `b337e4093d90ca5a32e968b53d317f64213b8eeb2d60fb47891fa6a6bc9154f6`.
The private 1920×1080 headless Weston session used GL, Xwayland and i3.
Each launch used a disposable profile with a shared warm cache, reduced
motion, hover controls and a measured 827×372 video canvas. Both paths
used the same hardware decoding preference. Forcing `GPUTUBE_GPU_VIDEO=0`
selected native X11 with VAAPI-copy and `1` selected GPU textures with direct
VAAPI. The comparison includes that decoder difference.

Use the [local H.264 fixture recipe](gpu-video-native-comparison.md#recreate-the-input)
at 1080 and 2160, 30 and 60 fps. Playback used 1× speed, looping, null
audio and no frame tracing. For each matrix run, pause, seek to zero,
resume, wait 550 ms and sample eight seconds. Pause again, allow 250 ms
and sample two seconds. Use deltas within uninterrupted playback for mpv
drops since looping resets counters. Measure process CPU from user and
system ticks and GPU engine time from i915 fdinfo, counting each DRM
client once. Sample RSS and DRM residency at the end of each window.

These tests cover local playback on one laptop. Streaming startup,
audible sync, fullscreen output, other GPUs and longer stability runs
remain separate checks.
