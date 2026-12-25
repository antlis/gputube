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
MAX_MEDIA_BYTES = 12 * 1024 * 1024
MAX_RESULTS_BYTES = 1024 * 1024
MAX_MEDIA_FILES = 200
MAX_TOTAL_MEDIA_BYTES = 32 * 1024 * 1024
MAX_API_ERROR_BYTES = 64 * 1024
MAX_COMMENT_CHARS = 60_000
TRUNCATION_NOTE = "\n\n_(Comment truncated; see the workflow artifact for the full report.)_"
BOT_LOGIN = "github-actions[bot]"


def md_text(value, limit=200):
    """One-line artifact text with Markdown/HTML syntax escaped for a comment."""
    flat = " ".join(str(value).split())[:limit]
    flat = "".join(c for c in flat if c.isprintable())
    return "".join("\\" + c if c in "\\`*_{}[]()<>#!|" else c for c in flat)


def code_text(value, limit=500):
    """One-line artifact text safe inside an inline code span."""
    flat = " ".join(str(value).split())[:limit].replace("`", "'")
    return "".join(c for c in flat if c.isprintable())


def cap_comment(body):
    if len(body) <= MAX_COMMENT_CHARS:
        return body
    keep = MAX_COMMENT_CHARS - len(TRUNCATION_NOTE)
    return body[:keep].rstrip() + TRUNCATION_NOTE


def as_int(value):
    try:
        return int(value)
    except (TypeError, ValueError):
        return 0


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
        raw = e.read(MAX_API_ERROR_BYTES + 1)
        text = raw[:MAX_API_ERROR_BYTES].decode(errors="replace")
        if len(raw) > MAX_API_ERROR_BYTES:
            text += "…"
        return e.code, text


def media_kind(name, head):
    """Media type from an allowed extension and matching magic bytes, or None."""
    suffix = Path(name).suffix.lower()
    if suffix == ".png" and head.startswith(b"\x89PNG\r\n\x1a\n"):
        return "png"
    if suffix in (".jpg", ".jpeg") and head.startswith(b"\xff\xd8\xff"):
        return "jpeg"
    if suffix == ".gif" and head.startswith((b"GIF87a", b"GIF89a")):
        return "gif"
    if suffix == ".webp" and len(head) >= 12 and head[:4] == b"RIFF" and head[8:12] == b"WEBP":
        return "webp"
    if suffix == ".mp4" and len(head) >= 12 and head[4:8] == b"ftyp":
        return "mp4"
    if suffix == ".webm" and head.startswith(b"\x1a\x45\xdf\xa3"):
        return "webm"
    return None


def media_kind_path(path):
    try:
        with path.open("rb") as f:
            head = f.read(16)
    except OSError:
        return None
    return media_kind(path.name, head)


def collect_media(out_dir, results):
    """Validated media files referenced by results, bounded in count and total bytes."""
    media = []
    total = 0
    if not out_dir.exists() or not isinstance(results, dict):
        return media
    cases = results.get("cases", [])
    if not isinstance(cases, list):
        return media
    for case in cases:
        if not isinstance(case, dict):
            continue
        for name in case_media_names(case):
            if len(media) >= MAX_MEDIA_FILES:
                print(f"[ui-e2e] media limit reached ({MAX_MEDIA_FILES} files)")
                return media
            path = contained_file(out_dir, name)
            if path is None or path in media:
                continue
            if media_kind_path(path) is None:
                print(f"[ui-e2e] skipping non-media file {name}")
                continue
            try:
                size = path.stat().st_size
            except OSError:
                continue
            if size > MAX_MEDIA_BYTES:
                print(f"[ui-e2e] skipping oversized media {name} ({size} bytes)")
                continue
            if total + size > MAX_TOTAL_MEDIA_BYTES:
                print(f"[ui-e2e] total media limit reached ({MAX_TOTAL_MEDIA_BYTES} bytes)")
                return media
            media.append(path)
            total += size
    return media


