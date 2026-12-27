#!/usr/bin/env python3
"""Build and post the factory QA report for a pull request.

The report is a sticky PR comment (marker `<!-- factory-qa -->`) bound to the current PR head:
OpenCode review verdict, required CI checks, mergeability, linked UI e2e screenshots, and the
linked issue's acceptance criteria. Re-running recomputes everything from current GitHub state
and updates the same comment in place, so a stale failed/pending report is replaced once the
cause is fixed or the head changes.

Exit codes: 0 passed, 1 failed, 2 pending, 3 error/usage.
"""

from __future__ import annotations

import argparse
import datetime
import json
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import factory_review

MARKER = "<!-- factory-qa -->"
UI_MARKER = "<!-- ui-e2e-media -->"
DEFAULT_REQUIRED = ("ui-e2e",)
STOPWORDS = {
    "add", "and", "the", "for", "with", "from", "into", "make", "when", "that", "this",
    "use", "using", "issue", "app", "update", "support", "allow", "new", "fix", "fixes",
}
EXIT = {"passed": 0, "failed": 1, "pending": 2}


def gh(*args: str) -> str:
    return factory_review.gh(*args)


def gh_json(*args: str):
    return json.loads(gh(*args))


def gh_checks(pr: int, repo: str) -> list[dict]:
    # `gh pr checks` exits non-zero when checks are pending or failing, but still prints JSON.
    res = subprocess.run(
        ["gh", "pr", "checks", str(pr), "--repo", repo, "--json", "name,state,bucket,link,workflow"],
        capture_output=True, text=True,
    )
    text = res.stdout.strip()
    if not text:
        if res.returncode == 0:
            return []
        raise RuntimeError((res.stderr or text).strip() or "gh pr checks failed")
    try:
        return json.loads(text)
    except ValueError:
        if res.returncode != 0:
            raise RuntimeError((res.stderr or text).strip())
        raise


def parse_issue_ref(pr_body: str) -> int | None:
    match = re.search(r"(?i)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?)\s*:?\s*#(\d+)", pr_body or "")
    return int(match.group(1)) if match else None


def parse_acceptance_criteria(body: str) -> list[dict]:
    criteria = []
    in_section = False
    for line in (body or "").splitlines():
        if re.match(r"(?i)^#{2,3}\s+acceptance criteria\s*$", line.strip()):
            in_section = True
            continue
        if in_section and re.match(r"^#{2,3}\s+", line):
            break
        if in_section:
            item = re.match(r"^\s*[-*]\s*\[([ xX])\]\s*(.+?)\s*$", line)
            if item:
                criteria.append({"checked": item.group(1).lower() == "x", "text": item.group(2)})
    return criteria


def extract_ui_comment(comments: list[dict]) -> dict | None:
    matches = [c for c in comments if UI_MARKER in (c.get("body") or "")]
    if not matches:
        return None
    return max(matches, key=lambda c: int(c["id"]) if str(c.get("id", "")).isdigit() else 0)


def parse_ui_media(comment: dict | None) -> dict:
    if not comment:
        return {"comment_url": None, "run_url": None, "run_id": None, "summary": None, "screenshots": []}
    body = comment.get("body") or ""
    run = re.search(r"\[Workflow run\]\((https://github\.com/[^)]+/actions/runs/(\d+))\)", body)
    summary = re.search(r"(?m)^##\s+UI e2e\s+—\s+(.+?)\s*$", body)
    screenshots = []
    for alt, url in re.findall(r"!\[([^\]]*)\]\((https://raw\.githubusercontent\.com/[^)\s]+)\)", body):
        path = url.split("?", 1)[0].lower()
        if path.endswith((".png", ".jpg", ".jpeg")):
            screenshots.append({"name": alt or path.rsplit("/", 1)[-1], "url": url})
    return {
        "comment_url": comment.get("url"),
        "run_url": run.group(1) if run else None,
        "run_id": int(run.group(2)) if run else None,
        "summary": summary.group(1).strip() if summary else None,
        "screenshots": screenshots,
    }


def title_tokens(title: str) -> set[str]:
    return {t for t in re.findall(r"[a-z0-9]{4,}", (title or "").lower()) if t not in STOPWORDS}


