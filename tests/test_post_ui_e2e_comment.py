#!/usr/bin/env python3
"""Tests for the UI e2e PR comment publisher's artifact path checks."""
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import post_ui_e2e_comment as post


class ContainedFileTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.out = (self.tmp / "ui").resolve()
        self.out.mkdir()
        (self.out / "shot.png").write_bytes(b"png")
        (self.tmp / "secret.txt").write_bytes(b"secret")

    def tearDown(self):
        self._tmp.cleanup()

    def test_accepts_regular_file_in_output_dir(self):
        self.assertEqual(post.contained_file(self.out, "shot.png"), self.out / "shot.png")

    def test_rejects_paths_outside_output_dir(self):
        for name in ("/etc/passwd", str(self.tmp / "secret.txt"), "../secret.txt", "sub/shot.png", "..", "", "shot.png/.."):
            self.assertIsNone(post.contained_file(self.out, name), name)

    def test_rejects_symlink_and_directory(self):
        (self.out / "link.png").symlink_to(self.tmp / "secret.txt")
        (self.out / "dir.png").mkdir()
        self.assertIsNone(post.contained_file(self.out, "link.png"))
        self.assertIsNone(post.contained_file(self.out, "dir.png"))


if __name__ == "__main__":
    unittest.main()
