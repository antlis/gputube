"""Synthetic timing cases for the GPU video trace analyzer."""

import io
import unittest
from contextlib import redirect_stdout

from scripts.frame_trace import summarize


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