def relevant_screenshots(screenshots: list[dict], titles: list[str], limit: int = 12) -> list[dict]:
    for title in titles:
        tokens = title_tokens(title)
        if not tokens:
            continue
        matched = [s for s in screenshots if any(t in s["name"].lower() for t in tokens)]
        if matched:
            return matched[:limit]
    return []


def required_checks(repo: str, base: str) -> list[str]:
    try:
        res = gh_json(f"repos/{repo}/branches/{base}/protection/required_status_checks")
        contexts = res.get("contexts") or []
        if contexts:
            return contexts
    except Exception:
        pass
    return list(DEFAULT_REQUIRED)


def _bucket(checks: list[dict], name: str) -> str | None:
    entries = [c for c in checks if c.get("name") == name]
    if not entries:
        return None
    buckets = {str(c.get("bucket") or "").lower() for c in entries}
    if "pending" in buckets:
        return "pending"
    if "pass" in buckets and buckets <= {"pass"}:
        return "pass"
    return "fail"


def evaluate_qa(pr: dict, review: dict, checks: list[dict], ui_media: dict,
                required: list[str], issue: dict | None = None, repo: str = "",
                ui_run: dict | None = None) -> dict:
    gates = []
    blockers = []
    head = pr.get("headRefOid")

    def gate(name: str, status: str, detail: str, link: str | None = None):
        gates.append({"name": name, "status": status, "detail": detail, "link": link})
        if status == "fail":
            blockers.append(f"{name}: {detail}")
        elif status == "pending":
            blockers.append(f"{name}: {detail}")

    if pr.get("state") != "OPEN":
        gate("PR", "fail", f"PR is {str(pr.get('state', '')).lower()}")
    elif pr.get("isDraft"):
        gate("PR", "pending", "PR is still a draft; mark it ready for review")
    else:
        gate("PR", "pass", "open and ready")

    review_verdict = review.get("verdict")
    review_link = f"https://github.com/{repo}/actions/runs/{review['run']}" if review.get("run") and repo else None
    if review_verdict == "clean":
        gate("OpenCode review", "pass", "No findings", review_link)
    elif review_verdict == "pending":
        gate("OpenCode review", "pending", "review pending", review_link)
    else:
        gate("OpenCode review", "fail", f"review verdict: {review_verdict}", review_link)

    for name in required:
        bucket = _bucket(checks, name)
        entry = next((c for c in checks if c.get("name") == name), None)
        link = entry.get("link") if entry else None
        if bucket is None:
            gate(f"CI: {name}", "pending", "check not found for this PR")
        elif bucket == "pass":
            gate(f"CI: {name}", "pass", str(entry.get("state") or "SUCCESS").lower(), link)
        elif bucket == "pending":
            gate(f"CI: {name}", "pending", str(entry.get("state") or "pending").lower(), link)
        else:
            gate(f"CI: {name}", "fail", str(entry.get("state") or "failed").lower(), link)

    ui_fresh = bool(
        ui_media and ui_media.get("screenshots") and ui_run
        and ui_media.get("run_id") == ui_run.get("id")
        and ui_run.get("status") == "completed"
        and ui_run.get("conclusion") == "success"
    )
    if ui_fresh:
        gate("UI e2e screenshots", "pass", f"{len(ui_media['screenshots'])} screenshots", ui_media.get("comment_url"))
    else:
        publish = next((c for c in checks if c.get("name") == "publish"), None)
        bucket = str((publish or {}).get("bucket") or "").lower()
        if ui_run and ui_run.get("status") == "completed" and ui_run.get("conclusion") != "success":
            gate("UI e2e screenshots", "fail", f"UI e2e run concluded {ui_run.get('conclusion') or 'unknown'}")
        elif bucket == "fail":
            gate("UI e2e screenshots", "fail", "UI e2e media comment was not published")
        elif bucket == "pending" or (ui_run and ui_run.get("status") != "completed"):
            gate("UI e2e screenshots", "pending", "UI e2e media comment/screenshots for this head are still publishing")
        else:
            gate("UI e2e screenshots", "pending", "UI e2e media comment/screenshots for this head not found")

    mergeable = pr.get("mergeable")
    merge_state = pr.get("mergeStateStatus")
    if mergeable == "CONFLICTING" or merge_state == "DIRTY":
        gate("Mergeability", "fail", f"{mergeable or 'UNKNOWN'} ({merge_state or 'UNKNOWN'})")
    elif mergeable == "UNKNOWN":
        gate("Mergeability", "pending", "GitHub is still computing mergeability")
    elif merge_state in ("BLOCKED",):
        gate("Mergeability", "fail", f"{mergeable or 'UNKNOWN'} ({merge_state})")
    else:
        gate("Mergeability", "pass", f"{mergeable or 'UNKNOWN'} ({merge_state or 'UNKNOWN'})")

    statuses = [g["status"] for g in gates]
    verdict = "failed" if "fail" in statuses else ("pending" if "pending" in statuses else "passed")

    titles = [pr.get("title") or ""]
    if issue and issue.get("title"):
        titles.append(issue["title"])
    ui_out = ui_media if ui_fresh else {}
    screenshots = relevant_screenshots((ui_out or {}).get("screenshots", []), titles)
    criteria = parse_acceptance_criteria((issue or {}).get("body", "")) if issue else []
    return {
        "verdict": verdict,
        "head": head,
        "pr_url": pr.get("url"),
        "mergeable": mergeable,
        "mergeStateStatus": merge_state,
        "gates": gates,
        "blockers": blockers,
        "review": review,
        "ui_media": ui_out or {},
        "screenshots": screenshots,
        "issue": issue,
        "acceptance_criteria": criteria,
    }


