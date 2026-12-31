"""Synthetic timing cases for the GPU video trace analyzer."""

import io
import unittest
from contextlib import redirect_stdout

from scripts.frame_trace import present_report, summarize


TRACE = """video-frame 1 1 2 3 4
video-decision 100 true true false
video-draw 1 1 200 300 400 500 600
video-tick 42 90 10 650 700 16667
video-decision 16800 false false false
video-tick 42 16760 13 16900 17000 16667
video-frame 2 600 700 800 900
video-decision 33500 true true false
video-draw 2 2 36000 36100 36200 36300 36400
video-tick 42 33430 16 36500 36600 16667
video-decision 50100 false true false
video-draw 2 3 50200 50300 50400 50500 50600
video-tick 42 50100 19 50700 66800 16667
"""


def analyze(trace=TRACE, start=0):
    output = io.StringIO()
    with redirect_stdout(output):
        summarize(trace.splitlines(), start, 70000,
                  ["0.0005 500 1 0 1", "0.0363 36300 2 2 2", "0.0505 50500 3 1 3"])
    return output.getvalue()


class FrameTraceTest(unittest.TestCase):
    def test_painted_wakes_match_sequence_and_interval(self):
        trace = TRACE + """video-wake-painted 1 800
video-wake-painted 2 1900
video-wake-painted 3 2000
video-wake-painted 2 70000
"""
        output = analyze(trace, start=1000)
        self.assertIn("Already painted wakes: 2 (1 matched to adoption)", output)
        self.assertRegex(output, r"adoption to stale wake +1 +1\.00")

    def test_redraw_trigger_matches_only_the_next_callback(self):
        trace = "video-dirty 80 notify src/app.rs:1\n" + TRACE.replace(
            "video-decision 33500", "video-dirty 33000 refresh path with spaces:3\nvideo-decision 33500")
        output = analyze(trace)
        self.assertIn("notify src/app.rs:1 (1 draws, 0 gaps >25 ms)", output)
        self.assertIn("refresh path with spaces:3 (1 draws, 1 gaps >25 ms)", output)
        self.assertNotIn("src/app.rs:1", analyze(trace, start=1000))

    def test_unmatched_trigger_does_not_leak_to_later_redraw(self):
        trace = TRACE.replace("video-decision 16800", "video-dirty 16000 notify stale:2\nvideo-decision 16800")
        output = analyze(trace)
        self.assertIn("Dirty transitions: notify stale:2 (1)", output)
        self.assertNotIn("Redraw trigger", output)
        self.assertNotIn("Dirty transitions", analyze(trace, start=17000))

    def test_pause_trace_requires_changed_view_and_complete_path(self):
        trace = TRACE + """video-pause playing 1000
video-pause toggle 2000
video-pause event 3000
video-pause wake 4000
video-pause query 5000
video-pause reply 7000
video-pause notify 8000
video-pause playing 9000
video-pause paused 11000
video-pause toggle 38000
video-pause playing 39000
video-pause event 40000
video-pause toggle 41000
"""
        output = analyze(trace)
        self.assertIn("1/3 complete event-driven toggles", output)
        self.assertRegex(output, r"state IPC +1 +2\.00")
        self.assertRegex(output, r"wait for view +1 +3\.00")
        self.assertRegex(output, r"event to submitted +1 +33\.30")

    def test_seek_marker_excludes_repeat_and_counts_ambiguous_intervals(self):
        out = io.StringIO()
        with redirect_stdout(out):
            summarize(TRACE.splitlines(), 0, 70000, seeks=["0.00055 0.051"])
            summarize(TRACE.splitlines(), 0, 70000, seeks=["0 0.052"])
        text = out.getvalue()
        self.assertIn("1/1 unambiguous frame matches", text)
        self.assertRegex(text, r"seek to update +1 +0\.05")
        self.assertRegex(text, r"submit to marker +1 +14\.70")
        self.assertIn("0/1 unambiguous frame matches", text)
        self.assertRegex(text, r"seek to marker +1 +52\.00")

    def test_seek_already_in_flight_or_outside_window(self):
        out = io.StringIO()
        with redirect_stdout(out):
            summarize(TRACE.splitlines(), 500, 70000,
                      seeks=["0 0.0004", "0.001 0.042", "0.045 0.071"])
        self.assertIn("0/1 unambiguous frame matches", out.getvalue())

    def test_reject_overlapping_seek_probes(self):
        with self.assertRaises(ValueError), redirect_stdout(io.StringIO()):
            summarize(TRACE.splitlines(), 0, 70000, seeks=["0 0.03", "0.02 0.04"])

    def test_long_gap_includes_previous_cleanup(self):
        output = analyze(TRACE.replace("400 500 600", "400 500 9500"))
        self.assertIn("Prior cleanup >= half a 60 Hz period: 1/1", output)
        self.assertRegex(output, r"prior cleanup .* +1 +9\.00")

    def test_progress_merge_counts_only_the_first_submission(self):
        trace = TRACE.replace("video-frame 2", "video-progress-merged 2 850\nvideo-frame 2")
        trace = trace.replace("33500 true true", "33500 false true")
        output = analyze(trace)
        self.assertIn("Progress merges submitted: 1 (full redraws: 0)", output)
        self.assertRegex(output, r"merge to submission +1 +35\.45")
        self.assertNotIn("Progress merges", analyze(trace, start=40000))
        self.assertNotIn("Progress merges", analyze(trace.replace("2 850", "2 500")))

    def test_present_only_counts_refreshes_between_accepted_events(self):
        out = io.StringIO()
        with redirect_stdout(out):
            present_report(["0 1 1 0 1", "1 10 5 0 2", "2 20 6 2 3",
                            "3 30 8 0 4", "4 30 8 1 5", "5 40 20 1 6"], 1e6, 5e6)
        self.assertIn("3 non-skipped, 1 skipped", out.getvalue())
        self.assertIn("Refreshes without a completion: 2, same-refresh repeats: 1", out.getvalue())

    def test_present_counter_reset_is_not_a_stall(self):
        out = io.StringIO()
        with redirect_stdout(out):
            present_report(["1 10 90 0 1", "2 20 2 0 2"], 0, 3e6)
        self.assertIn("counter unavailable or reset", out.getvalue())

    def test_idle_tick_and_redraw(self):
        output = analyze()
        self.assertIn("3 draws, 2 matched first draws", output)
        self.assertIn("Long submission gaps matched to callbacks: 1 (full redraws: 1)", output)
        self.assertIn("Gaps with an intervening refresh and no video submission: 1", output)
        self.assertIn("Callbacks reaching the next deadline: 1", output)
        self.assertIn("2 non-skipped, 1 skipped", output)

    def test_repeat_crossing_interval_is_not_a_new_frame(self):
        output = analyze(start=40000)
        self.assertIn("1 draws, 0 matched first draws", output)
        self.assertIn("1 non-skipped, 0 skipped", output)

    def test_ambiguous_window_is_not_attributed(self):
        output = analyze(TRACE.replace("42 50100", "43 50100"))
        self.assertIn("Multiple X11 windows", output)
        self.assertNotIn("gaps matched to callbacks", output)
