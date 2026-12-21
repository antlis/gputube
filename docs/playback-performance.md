# Faster mpv playback and native SABR

Proposed implementation order. Each numbered stage can ship or roll back independently.
Optimize click-to-visible-frame and seek-to-visible-frame at the requested quality.
Also measure sustained playback. A lower resolution, extra stalls or a silent fallback
can make a startup number look better while making the experience worse.

Keep GPUI, the existing mpv default, Shaka as an optional comparison and yt-dlp as
the safety net. Add native SABR as an optional mpv **source**. Keep the existing
renderer, player controls and state machine. See the [feasibility study](research/native-sabr.md)
for the synthetic DASH test and the pinned Rust candidate.

## Implementation and evidence

- Direct playback now shares visitor refresh, defers chapters, joins matching
  prefetch work with a bounded wait, checks cache scope and URL expiry, and
  reuses playable link metadata. mpv batches state queries and polls faster
  while loading. Verbose embedded logging requires `GPUTUBE_MPV_LOG=1`.
- The optional `GPUTUBE_MEDIA_PRELOAD=1` experiment stages up to 1 MiB per track
  for one unstarted Up next VOD during the last 30 seconds. Staged data expires
  after 60 seconds. Keep this off on metered networks. Resume-region preload
  and direct delivery that skips the resolver hook remain unverified.
- The [paired libmpv measurements](research/playback-benchmarks.md) did not
  justify changing cache defaults. These are local playback-restart measurements.
  Screen sampling is a separate regression check.
- [Native SABR](../tools/sabr-probe/README.md) uses a separate process to isolate
  QuickJS. mpv opens a two-track EDL over loopback. Indexed test media passes
  forward and backward seeks. The X11 app tests cover visible frames, paused
  fallback, load replacement and early failure. The default, Shaka, native and
  combined test builds pass on Linux.
- Public YouTube probes failed during bootstrap. The real-video X11 check
  succeeded through Direct, including after native timeout. Adaptive quality,
  real SABR seeks and sustained playback remain blocked on reliable media
  delivery. Windows, Wayland, signed-in playback, PiP and release packages
  need separate validation.

The checklist below tracks the original acceptance criteria. Partial work
stays open until the corresponding measurements and platform checks pass.

## 0. Establish a baseline before changing defaults

- [ ] Record the exact working tree, build profile, mpv and FFmpeg versions,
  display backend, hardware decoder actually used, codec, resolution, network
  route and prefetch state. Use release builds and a fixed video set.
- [ ] Give each user action a load ID and each retry an attempt ID. Trace selection,
  resolver queue time, cache hit or join, player response, URL processing, optional
  metadata wait, mpv creation or reuse, load command, first media byte where
  observable, decoder readiness, playback restart and reveal of the correct surface.
  Record elapsed times on monotonic clocks. Correlate separate processes explicitly.
  Keep traces local and opt-in. Exclude signed URLs, cookies, tokens and account IDs.
- [ ] Use mpv events for repeatable internal timing. Validate against screen capture
  with distinct frame markers and a visible input cue. A load event, advancing audio
  or a previously displayed frame cannot establish first visible video. Measure
  paused resume and audio-only separately. Include startup cost and idle memory
  so moving work to app launch stays visible.
- [ ] Build a deterministic local fixture with independent delays for player,
  chapters and media, plus bandwidth changes, failures and expired responses.
  Test fresh launch, warm player with cold URL, in-flight hover, completed hover,
  next item, resume, buffered and distant seeks, rapid A → B → A and slow links.
  Verify unprefetched playback with prefetch disabled.
- [ ] Alternate baseline and candidate runs on the same machine. Start with 30
  paired runs per key local scenario, increase to 100 for tail decisions. Report
  median, p95, failure and timeout counts, rebuffer seconds per minute, dropped
  frames, A/V offset, CPU, peak process-tree memory and unused prefetched bytes.
  Separate cold and warm runs, successes and fallbacks. Confirm with a small
  rate-limited real-video sample. Never infer network gains from local files.

**Proposed promotion rule.** Establish run-to-run noise first. Aim for at least
10% improvement in median or p95 on the targeted case, beyond noise. Investigate
any repeatable p95 regression over 5% elsewhere. Reject changes that introduce
wrong media, broken controls, new stalls, playback failures or unbounded resource
growth. Treat ambiguous results as inconclusive. Apply this speed rule to tuning
and default selection. SABR-only compatibility can justify an optional source.

## 1. Remove avoidable work from direct playback

- [ ] In [stream.rs](../src/backend/stream.rs), share one visitor cache between
  `visitor_data` and `forget_visitor`. They currently declare separate statics.
  Invalidate the rejected value on disk and in memory without discarding a newer
  concurrent refresh. Test stale → fresh → success, one retry maximum, concurrent
  misses and network failure.
- [ ] Both direct clients can wait another 1,200 ms for `/next` after the player
  response. Share one chapter request across the two attempts. Deliver playable
  tracks immediately. Preserve chapters already available and deliver late ones
  to the active load and cache. The yt-dlp shim can exit after writing JSON, so
  give late work a persistent owner in the app. Test a delayed response, TV
  fallback, chapter navigation, replacement and cancellation.
- [ ] Trace the existing mpv reuse and visibility logic in
  [playback.rs](../src/app/playback.rs) and [mpv.rs](../src/backend/mpv.rs).
  Separate time spent decoding from time hidden awaiting the next state poll.
  If material, wake GPUI on relevant player events with a polling fallback.
  Test black frames, old frames, audio-only, paused loads, PiP and window changes.