def render_comment(report: dict, repo: str, pr: int, pr_url: str | None = None) -> str:
    icon = {"passed": "✅", "failed": "❌", "pending": "⏳"}
    verdict = report["verdict"]
    lines = [MARKER, "", f"## Factory QA — {icon.get(verdict, '')} {verdict.upper()}", ""]
    parts = [f"Head: `{report.get('head') or 'unknown'}`"]
    if pr_url:
        parts.append(f"PR: [#{pr}]({pr_url})")
    issue = report.get("issue")
    if issue:
        parts.append(f"Issue: [#{issue.get('number')}]({issue.get('url')})")
    if report.get("mergeable") or report.get("mergeStateStatus"):
        parts.append(f"Merge: `{report.get('mergeable') or '?'} / {report.get('mergeStateStatus') or '?'}`")
    parts.append(f"Updated: {datetime.datetime.now(datetime.timezone.utc).strftime('%Y-%m-%d %H:%M UTC')}")
    lines += [" · ".join(parts), "", "### Gates", "", "| Gate | Result | Evidence |", "| --- | --- | --- |"]
    for gate in report["gates"]:
        mark = {"pass": "✅ pass", "fail": "❌ fail", "pending": "⏳ pending"}.get(gate["status"], gate["status"])
        detail = str(gate["detail"]).replace("|", "\\|")
        evidence = f"[run]({gate['link']})" if gate.get("link") else ""
        lines.append(f"| {gate['name']} | {mark} | {detail} {evidence} |")

    ui = report.get("ui_media") or {}
    lines += ["", "### Screenshots", ""]
    full = []
    if ui.get("comment_url"):
        full.append(f"[UI e2e comment with inline screenshots]({ui['comment_url']})")
    if ui.get("run_url"):
        full.append(f"[workflow run]({ui['run_url']})")
    if ui.get("summary"):
        full.append(f"`{ui['summary']}`")
    if full:
        lines.append(" · ".join(full) + " · artifact `ui-e2e-media`")
    else:
        lines.append("No UI e2e media comment found for this head yet.")
    if report.get("screenshots"):
        lines += ["", "Matched to the PR title:", ""]
        lines += [f"- [{s['name']}]({s['url']})" for s in report["screenshots"]]
    elif ui.get("screenshots"):
        lines += ["", f"All {len(ui['screenshots'])} screenshots are in the UI e2e comment above."]

    lines += ["", "### Acceptance criteria", ""]
    if issue and report.get("acceptance_criteria"):
        lines.append(f"From [#{issue.get('number')}]({issue.get('url')}):")
        lines.append("")
        for item in report["acceptance_criteria"]:
            lines.append(f"- [{'x' if item['checked'] else ' '}] {item['text']}")
    elif issue:
        lines.append(f"No acceptance-criteria checkboxes found in [#{issue.get('number')}]({issue.get('url')}).")
    else:
        lines.append("No linked issue found (`Closes #N` missing from PR body); pass `--issue N`.")

    if report["blockers"]:
        lines += ["", "### Blockers / pending", ""]
        lines += [f"- {b}" for b in report["blockers"]]

    lines += [
        "",
        "---",
        "Human merge decision remains: ask the human for explicit merge approval, showing the "
        "acceptance criteria above, direct links to the screenshots/videos that demonstrate the "
        "feature is ready, and any manual-only flows for double-checking. On approval, verify and "
        "tick every criterion on the issue and in this PR report comment, merge with a merge "
        "commit, move the issue to Done, and suggest the next tickets. Do not release or tag "
        "unless separately commanded. "
        "Re-running `scripts/factory_qa.py` replaces this report for the current head.",
    ]
    return "\n".join(lines) + "\n"


