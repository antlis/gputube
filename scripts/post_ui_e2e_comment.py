#!/usr/bin/env python3
"""Publish UI e2e results and media to the pull request as a sticky comment.

Reads E2E_OUT_DIR/results.json plus the screenshot/video files produced by
tests/ui_x11.py. Media is uploaded to a per-PR orphan branch
(`ui-e2e-media-pr-<number>`) through the GitHub Git Data API so images render
inline in the PR comment via raw.githubusercontent.com; no other PR's media is
touched. When the token has no write access (e.g. a fork PR), it logs a
warning and exits 0 so the e2e job result is not masked.
"""
import base64
import json
import os
from pathlib import Path
import sys
import urllib.error
import urllib.parse
import urllib.request

MARKER = "<!-- ui-e2e-media -->"


def env(name, default=None):
    return os.getenv(name, default)


def api(method, path, body=None):
    token = env("GITHUB_TOKEN")
    url = f"https://api.github.com{path}"
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, method=method, headers={
        "Authorization": f"Bearer {token}",
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "gputube-ui-e2e",
        "Content-Type": "application/json",
    })
    try:
        with urllib.request.urlopen(req, timeout=30) as res:
            raw = res.read()
            return res.status, json.loads(raw) if raw else {}
    except urllib.error.HTTPError as e:
        raw = e.read().decode(errors="replace")
        return e.code, raw


def upload_media(repo, pr, run_id, run_attempt, files):
    """Create an orphan commit with the current media on a per-PR branch."""
    branch = f"ui-e2e-media-pr-{pr}"
    prefix = f"run-{run_id}-{run_attempt}"
    tree = []
    for path in files:
        content = base64.b64encode(path.read_bytes()).decode()
        status, res = api("POST", f"/repos/{repo}/git/blobs", {"content": content, "encoding": "base64"})
        if status not in (200, 201):
            raise RuntimeError(f"blob upload {path.name} failed: HTTP {status} {res}")
        tree.append({
            "path": f"{prefix}/{path.name}",
            "mode": "100644",
            "type": "blob",
            "sha": res["sha"],
        })
    status, res = api("POST", f"/repos/{repo}/git/trees", {"tree": tree})
    if status not in (200, 201):
        raise RuntimeError(f"tree creation failed: HTTP {status} {res}")
    tree_sha = res["sha"]
    status, res = api("POST", f"/repos/{repo}/git/commits", {
        "message": f"UI e2e media for PR #{pr} (run {run_id})",
        "tree": tree_sha,
        "parents": [],
    })
    if status not in (200, 201):
        raise RuntimeError(f"commit creation failed: HTTP {status} {res}")
    commit_sha = res["sha"]
    status, _ = api("GET", f"/repos/{repo}/git/ref/heads/{branch}")
    if status == 200:
        status, res = api("PATCH", f"/repos/{repo}/git/refs/heads/{branch}", {"sha": commit_sha, "force": True})
    else:
        status, res = api("POST", f"/repos/{repo}/git/refs", {"ref": f"refs/heads/{branch}", "sha": commit_sha})
    if status not in (200, 201):
        raise RuntimeError(f"branch update failed: HTTP {status} {res}")
    raw_base = f"https://raw.githubusercontent.com/{repo}/{branch}/{prefix}/"
    return {path.name: raw_base + urllib.parse.quote(path.name) for path in files}, branch


def contained_file(out_dir, name):
    """Return a regular file directly inside out_dir, or None for escapes/symlinks."""
    if not isinstance(name, str) or not name or name in (".", ".."):
        return None
    if "/" in name or "\\" in name or "\0" in name:
        return None
    candidate = out_dir / name
    if candidate.is_symlink() or not candidate.is_file():
        return None
    path = candidate.resolve()
    return path if path.parent == out_dir else None


def read_results(path):
    if path.is_symlink():
        print("[ui-e2e] results path is a symlink; ignoring")
        return None
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError) as e:
        print(f"[ui-e2e] results not readable: {e}")
        return None


def case_media_names(case):
    names = list(case.get("screenshots") or [])
    names += [case[key] for key in ("video_preview", "video") if case.get(key)]
    return names


