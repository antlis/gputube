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
        for name in ("/etc/passwd", str(self.tmp / "secret.txt"), "../secret.txt", "sub/shot.png", "..", "", "shot.png/..", "bad\nname.png", "bad\x7f.png"):
            self.assertIsNone(post.contained_file(self.out, name), name)

    def test_rejects_symlink_and_directory(self):
        (self.out / "link.png").symlink_to(self.tmp / "secret.txt")
        (self.out / "dir.png").mkdir()
        self.assertIsNone(post.contained_file(self.out, "link.png"))
        self.assertIsNone(post.contained_file(self.out, "dir.png"))


class CommentRenderingTests(unittest.TestCase):
    def test_media_names_include_preview_and_video(self):
        case = {"screenshots": ["a.png", "b.png"], "video_preview": "clip-preview.gif", "video": "clip.mp4"}
        self.assertEqual(post.case_media_names(case), ["a.png", "b.png", "clip-preview.gif", "clip.mp4"])

    def test_passed_case_renders_inline_preview_and_markdown_details(self):
        results = {"passed": 1, "failed": 0, "cases": [{
            "status": "passed", "title": "Case", "duration_ms": 1234,
            "screenshots": ["shot.png"], "video_preview": "preview.gif", "video": "clip.mp4",
        }]}
        urls = {
            "shot.png": "https://example.test/shot.png",
            "preview.gif": "https://example.test/preview.gif",
            "clip.mp4": "https://example.test/clip.mp4",
        }
        body = post.build_comment(results, urls, "", "https://example.test/run")
        self.assertIn("![Screen recording preview](https://example.test/preview.gif)", body)
        self.assertIn("[▶ Full screen recording (clip.mp4)](https://example.test/clip.mp4)", body)
        self.assertIn("<details>\n<summary>Screenshots</summary>\n\n![shot.png](https://example.test/shot.png)\n\n</details>", body)

    def test_failed_case_shows_images_without_details(self):
        results = {"passed": 0, "failed": 1, "cases": [{
            "status": "failed", "title": "Broken", "error": "boom",
            "screenshots": ["failed.png"],
        }]}
        body = post.build_comment(results, {"failed.png": "https://example.test/failed.png"}, "", "https://example.test/run")
        self.assertNotIn("<details>", body)
        self.assertIn("![failed.png](https://example.test/failed.png)", body)

    def test_artifact_text_cannot_inject_markdown(self):
        results = {"passed": 1, "failed": 0, "cases": [{
            "status": "passed", "title": "Evil\n[click](https://example.test) <img src=x>",
            "error": "bad`\nline", "screenshots": ["shot].png"],
        }]}
        body = post.build_comment(results, {"shot].png": "https://example.test/shot.png"}, "", "https://example.test/run")
        self.assertNotIn("\n[click]", body)
        self.assertNotIn("<img src=x>", body)
        self.assertIn("\\[click\\]", body)
        self.assertIn("`bad' line`", body)
        self.assertIn("![shot\\].png](https://example.test/shot.png)", body)

    def test_sticky_comment_requires_bot_author(self):
        self.assertTrue(post.is_sticky_comment({"user": {"login": "github-actions[bot]"}, "body": post.MARKER}))
        self.assertFalse(post.is_sticky_comment({"user": {"login": "someone"}, "body": post.MARKER}))
        self.assertFalse(post.is_sticky_comment({"user": {"login": "github-actions[bot]"}, "body": "other"}))

    def test_comment_length_is_capped(self):
        body = post.cap_comment("a" * (post.MAX_COMMENT_CHARS + 1000))
        self.assertLessEqual(len(body), post.MAX_COMMENT_CHARS)
        self.assertTrue(body.endswith(post.TRUNCATION_NOTE))

    def test_large_results_file_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "results.json"
            path.write_bytes(b"{" + b" " * post.MAX_RESULTS_BYTES + b"}")
            self.assertIsNone(post.read_results(path))


if __name__ == "__main__":
    unittest.main()