def upload_media(repo, pr, run_id, run_attempt, files):
    """Create an orphan commit with the current media on a per-PR branch."""
    branch = f"ui-e2e-media-pr-{pr}"
    prefix = f"run-{run_id}-{run_attempt}"
    prepared = []
    total = 0
    for path in files:
        try:
            raw = path.read_bytes()
        except OSError as e:
            raise RuntimeError(f"media read {path.name} failed: {e}") from e
        if len(raw) > MAX_MEDIA_BYTES or media_kind(path.name, raw[:16]) is None:
            raise RuntimeError(f"invalid media file {path.name}")
        total += len(raw)
        if total > MAX_TOTAL_MEDIA_BYTES:
            raise RuntimeError(f"media total exceeds {MAX_TOTAL_MEDIA_BYTES} bytes")
        prepared.append((path, raw))
    tree = []
    for path, raw in prepared:
        content = base64.b64encode(raw).decode()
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
    status, res = api("GET", f"/repos/{repo}/git/ref/heads/{branch}")
    previous = res.get("object", {}).get("sha") if status == 200 and isinstance(res, dict) else None
    if status == 200:
        status, res = api("PATCH", f"/repos/{repo}/git/refs/heads/{branch}", {"sha": commit_sha, "force": True})
    else:
        status, res = api("POST", f"/repos/{repo}/git/refs", {"ref": f"refs/heads/{branch}", "sha": commit_sha})
    if status not in (200, 201):
        raise RuntimeError(f"branch update failed: HTTP {status} {res}")
    raw_base = f"https://raw.githubusercontent.com/{repo}/{commit_sha}/{prefix}/"
    return {path.name: raw_base + urllib.parse.quote(path.name) for path, _ in prepared}, branch, previous


def contained_file(out_dir, name):
    """Return a regular file directly inside out_dir, or None for escapes/symlinks."""
    if not isinstance(name, str) or not name or name in (".", ".."):
        return None
    if "/" in name or "\\" in name or any(ord(c) < 32 or ord(c) == 127 for c in name):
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
        with path.open("rb") as f:
            raw = f.read(MAX_RESULTS_BYTES + 1)
        if len(raw) > MAX_RESULTS_BYTES:
            print(f"[ui-e2e] results too large; ignoring (limit {MAX_RESULTS_BYTES} bytes)")
            return None
        return json.loads(raw.decode("utf-8"))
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
        return cap_comment("\n".join(lines))
    if not isinstance(results, dict):
        results = {}
    passed, failed = as_int(results.get("passed")), as_int(results.get("failed"))
    lines += [
        f"## UI e2e — {passed} passed, {failed} failed",
        "",
        f"[Workflow run]({run_url}) · media artifact: `ui-e2e-media`",
        "",
        "Isolated Xvfb + i3 run: local History/Up next fixtures, both themes in Compact and "
        "Comfortable densities, semantic row states, thumbnail-only watched dimming, duration "
        "overlays, focusable More/menu navigation, focus restoration, History Undo, Clear filter "
        "recovery, Play-all Keep/Replace/Cancel prompts, narrow tab overflow, direct search "
        "filters, restore rails, reversible Cinematic focus/scroll layout, Settings subpages with "
        "cross-page search and Reduce motion, Quick jump's own Settings page, Ctrl+K quick jump across tabs, Settings pages and exact setting rows, channels, configurable categories, scoped queries, aliases, recent ordering and pasted-link routing including playlist saves, with current-video copy/queue actions, "
        "a 1004-row History list, toast copy/dismiss, pre-playback right-click menus, horizontal "
        "and vertical workspace tabs with modifier-click opening, switching, closing, reopening "
        "and the all-tabs popover, a batch download queue with thumbnails/progress/cancel/retry "
        "and a completed manager at narrow width, LOCAL badges in History, nested comment threads "
        "with sort, Load more comments/replies, creator markers, like/dislike reactions, comment "
        "and reply posting, the cookie-login requirement note when writes are unavailable, and "
        "inline screen-recording previews with "
        "full mp4 downloads for the density cases.",
        "",
    ]
    if failures_note:
        lines += [failures_note, ""]
    cases = results.get("cases", [])
    if not isinstance(cases, list):
        cases = []
    for case in cases:
        if not isinstance(case, dict):
            continue
        icon = "✅" if case.get("status") == "passed" else "❌"
        try:
            secs = round(float(case.get("duration_ms", 0)) / 1000, 1)
        except (TypeError, ValueError):
            secs = 0.0
        title = md_text(case.get("title", case.get("name", "UI e2e")))
        lines.append(f"### {icon} {title} ({secs}s)")
        if case.get("error"):
            lines.append(f"`{code_text(case['error'])}`")
        video = case.get("video")
        preview = case.get("video_preview")
        if isinstance(preview, str) and preview in media_urls:
            lines += ["", f"![Screen recording preview]({media_urls[preview]})", ""]
        if isinstance(video, str) and video in media_urls:
            label = md_text(video, 120)
            if isinstance(preview, str) and preview in media_urls:
                lines.append(f"[▶ Full screen recording ({label})]({media_urls[video]})")
            else:
                lines.append(f"[▶ Screen recording ({label})]({media_urls[video]})")
        shots = case.get("screenshots") or []
        if not isinstance(shots, list):
            shots = []
        if shots:
            failed_case = case.get("status") != "passed"
            if not failed_case:
                lines += ["", "<details>", "<summary>Screenshots</summary>", ""]
            for shot in shots:
                if isinstance(shot, str) and shot in media_urls:
                    lines.append(f"![{md_text(shot, 120)}]({media_urls[shot]})")
                else:
                    lines.append(f"- `{code_text(shot, 120)}` (see `ui-e2e-media` artifact)")
                lines.append("")
            if not failed_case:
                lines += ["</details>", ""]
        lines.append("")
    if not media_urls:
        lines.append("_Inline media is unavailable for this run (media branch upload failed or token is read-only). "
                     "Download screenshots and recordings from the `ui-e2e-media` workflow artifact._")
    return cap_comment("\n".join(lines))