def build_comment(results, media_urls, failures_note, run_url):
    lines = [MARKER, ""]
    if results is None:
        lines += [
            "## UI e2e — failed before writing results",
            "",
            f"[Workflow run]({run_url}) · media artifact: `ui-e2e-media`",
            "",
            failures_note or "The UI test runner exited before producing `results.json`.",
        ]
        return "\n".join(lines)
    passed, failed = results.get("passed", 0), results.get("failed", 0)
    lines += [
        f"## UI e2e — {passed} passed, {failed} failed",
        "",
        f"[Workflow run]({run_url}) · media artifact: `ui-e2e-media`",
        "",
        "Isolated Xvfb + i3 run: local History/Up next fixtures, both themes in Compact and "
        "Comfortable densities, semantic row states, thumbnail-only watched dimming, duration "
        "overlays, focusable More/menu navigation, focus restoration, History Undo, Clear filter "
        "recovery, Play-all Keep/Replace/Cancel prompts, narrow tab overflow, direct search "
        "filters, restore rails, reversible Cinematic focus/scroll layout, and inline "
        "screen-recording previews with full mp4 downloads for the density cases.",
        "",
    ]
    if failures_note:
        lines += [failures_note, ""]
    for case in results.get("cases", []):
        icon = "✅" if case.get("status") == "passed" else "❌"
        secs = round(case.get("duration_ms", 0) / 1000, 1)
        lines.append(f"### {icon} {case.get('title', case.get('name', 'UI e2e'))} ({secs}s)")
        if case.get("error"):
            lines.append(f"`{case['error']}`")
        video = case.get("video")
        preview = case.get("video_preview")
        if preview and preview in media_urls:
            lines += ["", f"![Screen recording preview]({media_urls[preview]})", ""]
        if video and video in media_urls:
            if preview and preview in media_urls:
                lines.append(f"[▶ Full screen recording ({video})]({media_urls[video]})")
            else:
                lines.append(f"[▶ Screen recording ({video})]({media_urls[video]})")
        shots = case.get("screenshots") or []
        if shots:
            failed_case = case.get("status") != "passed"
            if not failed_case:
                lines += ["", "<details>", "<summary>Screenshots</summary>", ""]
            for shot in shots:
                if shot in media_urls:
                    lines.append(f"![{shot}]({media_urls[shot]})")
                else:
                    lines.append(f"- `{shot}` (see `ui-e2e-media` artifact)")
                lines.append("")
            if not failed_case:
                lines += ["</details>", ""]
        lines.append("")
    if not media_urls:
        lines.append("_Inline media is unavailable for this run (media branch upload failed or token is read-only). "
                     "Download screenshots and recordings from the `ui-e2e-media` workflow artifact._")
    return "\n".join(lines)


def post_or_update_comment(repo, pr, body):
    status, res = api("GET", f"/repos/{repo}/issues/{pr}/comments?per_page=100")
    if status != 200:
        raise RuntimeError(f"comments lookup failed: HTTP {status} {res}")
    existing = next((c for c in res if MARKER in (c.get("body") or "")), None)
    if existing:
        status, res = api("PATCH", f"/repos/{repo}/issues/comments/{existing['id']}", {"body": body})
        if status != 200:
            print(f"[ui-e2e] comment update failed: HTTP {status} {res}", file=sys.stderr)
            return
    else:
        status, res = api("POST", f"/repos/{repo}/issues/{pr}/comments", {"body": body})
        if status != 201:
            print(f"[ui-e2e] comment create failed: HTTP {status} {res}", file=sys.stderr)
            return
    print(f"[ui-e2e] posted https://github.com/{repo}/pull/{pr}#issuecomment-{res['id']}")


def main():
    token = env("GITHUB_TOKEN")
    repo = env("GITHUB_REPOSITORY")
    pr = env("PR_NUMBER")
    if not pr:
        event_path = env("GITHUB_EVENT_PATH")
        if event_path and Path(event_path).exists():
            event = json.loads(Path(event_path).read_text())
            pr = str((event.get("pull_request") or {}).get("number") or "")
    if not token or not repo or not pr:
        print("[ui-e2e] no PR/token context; skipping comment")
        return 0
    head_repo = env("GITHUB_HEAD_REPO", "")
    if head_repo and head_repo != repo:
        print(f"[ui-e2e] fork PR from {head_repo}; skipping write comment")
        return 0
    out_dir = Path(env("E2E_OUT_DIR", "e2e-artifacts/ui")).resolve()
    results_candidate = Path(env("E2E_RESULTS", str(out_dir / "results.json")))
    results_path = results_candidate.resolve()
    results = read_results(results_path) if results_path.parent == out_dir and not results_candidate.is_symlink() else None
    run_id = env("GITHUB_RUN_ID", "local")
    run_attempt = env("GITHUB_RUN_ATTEMPT", "1")
    run_url = f"{env('GITHUB_SERVER_URL', 'https://github.com')}/{repo}/actions/runs/{run_id}"
    media = []
    if out_dir.exists():
        for case in (results or {}).get("cases", []):
            if not isinstance(case, dict):
                continue
            for name in case_media_names(case):
                path = contained_file(out_dir, name)
                if path is not None and path not in media:
                    media.append(path)
    media_urls = {}
    failures_note = ""
    if media:
        try:
            media_urls, _ = upload_media(repo, pr, run_id, run_attempt, media)
        except Exception as e:
            failures_note = f"_Media upload failed: {e}_"
            print(f"[ui-e2e] {failures_note}")
    body = build_comment(results, media_urls, failures_note, run_url)
    try:
        post_or_update_comment(repo, pr, body)
    except Exception as e:
        print(f"[ui-e2e] comment failed: {e}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
