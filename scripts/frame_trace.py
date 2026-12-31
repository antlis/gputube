"""Summarize one continuous GPU video playback. See docs/research/gpu-video-textures.md."""

import argparse
import math
from bisect import bisect_right
from collections import Counter
from pathlib import Path


def report(label, samples):
    if not samples:
        return
    values = sorted(samples)
    quantiles = [values[math.ceil(q * len(values)) - 1] / 1000 for q in (.5, .95, .99, 1)]
    print(f"{label:23} {len(values):5}", *(f"{v:8.2f}" for v in quantiles),
          f"{sum(x > 25000 for x in values):6}")


def gaps(timestamps):
    return [b - a for a, b in zip(timestamps, timestamps[1:])]


def refresh_report(ticks, decisions, draws):
    """Match draws only inside their actual callback, for a single X11 window."""
    if not ticks:
        return
    if len({t[0] for t in ticks}) != 1:
        print("Multiple X11 windows in interval, skipping refresh attribution")
        return
    starts = [t[1] for t in ticks]
    report("callback lateness", [t[2] for t in ticks])
    report("callback gaps", gaps(starts))
    report("X event processing", [t[4] - t[3] for t in ticks])
    overruns = sum(end - start + late >= period
                   for _, start, late, _, end, period in ticks)
    print(f"Callbacks reaching the next deadline: {overruns}")
    paths = {"redraw": [], "present": [], "keep-alive": []}
    delayed = []
    sources = Counter()
    long_sources = Counter()
    for i, (_, draw, _, _, submitted, _) in enumerate(draws):
        j = bisect_right(starts, draw) - 1
        if j < 0:
            continue
        _, start, late, refreshed, _, _ = ticks[j]
        decision, path, source = decisions.get(draw, (0, None, None))
        if not (start <= decision <= draw <= refreshed):
            continue
        paths[path].append(draw - decision)
        if source:
            sources[source] += 1
        if i and submitted - draws[i - 1][4] > 25000:
            if source:
                long_sources[source] += 1
            previous = draws[i - 1][4]
            between = j - bisect_right(starts, previous)
            delayed.append((path, late, decision - start, draw - decision, between))
    for path, samples in paths.items():
        report(path + " to Blade", samples)
    for source, count in sources.most_common():
        print(f"Redraw trigger: {source} ({count} draws, {long_sources[source]} gaps >25 ms)")
    if delayed:
        print(f"Long submission gaps matched to callbacks: {len(delayed)} "
              f"(full redraws: {sum(d[0] == 'redraw' for d in delayed)})")
        print(f"Gaps with an intervening refresh and no video submission: "
              f"{sum(d[4] > 0 for d in delayed)}")
        for i, label in enumerate(("late wake", "before decision", "decision to Blade"), 1):
            report(label, [row[i] for row in delayed])


def pause_report(events, draws):
    """Time isolated local toggles. A timer or a second key can win the race."""
    if not any(stage == "toggle" for _, stage in events):
        return
    # Worker and UI log lines can arrive out of clock order.
    timeline = sorted(events + [(draw, "draw") for _, draw, *_ in draws])
    submitted = {draw: end for _, draw, _, _, end, _ in draws}
    steps = ("toggle", "event", "wake", "query", "reply", "notify", "view", "draw")
    state = target = None
    samples = []
    pending = []
    toggles = 0
    for at, stage in timeline:
        if stage == "toggle":
            toggles += 1
            target = {"playing": "paused", "paused": "playing"}.get(state)
            pending = [at] if target else []
            continue
        if stage in ("playing", "paused"):
            state = stage
            if state != target:
                continue
            stage = "view"
        if not pending:
            continue
        if stage == steps[len(pending)]:
            pending.append(at)
            if stage == "draw":
                samples.append([*pending, submitted[at]])
                pending = []
        elif stage in ("event", "wake", "view"):
            # Ambiguous notification or another path already changed the UI.
            pending = []
    print(f"Pause feedback: {len(samples)}/{toggles} complete event-driven toggles")
    for i, label in enumerate(("toggle to event", "event to UI wake", "dispatch query",
                               "state IPC", "reply to notify", "wait for view",
                               "view to Blade", "draw through submit")):
        report(label, [row[i + 1] - row[i] for row in samples])
    report("event to submitted", [row[-1] - row[1] for row in samples])


