#!/usr/bin/env python3
"""Tests for scripts/factory_qa.py's parsing and QA gate decisions."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import factory_qa as qa

HEAD = "a" * 40
UI_BODY = """<!-- ui-e2e-media -->

## UI e2e — 28 passed, 0 failed

[Workflow run](https://github.com/o/r/actions/runs/555) · media artifact: `ui-e2e-media`

### ✅ Dark accent preset (2.1s)

![dark-accent-blue.png](https://raw.githubusercontent.com/o/r/abc/run-1/dark-accent-blue.png)

![dark-accent-preview.gif](https://raw.githubusercontent.com/o/r/abc/run-1/dark-accent-preview.gif)

### ✅ Dark settings (2.0s)

![dark-settings-start.png](https://raw.githubusercontent.com/o/r/abc/run-1/dark-settings-start.png)
"""

ISSUE = {
    "number": 199,
    "title": "Add accent color presets",
    "url": "https://github.com/o/r/issues/199",
    "body": "## Acceptance criteria\n\n- [ ] Preset applies live\n- [x] Persisted in settings\n\n### Notes\n- [ ] Not a criterion\n",
}


def pr(is_draft=False, mergeable="MERGEABLE", merge_state="CLEAN"):
    return {
        "number": 203,
        "title": "Add configurable accent color presets",
        "body": "Closes #199",
        "state": "OPEN",
        "isDraft": is_draft,
        "headRefOid": HEAD,
        "mergeable": mergeable,
        "mergeStateStatus": merge_state,
        "url": "https://github.com/o/r/pull/203",
        "comments": [],
    }


CHECKS = [
    {"name": "ui-e2e", "state": "SUCCESS", "bucket": "pass", "link": "https://example/run/1", "workflow": "UI e2e"},
    {"name": "publish", "state": "SUCCESS", "bucket": "pass", "link": "https://example/run/3", "workflow": "UI e2e"},
]
REVIEW = {"verdict": "clean", "head": HEAD, "run": 42, "body": "No findings."}
UI_RUN = {"id": 555, "status": "completed", "conclusion": "success", "head_sha": HEAD}


class ParsingTests(unittest.TestCase):
    def test_issue_ref(self):
        self.assertEqual(qa.parse_issue_ref("Summary\n\nCloses #199"), 199)
        self.assertEqual(qa.parse_issue_ref("Fixes: #7"), 7)
        self.assertIsNone(qa.parse_issue_ref("No issue link"))

    def test_acceptance_criteria(self):
        items = qa.parse_acceptance_criteria(ISSUE["body"])
        self.assertEqual(items, [
            {"checked": False, "text": "Preset applies live"},
            {"checked": True, "text": "Persisted in settings"},
        ])

    def test_ui_media_parses_run_and_screenshots(self):
        comment = {"id": "9", "body": UI_BODY, "url": "https://github.com/o/r/pull/203#issuecomment-9"}
        media = qa.parse_ui_media(comment)
        self.assertEqual(media["run_url"], "https://github.com/o/r/actions/runs/555")
        self.assertEqual(media["run_id"], 555)
        self.assertEqual(media["summary"], "28 passed, 0 failed")
        names = [s["name"] for s in media["screenshots"]]
        self.assertEqual(names, ["dark-accent-blue.png", "dark-settings-start.png"])

    def test_relevant_screenshots_match_title_and_limit(self):
        media = qa.parse_ui_media({"id": "1", "body": UI_BODY, "url": "u"})
        matched = qa.relevant_screenshots(media["screenshots"], [pr()["title"]])
        self.assertEqual([s["name"] for s in matched], ["dark-accent-blue.png"])


class EvaluateTests(unittest.TestCase):
    def media(self):
        return qa.parse_ui_media({"id": "9", "body": UI_BODY, "url": "https://github.com/o/r/pull/203#issuecomment-9"})

    def test_passed_when_review_clean_checks_green_and_mergeable(self):
        report = qa.evaluate_qa(pr(), REVIEW, CHECKS, self.media(), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        self.assertEqual(report["verdict"], "passed")
        self.assertEqual(report["blockers"], [])
        self.assertEqual(report["screenshots"][0]["name"], "dark-accent-blue.png")
        self.assertEqual(len(report["acceptance_criteria"]), 2)
        self.assertIn("https://github.com/o/r/actions/runs/42", report["gates"][1]["link"])

    def test_review_findings_fail(self):
        review = dict(REVIEW, verdict="findings")
        report = qa.evaluate_qa(pr(), review, CHECKS, self.media(), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        self.assertEqual(report["verdict"], "failed")
        self.assertTrue(any("OpenCode review" in b for b in report["blockers"]))

    def test_pending_checks_pending(self):
        checks = [dict(CHECKS[0], bucket="pending", state="IN_PROGRESS"), CHECKS[1]]
        report = qa.evaluate_qa(pr(), REVIEW, checks, self.media(), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        self.assertEqual(report["verdict"], "pending")

    def test_missing_required_check_is_pending(self):
        report = qa.evaluate_qa(pr(), REVIEW, [CHECKS[1]], self.media(), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        self.assertEqual(report["verdict"], "pending")

    def test_failed_check_fails(self):
        checks = [dict(CHECKS[0], bucket="fail", state="FAILURE"), CHECKS[1]]
        report = qa.evaluate_qa(pr(), REVIEW, checks, self.media(), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        self.assertEqual(report["verdict"], "failed")

    def test_conflicting_merge_fails(self):
        report = qa.evaluate_qa(pr(mergeable="CONFLICTING", merge_state="DIRTY"), REVIEW, CHECKS,
                                self.media(), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        self.assertEqual(report["verdict"], "failed")

    def test_draft_and_missing_screenshots_pending(self):
        report = qa.evaluate_qa(pr(is_draft=True), REVIEW, CHECKS,
                                qa.parse_ui_media(None), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        self.assertEqual(report["verdict"], "pending")

    def test_stale_ui_comment_from_old_run_is_not_trusted(self):
        report = qa.evaluate_qa(pr(), REVIEW, CHECKS, self.media(), ["ui-e2e"], ISSUE, "o/r",
                                {"id": 556, "status": "completed", "conclusion": "success"})
        self.assertEqual(report["verdict"], "pending")
        self.assertEqual(report["screenshots"], [])
        self.assertEqual(report["ui_media"], {})

    def test_failed_ui_run_fails_qa(self):
        report = qa.evaluate_qa(pr(), REVIEW, CHECKS, self.media(), ["ui-e2e"], ISSUE, "o/r",
                                {"id": 555, "status": "completed", "conclusion": "failure"})
        self.assertEqual(report["verdict"], "failed")

    def test_render_comment_links_screenshots_and_criteria(self):
        report = qa.evaluate_qa(pr(), REVIEW, CHECKS, self.media(), ["ui-e2e"], ISSUE, "o/r", UI_RUN)
        body = qa.render_comment(report, "o/r", 203, report["pr_url"])
        self.assertTrue(body.startswith(qa.MARKER))
        self.assertIn("Factory QA", body)
        self.assertIn("dark-accent-blue.png", body)
        self.assertIn("https://raw.githubusercontent.com/o/r/abc/run-1/dark-accent-blue.png", body)
        self.assertIn("Persisted in settings", body)
        self.assertIn("Human merge decision remains", body)


if __name__ == "__main__":
    unittest.main()