def is_sticky_comment(comment, login=BOT_LOGIN):
    return ((comment.get("user") or {}).get("login") == login
            and MARKER in (comment.get("body") or ""))


def find_sticky_comment(repo, pr, login=BOT_LOGIN):
    for page in range(1, 51):
        status, res = api("GET", f"/repos/{repo}/issues/{pr}/comments?per_page=100&page={page}")
        if status != 200:
            raise RuntimeError(f"comments lookup failed: HTTP {status} {res}")
        if not isinstance(res, list):
            raise RuntimeError(f"comments lookup returned {type(res).__name__}")
        existing = next((c for c in res if is_sticky_comment(c, login)), None)
        if existing or len(res) < 100:
            return existing
    return None


def post_or_update_comment(repo, pr, body, login=BOT_LOGIN):
    existing = find_sticky_comment(repo, pr, login)
    if existing:
        status, res = api("PATCH", f"/repos/{repo}/issues/comments/{existing['id']}", {"body": body})
        if status != 200:
            print(f"[ui-e2e] comment update failed: HTTP {status} {res}", file=sys.stderr)
            return False
    else:
        status, res = api("POST", f"/repos/{repo}/issues/{pr}/comments", {"body": body})
        if status != 201:
            print(f"[ui-e2e] comment create failed: HTTP {status} {res}", file=sys.stderr)
            return False
    print(f"[ui-e2e] posted https://github.com/{repo}/pull/{pr}#issuecomment-{res['id']}")
    return True


def auth_login():
    override = env("E2E_BOT_LOGIN")
    if override:
        return override
    status, res = api("GET", "/user")
    if status == 200 and isinstance(res, dict) and isinstance(res.get("login"), str) and res["login"]:
        return res["login"]
    return BOT_LOGIN


def restore_media_branch(repo, branch, previous):
    try:
        if previous:
            status, res = api("PATCH", f"/repos/{repo}/git/refs/heads/{branch}", {"sha": previous, "force": True})
        else:
            status, _ = api("DELETE", f"/repos/{repo}/git/refs/heads/{branch}")
        if status not in (200, 204):
            print(f"[ui-e2e] media branch rollback failed: HTTP {status}", file=sys.stderr)
    except Exception as e:
        print(f"[ui-e2e] media branch rollback error: {code_text(e, 300)}", file=sys.stderr)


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
    if not pr.isdigit():
        print(f"[ui-e2e] invalid PR number {pr!r}; skipping comment")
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
    media = collect_media(out_dir, results)
    media_urls = {}
    failures_note = ""
    branch = None
    previous_ref = None
    if media:
        try:
            media_urls, branch, previous_ref = upload_media(repo, pr, run_id, run_attempt, media)
        except Exception as e:
            msg = code_text(e, 300)
            failures_note = f"_Media upload failed: `{msg}`_"
            print(f"[ui-e2e] {failures_note}")
    posted = False
    try:
        body = build_comment(results, media_urls, failures_note, run_url)
        posted = post_or_update_comment(repo, pr, body, auth_login())
    except Exception as e:
        print(f"[ui-e2e] comment failed: {code_text(e, 300)}")
    if media_urls and not posted and branch:
        restore_media_branch(repo, branch, previous_ref)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