def seek_report(seeks, fresh, start, end):
    """Match isolated paused seeks to observed marker changes on the same clock."""
    samples = []
    changes = []
    last = -1
    for line in seeks:
        request, visible = (round(float(field) * 1e6) for field in line.split())
        if request < last or visible <= request:
            raise ValueError("Expected ordered, non-overlapping seek and marker timestamps")
        last = visible
        if not start <= request < visible < end:
            continue
        changes.append(visible - request)
        # A stale redraw or OSD refresh can precede the target picture. Only
        # split the time when exactly one new submission is a candidate.
        candidates = [f for f in fresh if request <= f[7] <= visible]
        if len(candidates) == 1 and request <= candidates[0][0]:
            update, render, ready, _, _, _, _, submitted, _ = candidates[0]
            samples.append((update - request, render - update, ready - render,
                            submitted - ready, visible - submitted))
    print(f"Paused seeks: {len(samples)}/{len(changes)} unambiguous frame matches")
    report("seek to marker", changes)
    for i, label in enumerate(("seek to update", "update to render", "render to ready",
                               "ready to submit", "submit to marker")):
        report(label, [row[i] for row in samples])


def summarize(lines, start, end, present=None, seeks=None):
    # One player per log. Repeated UI draws may carry the same texture sequence.
    pause = []
    ticks = []
    decisions = {}
    decision = None
    dirty = None
    requests = Counter()
    frames = {}
    progress_merges = {}
    painted_wakes = []
    draws = []
    seen = set()
    for line in lines:
        if line.startswith("video-pause "):
            _, stage, us = line.split()
            if start <= int(us) < end:
                pause.append((int(us), stage))
        elif line.startswith("video-tick "):
            tick = tuple(map(int, line.split()[1:]))
            if tick[3] >= start and tick[1] < end:
                ticks.append(tick)
        elif line.startswith("video-dirty "):
            _, timestamp, source = line.split(maxsplit=2)
            dirty = (int(timestamp), source.strip())
            if start <= dirty[0] < end:
                requests[dirty[1]] += 1
        elif line.startswith("video-decision "):
            _, at, redraw, present_requested, keep_alive = line.split()
            path = ("redraw" if redraw == "true" else
                    "present" if present_requested == "true" else "keep-alive")
            # Consume even if this callback has no video draw. Forced redraws
            # and older traces can have no corresponding dirty transition.
            source = dirty[1] if path == "redraw" and dirty and dirty[0] <= int(at) else None
            dirty = None
            decision = ((int(at), path, source)
                        if "true" in (redraw, present_requested, keep_alive) else None)
        elif line.startswith("video-wake-painted "):
            _, seq, at = line.split()
            if start <= int(at) < end:
                painted_wakes.append((int(seq), int(at)))
        elif line.startswith("video-progress-merged "):
            _, seq, at = line.split()
            progress_merges[int(seq)] = int(at)
        elif line.startswith("video-frame "):
            _, seq, requested, render, ready, adopted = line.split()
            frames[int(seq)] = tuple(map(int, (requested, render, ready, adopted)))
        elif line.startswith("video-draw "):
            _, seq, _number, draw, acquired, submit, submitted, done = line.split()
            if decision:
                decisions[int(draw)] = decision
                decision = None
            if int(submitted) < start:
                seen.add(int(seq))
            elif int(submitted) < end:
                draws.append(tuple(map(int, (seq, draw, acquired, submit, submitted, done))))
    if not draws:
        raise ValueError("No video draws in this interval. Check GPUTUBE_FRAME_TRACE=1.")
    fresh = []
    merged = []
    late = []
    for idx, (seq, draw, *rest) in enumerate(draws):
        if seq in frames and seq not in seen and frames[seq][-1] <= draw:
            seen.add(seq)
            fresh.append((*frames[seq], draw, *rest))
            at = progress_merges.get(seq)
            if at is not None and frames[seq][2] <= at <= frames[seq][3]:
                merged.append((draws[idx][4] - at, decisions.get(draw, (0, None))[1]))
            # Compare with the immediately preceding submission, including UI redraws.
            if idx:
                previous = draws[idx - 1][4]
                if draws[idx][4] - previous > 25000:
                    ready, adopted = frames[seq][-2:]
                    # Clip overlapping work to the gap. Cleanup includes the
                    # previous GPU wait and can overlap production of this frame.
                    cleanup = draws[idx - 1][5] - previous
                    late.append((max(0, ready - previous), max(0, adopted - max(previous, ready)),
                                 draw - max(previous, adopted), cleanup))
    print(f"{len(draws)} draws, {len(fresh)} matched first draws in interval")
    print("stage (ms)                  n      p50      p95      p99      max    >25")
    if painted_wakes:
        delays = [at - frames[seq][-1] for seq, at in painted_wakes
                  if seq in frames and frames[seq][-1] <= at]
        print(f"Already painted wakes: {len(painted_wakes)} ({len(delays)} matched to adoption)")
        report("adoption to stale wake", delays)
    if merged:
        print(f"Progress merges submitted: {len(merged)} "
              f"(full redraws: {sum(path == 'redraw' for _, path in merged)})")
        report("merge to submission", [delay for delay, _ in merged])
    for i, label in enumerate(("update to render", "mpv render + flush", "ready to adoption",
                               "adoption to draw", "start + acquire", "encode", "submit + present",
                               "cleanup + prior wait")):
        report(label, [f[i + 1] - f[i] for f in fresh if f[i]])
    for i, label in ((2, "ready gaps"), (7, "new submission gaps")):
        report(label, gaps([f[i] for f in fresh]))
    report("all submission gaps", gaps([d[4] for d in draws]))
    if late:
        print(f"Before {len(late)} long gaps ending in a new frame:")
        for i, label in enumerate(("wait for ready", "ready to adoption", "adoption to draw",
                                   "prior cleanup (overlap)")):
            report(label, [row[i] for row in late])
        print("Prior cleanup >= half a 60 Hz period: "
              f"{sum(row[3] >= 8334 for row in late)}/{len(late)}")
    if seeks is not None:
        seek_report(seeks, fresh, start, end)
    # Key dispatch can rebuild the scene synchronously before the next
    # refresh. Count clean-to-dirty transitions separately from callbacks.
    for source, count in requests.most_common():
        print(f"Dirty transitions: {source} ({count})")
    refresh_report(ticks, decisions, draws)
    pause_report(pause, draws)
    if present is not None:
        present_report(present, start, end)


