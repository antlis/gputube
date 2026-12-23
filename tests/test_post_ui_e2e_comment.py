#!/usr/bin/env python3
"""Tests for the UI e2e PR comment publisher's artifact path checks."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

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


class MediaValidationTests(unittest.TestCase):
    PNG = b"\x89PNG\r\n\x1a\n" + b"\x00" * 8
    GIF = b"GIF89a" + b"\x00" * 8
    MP4 = b"\x00\x00\x00\x18ftypisom" + b"\x00" * 8

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.out = (self.tmp / "ui").resolve()
        self.out.mkdir()
        (self.out / "shot.png").write_bytes(self.PNG)
        (self.out / "preview.gif").write_bytes(self.GIF)
        (self.out / "clip.mp4").write_bytes(self.MP4)

    def tearDown(self):
        self._tmp.cleanup()

    def test_media_kind_requires_matching_extension_and_magic(self):
        self.assertEqual(post.media_kind("a.png", self.PNG), "png")
        self.assertEqual(post.media_kind("a.gif", self.GIF), "gif")
        self.assertEqual(post.media_kind("a.mp4", self.MP4), "mp4")
        self.assertIsNone(post.media_kind("a.png", b"<html>not png</html>"))
        self.assertIsNone(post.media_kind("a.png", self.GIF))
        self.assertIsNone(post.media_kind("a.html", self.PNG))
        self.assertIsNone(post.media_kind("a.mp4", b"not mp4"))

    def test_collect_media_skips_non_media_and_keeps_supported_images_video(self):
        (self.out / "evil.png").write_bytes(b"<html>not media</html>")
        results = {"cases": [{"screenshots": ["shot.png", "evil.png", "preview.gif"], "video": "clip.mp4"}]}
        names = [path.name for path in post.collect_media(self.out, results)]
        self.assertEqual(names, ["shot.png", "preview.gif", "clip.mp4"])

    def test_collect_media_stops_at_total_byte_limit(self):
        results = {"cases": [{"screenshots": ["shot.png", "preview.gif"]}]}
        with mock.patch.object(post, "MAX_TOTAL_MEDIA_BYTES", len(self.PNG)):
            names = [path.name for path in post.collect_media(self.out, results)]
        self.assertEqual(names, ["shot.png"])

    def test_upload_media_rejects_invalid_media_before_api_calls(self):
        (self.out / "evil.png").write_bytes(b"<html>not media</html>")
        with mock.patch.object(post, "api") as api:
            with self.assertRaises(RuntimeError):
                post.upload_media("repo", "1", "run", "1", [self.out / "evil.png"])
        api.assert_not_called()

    def test_upload_media_links_use_commit_sha(self):
        replies = [
            (201, {"sha": "blob1"}),
            (201, {"sha": "tree1"}),
            (201, {"sha": "commit1"}),
            (404, "not found"),
            (201, {}),
        ]
        with mock.patch.object(post, "api", side_effect=replies) as api:
            urls, branch, previous = post.upload_media("repo", "1", "123", "2", [self.out / "shot.png"])
        self.assertEqual(branch, "ui-e2e-media-pr-1")
        self.assertIsNone(previous)
        self.assertEqual(urls["shot.png"], "https://raw.githubusercontent.com/repo/commit1/run-123-2/shot.png")
        self.assertEqual(api.call_count, len(replies))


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