def collect(repo: str, pr: int, issue_override: int | None = None) -> dict:
    pr_obj = gh_json(
        "pr", "view", str(pr), "--repo", repo, "--json",
        "number,title,body,state,isDraft,headRefOid,mergeable,mergeStateStatus,baseRefName,url,comments",
    )
    review = factory_review.current_pr_state(repo, pr)
    checks = gh_checks(pr, repo)
    ui_comment = extract_ui_comment(pr_obj.get("comments", []))
    ui_media = parse_ui_media(ui_comment)
    issue_num = issue_override or parse_issue_ref(pr_obj.get("body") or "")
    issue = None
    if issue_num:
        issue = gh_json("issue", "view", str(issue_num), "--repo", repo, "--json", "number,title,body,url,state")
    head = pr_obj.get("headRefOid")
    runs = factory_review.api_json(f"repos/{repo}/actions/runs?head_sha={head}&per_page=100").get("workflow_runs", [])
    ui_runs = [r for r in runs if r.get("path") == ".github/workflows/ui-e2e.yml" and r.get("head_sha") == head]
    ui_run = max(ui_runs, key=lambda r: (r.get("created_at") or "", r.get("id") or 0)) if ui_runs else None
    required = required_checks(repo, pr_obj.get("baseRefName") or "master")
    report = evaluate_qa(pr_obj, review, checks, ui_media, required, issue, repo, ui_run)
    report["required_checks"] = required
    return report


def post_or_update(repo: str, pr: int, body: str) -> str:
    login = gh("api", "user", "-q", ".login").strip()
    comments = gh_json("pr", "view", str(pr), "--repo", repo, "--json", "comments")["comments"]
    existing = None
    for c in comments:
        if MARKER in (c.get("body") or "") and (c.get("author") or {}).get("login") == login:
            existing = c
    payload = json.dumps({"body": body})
    if existing:
        res = subprocess.run(
            ["gh", "api", "--method", "PATCH", f"repos/{repo}/issues/comments/{existing['id']}", "--input", "-"],
            input=payload, capture_output=True, text=True,
        )
    else:
        res = subprocess.run(
            ["gh", "api", "--method", "POST", f"repos/{repo}/issues/{pr}/comments", "--input", "-"],
            input=payload, capture_output=True, text=True,
        )
    if res.returncode != 0:
        raise RuntimeError((res.stderr or res.stdout).strip() or "failed to post QA comment")
    return json.loads(res.stdout).get("html_url", "")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("pr", type=int, help="pull request number")
    parser.add_argument("--repo", default=None, help="owner/repo (default: current gh repository)")
    parser.add_argument("--issue", type=int, default=None, help="issue number (default: parse Closes/Fixes #N from PR body)")
    parser.add_argument("--no-post", action="store_true", help="print the report only; do not create/update the PR comment")
    parser.add_argument("--json", action="store_true", help="print JSON instead of the Markdown report")
    args = parser.parse_args()

    try:
        repo = args.repo or gh("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner").strip()
        report = collect(repo, args.pr, args.issue)
        body = render_comment(report, repo, args.pr, report.get("pr_url"))
        url = None
        if not args.no_post:
            url = post_or_update(repo, args.pr, body)
        if args.json:
            out = dict(report)
            out["comment_url"] = url
            print(json.dumps(out, indent=2))
        else:
            print(body if args.no_post else (f"{body}\nPosted: {url}"))
    except Exception as exc:
        print(str(exc), file=sys.stderr)
        return 3
    return EXIT.get(report["verdict"], 3)


if __name__ == "__main__":
    raise SystemExit(main())