def present_report(lines, start, end):
    """Count refreshes on one X window, including native mpv without a GPUI trace."""
    timestamps = []
    refreshes = []
    skips = 0
    for line in lines:
        receipt, ust, msc, mode, _serial = line.split()
        if start <= float(receipt) * 1e6 < end:
            if int(mode) == 2:
                skips += 1
            else:
                timestamps.append(int(ust))
                refreshes.append(int(msc))
    print(f"X Present: {len(timestamps)} non-skipped, {skips} skipped")
    if len(timestamps) < 2:
        return
    report("X non-skipped gaps", gaps(timestamps))
    steps = gaps(refreshes)
    if min(steps) < 0 or not any(steps):
        print("Refresh counter unavailable or reset")
        return
    missing = sum(max(0, step - 1) for step in steps)
    print(f"Refreshes without a completion: {missing}, same-refresh repeats: {steps.count(0)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path, nargs="?", help="GPUI frame trace (omit for X Present alone)")
    parser.add_argument("--present", type=Path)
    parser.add_argument("--seek-times", type=Path,
                        help="Paused seek request and marker change in monotonic seconds per line")
    parser.add_argument("--start", type=float, default=0, help="CLOCK_MONOTONIC seconds")
    parser.add_argument("--end", type=float, default=math.inf, help="CLOCK_MONOTONIC seconds")
    args = parser.parse_args()
    if args.log is None:
        if not args.present or args.seek_times:
            parser.error("Provide a trace log or use --present alone")
        print("stage (ms)                  n      p50      p95      p99      max    >25")
        with args.present.open() as events:
            present_report(events, args.start * 1e6, args.end * 1e6)
        raise SystemExit(0)
    with args.log.open(errors="replace") as log:
        summarize(log, args.start * 1e6, args.end * 1e6,
                  args.present.read_text().splitlines() if args.present else None,
                  args.seek_times.read_text().splitlines() if args.seek_times else None)