## 2. Make prefetch useful to foreground playback

- [ ] Retain the current hover delay, next-item priority, list warming, pooled
  HTTP client and warm JS runtime as baselines. Measure duplicate work across the
  app and mpv's separate resolver process. Let a click promote or join matching work
  with a bounded wait. A process-local map alone cannot coordinate the shim.
  Recover if the producer exits. Never queue a click behind four speculative jobs.
- [ ] Separate queued, pending, usable, transient failure and unavailable states.
  The current scheduler marks a job before completion and ignores its result.
  Back off permanent failures, retry transient ones briefly and let explicit play
  recover. Check signed URL expiry with a margin. Scope reuse to video, format,
  audio selection, account and network generation. Prevent late writes after
  logout, proxy changes, format changes or cancellation.
- [ ] Benchmark a direct handoff of resolved tracks to mpv against the current
  hook. Keep it only if it preserves headers, subtitles, chapters, resume, audio
  choice, history and fallback. Test both initial load and subsequent loadfile.
- [ ] Trial one opt-in media preload for the most likely next item. Start with
  a 2 MiB total speculative cap and a short expiry. Fetch only bytes the player
  can reuse, including initialization and the target resume region. Prove reuse
  with request logs before enabling it. An app HTTP cache is separate from mpv's.
  Cancel on navigation, buffering, route change or prefetch disable. Avoid live,
  metered and background speculation by default. Never mark a preload watched.

## 3. Tune mpv for both sources

- [ ] Benchmark one variable at a time against existing defaults. Compare cold
  player creation with idle initialization, decoder selection, demux probing,
  initial cache wait, read-ahead, backward cache and exact versus keyframe seek
  during scrubbing. Coalesce drag events and finish at the exact requested time.
  Measure fast, bandwidth-limited and bursty links including high playback speeds.
- [ ] Preserve user mpv arguments, hardware decoding preferences, direct YouTube
  1 MiB request handling and separate live settings. Scope source-specific options
  per load and reset on reuse. Keep cache waits sufficient to avoid immediate
  rebuffering. Test software decoding and decoder fallback.
- [ ] Measure networking separately for app HTTP, mpv media and SABR. Reuse
  connections within each where supported. Compare time to first byte, retries,
  connection counts and throughput before adding a relay to direct playback.

## 4. Prove native SABR in isolation

This work can begin after stage 0 independently of direct-path tuning.

- [ ] Pin the [candidate revision](https://github.com/moderntube/innertube-rs/tree/40a419174d39b78838e739107b0a29d12bf1b494)
  in a standalone harness. Check license notices, build toolchain, async runtime,
  TLS/proxy behavior and the QuickJS 0.12 versus 0.14 native linkage risk.
  Test both JS consumers in a combined build before adding an optional dependency.
  Verify default builds remain free of WebView and new SABR runtime requirements.
- [ ] Demonstrate sustained playback of a public VOD through the upstream mux
  example. Then inspect real audio and video pieces for timestamps, initialization,
  indexes, discontinuities and format changes. Test session refresh and clean stop.
  Do not assume a pinned height guarantees a stable representation.
- [ ] If reliable indexes exist, serve a static DASH manifest and separate
  fragments from a loopback-only server with opaque per-load paths and a strict
  allowlist. Keep upstream traffic on the configured route. Map time independently
  for audio and video. Bound the combined SABR store and mpv cache. Interrupt
  obsolete requests on seek and teardown. Keep blocking reads off GPUI.
- [ ] If indexes are unavailable, compare reopening a timestamped mux at the
  requested position with a different segment transport. Prove duration, resume,
  accurate position reporting and uncached forward/backward seeks before choosing.
  Stop at the prototype if neither works reliably.

## 5. Integrate and roll out

- [ ] Add an opt-in Cargo feature and runtime source choice under mpv. Start
  with fixed-quality VOD. Own the session for the load lifetime and retain the
  canonical video identity separately from the local URL. Audit URL comparisons
  in loading, stall detection, history, subtitles and SponsorBlock.
- [ ] Route unsupported media directly to the existing resolver. On SABR failure,
  stop the session and resume through direct mpv once at the last confirmed time,
  retaining pause, speed, volume and track preferences. Coordinate with existing
  stall retries. Test failure before first frame, midstream, during seek and after
  cancellation. Never restart an obsolete load or loop between sources.
- [ ] Add adaptive quality only after fixed-quality seeks pass. Test bandwidth
  drops and recovery, codec changes, repeated initialization, timestamp overlap,
  manual caps and dubbed audio. Keep live and DVR on existing paths until separately
  verified. Evaluate session warming and segment prefetch under stage 2 budgets.
- [ ] Run default, Shaka-only, native-only and combined feature builds. Test Linux
  X11 and Wayland, Windows external mpv, proxy changes, signed-in and anonymous
  playback, local files, playlists, PiP and packaging. Mark untested platforms
  explicitly. Compare all sources under stage 0 conditions. Leave native SABR
  opt-in until evidence supports a change. Roll back via source selection without
  migrating saved data.

**First deliverable:** a reproducible baseline and regression fixtures for slow
chapters, stale visitor retry and click-during-prefetch. Land each optimization
separately with before/after results and a documented way to disable or revert it.
