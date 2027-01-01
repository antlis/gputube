"""UI end-to-end checks on an isolated X11 display (Xvfb + i3).

Seeds local History and Up next data, renders both themes in Compact and
Comfortable densities, and verifies the design foundations in real pixels:

- semantic state colors (selected, playing, hover, focus) match the palette;
- watched rows dim only their thumbnail, keeping title and progress legible;
- playing rows carry an accent bar and speaker marker;
- duration sits on thumbnails and each row has a visible focusable More button;
- Comfortable rows are 84px and titles can use two lines;
- Tab reaches More, Enter opens the contextual menu inside it, and a mouse press on More does not play the row;
- closing a menu restores the Tab focus ring to its opener;
- Remove from history offers Undo, and Ctrl+Z restores the exact row;
- a filtered-empty list offers Clear filter and recovers the list;
- Play all prompts Keep/Replace when Up next is non-empty, and Esc cancels;
- Tab focus draws a distinct focus ring and Escape clears it;
- narrow headers keep hidden tabs in a focusable overflow chooser, direct search
  filters apply and reset without cycling, and collapsed panes leave restore rails;
- Cinematic mode folds the queue, restores split, focus and scroll on exit, and
  never changes the saved layout;
- Settings subpages isolate sections, search crosses pages, notes explain restart
  behavior, and Reduce motion persists; a 1000-entry History scrolls to the end;
  Ctrl+K opens the quick-jump palette: arrows move the selection, Enter and a row
  click open tabs, Settings pages, exact Settings rows and channels, Esc and Ctrl+K
  close it; scopes (`@`, `:`, etc.), aliases and recent-first ordering work; Settings
  hide quick-jump categories, and pasted YouTube links route from the top;
- current-video actions include Copy link and Copy link at current time, copy
  their real URLs to the clipboard, and Up next toggles are reflected in its store;
- notice toasts copy and dismiss, and right-clicking the player surface opens its menu before playback;
- workspace tabs: Ctrl-click opens a video in a new tab, the top strip appears with multiple tabs,
  Ctrl+Tab restores pages/videos, the all-tabs popover and mouse close/reopen work, and an
  auto-hiding left rail expands on hover;
- side-picker layout: on a wide window Save to playlist replaces the menu column on either
  side, keeps the player column's width and position fixed, and restores the menu after
  Escape; animations are enabled for this case and the layout still settles correctly;
- comments: Creator badges, verified/creator-heart markers and sort controls render, like/dislike
  reactions and top-level/reply posting write the expected InnerTube actions/params, Load more
  comments appends a page, View replies expands and hides nested replies, Load more replies
  appends the next reply page, and switching sort replaces the thread list; without cookie login
  the composer is hidden and the browser-cookie requirement note is shown;
- downloads: a local playlist's Download all queues a batch with a progress bar, batch summary
  and queue limit, the Downloads tab lists active/queued jobs, and completed files move to the
  library below; the layout also works at the narrow test width.

Run with the project's Nix environment (or an equivalent system setup):

    source .nix-env && python3 tests/ui_x11.py

Set E2E_MEDIA=on to also record an mp4 and inline GIF preview per density with
ffmpeg; screenshots and results.json are always written to E2E_OUT_DIR
(default e2e-artifacts/ui).
"""
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import tempfile
import threading
import time

APP = Path(os.getenv("TEST_APP", "target/debug/gputube")).resolve()
OUT = Path(os.getenv("E2E_OUT_DIR", "e2e-artifacts/ui")).resolve()
MEDIA = os.getenv("E2E_MEDIA") == "on"
SCREEN = (1280, 900)
ROW_H = 64
COMFORTABLE_ROW_H = 84

# Mirrors src/ui/theme.rs; tests assert the painted pixels, not just constants.
THEMES = {
    "dark": dict(
        BG=(15, 14, 12), PANEL=(23, 22, 20), SELECTED=(43, 40, 36), PLAYING=(36, 28, 24),
        HOVER=(32, 31, 28), BORDER=(44, 42, 38), TEXT=(238, 236, 232), MUTED=(161, 157, 150),
        ACCENT_TEXT=(255, 136, 110), FOCUS=(168, 219, 255), ACCENT=(200, 65, 47),
    ),
    "light": dict(
        BG=(248, 246, 242), PANEL=(240, 237, 232), SELECTED=(221, 216, 206), PLAYING=(243, 231, 225),
        HOVER=(230, 226, 218), BORDER=(214, 209, 200), TEXT=(31, 29, 26), MUTED=(87, 79, 71),
        ACCENT_TEXT=(152, 46, 31), FOCUS=(0, 21, 41), ACCENT=(178, 58, 42),
    ),
}


# Mirrors the Settings → Appearance accent presets (dark/light fill colors).
ACCENT_PRESETS = {
    "red": {"dark": (200, 65, 47), "light": (178, 58, 42)},
    "pink": {"dark": (208, 25, 138), "light": (194, 24, 126)},
    "purple": {"dark": (142, 68, 173), "light": (144, 49, 200)},
    "blue": {"dark": (57, 73, 171), "light": (74, 91, 208)},
    "teal": {"dark": (0, 121, 107), "light": (0, 122, 110)},
    "green": {"dark": (46, 125, 50), "light": (46, 125, 50)},
    "amber": {"dark": (161, 92, 0), "light": (161, 92, 0)},
}


def wait(check, timeout=10.0, interval=0.05):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(interval)
    raise TimeoutError("timed out waiting for UI state")


def stop(proc):
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=4)
    except sp.TimeoutExpired:
        proc.kill()
        proc.wait()


def near(c, target, tol=0):
    return all(abs(c[i] - target[i]) <= tol for i in range(3))


def bbox(pixels, w, h, pred, x0, y0, x1, y1):
    """Bounding box and count of pixels matching pred in a region (client coords)."""
    xs, ys, count = [], [], 0
    for y in range(max(0, y0), min(h, y1)):
        row = y * w * 3
        for x in range(max(0, x0), min(w, x1)):
            i = row + x * 3
            if pred((pixels[i], pixels[i + 1], pixels[i + 2])):
                xs.append(x)
                ys.append(y)
                count += 1
    if not count:
        return None
    return min(xs), min(ys), max(xs), max(ys), count


def count_matching(pixels, w, h, pred, x0, y0, x1, y1):
    found = bbox(pixels, w, h, pred, x0, y0, x1, y1)
    return found[4] if found else 0


def write_comments_fixture(root):
    def comment(id, author, text, *, likes=0, age="1 hour ago", pinned=False, creator=False,
                creator_heart=False, verified=False, liked=False, disliked=False,
                reply_count=None, reply_token=None, replies=None, author_id=None, avatar=None,
                actions=None):
        return dict(id=id, author=author, text=text, likes=likes, age=age, pinned=pinned,
                    author_id=author_id, author_avatar=avatar, verified=verified,
                    creator=creator, creator_heart=creator_heart, liked=liked, disliked=disliked,
                    reply_count=reply_count, replies=replies or [], reply_token=reply_token,
                    actions=actions or {})
    top = [
        comment("comment-a", "Creator Alice", "Pinned creator comment with a link https://example.com and timestamp 1:23",
                likes=42, age="2 hours ago", pinned=True, creator=True, verified=True, liked=True,
                reply_count=2, reply_token="replies-a", author_id="UCcreator",
                actions=dict(like=["like-a"], unlike=["unlike-a"], dislike=["dislike-a"],
                             undislike=["undislike-a"], reply="reply-params-a",
                             likes_if_liked=43, likes_if_unliked=42)),
        comment("comment-b", "Regular Bob", "Second top-level comment", likes=3, age="1 day ago",
                creator_heart=True, author_id="UCbob"),
    ]
    more = [comment("comment-c", "Third Carol", "Loaded third top-level comment", likes=1, age="2 days ago",
                    creator=True, author_id="UCcarol")]
    sorts = [dict(label="Top", token="sort-top", selected=True),
             dict(label="Newest", token="sort-newest", selected=False)]
    newest_sorts = [dict(label="Top", token="sort-top", selected=False),
                    dict(label="Newest", token="sort-newest", selected=True)]
    replies_a = [comment("reply-a1", "@replyone", "First nested reply", likes=7, age="1 hour ago",
                         creator=True, author_id="UCreply1")]
    replies_a_more = [comment("reply-a2", "@replytwo", "@replyone thanks for the reply", likes=1, age="30 minutes ago",
                              creator=True, author_id="UCreply2")]
    (root / "comments-fixture.json").write_text(json.dumps({
        "pages": {
            "": dict(comments=top, next="comments-more", total="2 Comments", sorts=sorts, create_params="comment-create"),
            "comments-more": dict(comments=more, next=None, total="2 Comments", sorts=[]),
            "sort-top": dict(comments=top, next="comments-more", total="2 Comments", sorts=sorts, create_params="comment-create"),
            "sort-newest": dict(comments=[comment("comment-newest", "Newest Nora", "Newest top-level comment",
                                                     age="5 minutes ago", creator_heart=True, verified=True, author_id="UCnora")],
                                next=None, total="2 Comments", sorts=newest_sorts, create_params="comment-create"),
        },
        "replies": {
            "replies-a": dict(replies=replies_a, next="replies-a-more"),
            "replies-a-more": dict(replies=replies_a_more, next=None),
        },
    }))


def write_fixture(root, theme, compact=True, with_playlists=False, split=0.45, extra_history=0, reduce_motion=True, with_channels=False, with_live=False, tab_position="top", vertical_tabs="compact", with_comments=False, with_downloads=False, subscriptions=False, recommendations=False, watch_later_tab=False, startup_tab=None, history=True, column_layout="video_right"):
    cfg = root / "XDG_CONFIG_HOME/gputube"
    cfg.mkdir(parents=True)
    settings = dict(
        welcome_seen=True, local_only=True, subscriptions=subscriptions, playlists=with_playlists or with_downloads, history=True,
        compact_rows=compact, quick_jump_live=with_live,
        downloads_tab=with_downloads, recommendations=recommendations, prefetch=False, window_buttons=True,
        light_theme=theme == "light", vim=True, shorts=True, continue_height=128.0 if compact else 168.0,
        player=0.45, split=split, mpv_args="--ao=null --vo=null", video_controls=False,
        notifications=False, reduce_motion=reduce_motion,
        tab_position=tab_position, vertical_tabs=vertical_tabs, comments=with_comments,
        watch_later_tab=watch_later_tab,
    )
    if startup_tab:
        settings["startup_tab"] = startup_tab
    if column_layout is not None:
        settings["column_layout"] = column_layout
    (cfg / "settings.json").write_text(json.dumps(settings))
    data = root / "XDG_DATA_HOME/gputube"
    data.mkdir(parents=True)
    now = int(time.time())
    ids = [chr(ord("a") + n) * 11 for n in range(4)]

    def video(i, title, channel, duration, views):
        return dict(id=ids[i], title=title, channel=channel, duration=float(duration), views=views,
                    short=False, live=False)

    videos = [
        video(0, "Partial One — a very long title about UI states and readable video rows", "Channel A", 180, 12000),
        video(1, "Finished Two", "Channel B", 240, 50000),
        video(2, "Partial Three", "Channel C", 300, 800),
        video(3, "Finished Four", "Channel D", 90, 90000),
    ]
    history_items = [
        dict(video=videos[0], position=65.0, finished=False, watched_at=now - 100),
        dict(video=videos[1], position=240.0, finished=True, watched_at=now - 200),
        dict(video=videos[2], position=40.0, finished=False, watched_at=now - 300),
        dict(video=videos[3], position=90.0, finished=True, watched_at=now - 400),
    ]
    extras = []
    for n in range(extra_history):
        vid = dict(id=f"x{n:010d}", title=f"History scroll entry {n + 1}", channel="Channel X",
                   duration=120.0, views=1000 + n, short=False, live=False)
        extras.append(vid)
        history_items.append(dict(video=vid, position=30.0, finished=False, watched_at=now - 1000 - n))
    (data / "history.json").write_text(json.dumps({"items": history_items if history else []}))
    (data / "up_next.json").write_text(json.dumps([videos[3], videos[2], videos[0]]))
    if with_playlists or with_downloads:
        playlists = [{"id": "WL", "title": "Watch later", "videos": []}]
        if with_playlists:
            playlists.append({"id": "PLgputubetest1", "title": "Queue Test Playlist", "videos": [videos[1], videos[2]]})
        if with_downloads:
            playlists.append({"id": "PLdownloadtest1", "title": "Download Playlist", "videos": [videos[0], videos[1], videos[2]]})
        (data / "local_playlists.json").write_text(json.dumps({
            "playlists": playlists,
            "next_id": len(playlists) + 1,
        }))
    if with_channels:
        (data / "local_subscriptions.json").write_text(json.dumps([
            {"id": "UCtest0000000000000001", "title": "Channel A", "subscribers": 12000,
             "url": "https://www.youtube.com/channel/UCtest0000000000000001/videos"},
            {"id": "UCtest0000000000000002", "title": "Channel B", "subscribers": 50000,
             "url": "https://www.youtube.com/channel/UCtest0000000000000002/videos"},
        ]))

    thumbs = root / "XDG_CACHE_HOME/gputube/thumbs"
    thumbs.mkdir(parents=True)
    (thumbs / ".hq720").write_text("1")
    colors = ["0x33cc55", "0xcc3344", "0x3366cc", "0xcccc44"]
    for v, color in zip(videos, colors):
        sp.run([
            "ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"color=c={color}:s=320x180",
            "-frames:v", "1", str(thumbs / f"{v['id']}.jpg"),
        ], check=True)
    for n, vid in enumerate(extras):
        shutil.copyfile(thumbs / f"{videos[n % len(videos)]['id']}.jpg", thumbs / f"{vid['id']}.jpg")
    if with_comments:
        write_comments_fixture(root)


class Session:
    def __init__(self, root, theme, out_dir, compact=True, with_playlists=False, label=None,
                 split=0.45, extra_history=0, reduce_motion=True, with_channels=False, with_live=False,
                 tab_position="top", vertical_tabs="compact", with_comments=False, comments_cookie=True,
                 with_downloads=False, screen=SCREEN, slow_history=False, args=(), extra_env=None,
                 subscriptions=False, recommendations=False, watch_later_tab=False, startup_tab=None, offline=False,
                 signed_in=False, recs_fixture=None, recs_thumbs=None, history=True, posted=None,
                 column_layout="video_right"):
        self.root = root
        self.theme = theme
        self.compact = compact
        self.with_playlists = with_playlists
        self.split = split
        self.extra_history = extra_history
        self.reduce_motion = reduce_motion
        self.with_channels = with_channels
        self.with_live = with_live
        self.tab_position = tab_position
        self.vertical_tabs = vertical_tabs
        self.with_comments = with_comments
        self.comments_cookie = comments_cookie
        self.with_downloads = with_downloads
        self.subscriptions = subscriptions
        self.recommendations = recommendations
        self.watch_later_tab = watch_later_tab
        self.startup_tab = startup_tab
        self.offline = offline
        self.signed_in = signed_in
        self.recs_fixture = recs_fixture
        self.recs_thumbs = recs_thumbs
        self.history = history
        self.posted = posted
        self.column_layout = column_layout
        self.screen = screen
        self.slow_history = slow_history
        self.args = list(args)
        self.extra_env = dict(extra_env or {})
        self.history_path = root / "XDG_DATA_HOME/gputube/history.json"
        self.history_json = None
        self.label = label or f"{theme}-{'compact' if compact else 'comfortable'}"
        self.out_dir = out_dir
        self.stack = ExitStack()
        self.env = None
        self.geo = None
        self.proc = None
        self.sock = root / "XDG_RUNTIME_DIR/gputube.sock"
        self.recorder = None
        self.video = None
        self.video_preview = None
        self.lock = threading.Lock()
        self.record_stop = None
        self.record_thread = None
        self.record_frames = []
        self.record_dir = None
        self.record_error = None

    def __enter__(self):
        try:
            return self._enter()
        except BaseException:
            self.stack.close()
            raise

    def _enter(self):
        stack = self.stack
        root = self.root
        env = {k: v for k, v in os.environ.items()
               if not k.startswith("GPUTUBE_") or k in ("GPUTUBE_LIBMPV", "GPUTUBE_MPV_LOG")}
        for name in ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
                     "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
            (root / name).mkdir(mode=0o700)
            env[name] = str(root / name)
        write_fixture(root, self.theme, self.compact, self.with_playlists, self.split, self.extra_history,
                      self.reduce_motion, self.with_channels, self.with_live,
                      self.tab_position, self.vertical_tabs, self.with_comments, self.with_downloads,
                      self.subscriptions, self.recommendations, self.watch_later_tab, self.startup_tab,
                      self.history, self.column_layout)
        if self.posted is not None:
            (root / "XDG_DATA_HOME/gputube/posted.json").write_text(json.dumps(self.posted))
        if self.offline:
            bin_dir = root / "bin"
            bin_dir.mkdir(mode=0o700)
            fake = bin_dir / "yt-dlp"
            fake.write_text("#!/bin/sh\nexit 1\n")
            fake.chmod(0o755)
            env_path = env.get("PATH", "")
            self.extra_env.setdefault("PATH", f"{bin_dir}:{env_path}")
        if self.signed_in:
            (root / "XDG_CONFIG_HOME/gputube/auth.json").write_text(json.dumps({"type": "browser", "value": "firefox"}))
        if self.recs_fixture is not None:
            path = root / "recs-fixture.json"
            path.write_text(json.dumps(self.recs_fixture))
            self.extra_env.setdefault("GPUTUBE_RECS_FIXTURE", str(path))
        for vid, color in (self.recs_thumbs or ()):
            sp.run([
                "ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"color=c={color}:s=320x180",
                "-frames:v", "1", str(root / "XDG_CACHE_HOME/gputube/thumbs" / f"{vid}.jpg"),
            ], check=True)
        if self.slow_history:
            self.history_json = self.history_path.read_text()
            self.history_path.unlink()
            os.mkfifo(self.history_path)
        if self.with_comments:
            env["GPUTUBE_COMMENTS_FIXTURE"] = str(root / "comments-fixture.json")
            env["GPUTUBE_COMMENTS_WRITE_FIXTURE"] = str(root / "comments-writes.jsonl")
            if self.comments_cookie:
                env["GPUTUBE_COMMENTS_COOKIE_FIXTURE"] = "1"
        env.pop("WAYLAND_DISPLAY", None)
        if self.with_downloads:
            bin_dir = root / "bin"
            bin_dir.mkdir(mode=0o700)
            fake = bin_dir / "yt-dlp"
            fake.write_text("""#!/bin/sh
dir="."
url=""
audio=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    -P) dir="$2"; shift 2 ;;
    -f) case "$2" in bestaudio*) audio=1 ;; esac; shift 2 ;;
    -o|--print|--progress-template) shift 2 ;;
    -*) shift ;;
    *) url="$1"; shift ;;
  esac
done
id="${url##*v=}"
id="${id%%&*}"
mkdir -p "$dir"
echo 'PROGRESS  25.0% |1048576|4194304|NA|512.0KiB/s|00:06'
sleep 1.5
echo 'PROGRESS  65.0% |2726297|4194304|NA|1.0MiB/s|00:02'
sleep 1.5
echo 'PROGRESS 100.0% |4194304|4194304|NA|1.0MiB/s|00:00'
if [ "$audio" = 1 ]; then ext=m4a; else ext=mp4; fi
out="$dir/fixture-$id.$ext"
printf 'fixture' > "$out"
echo "FILE $out"
""")
            fake.chmod(0o755)
            env["PATH"] = f"{bin_dir}:{env.get('PATH', '')}"
        env.update(LIBGL_ALWAYS_SOFTWARE="1", DBUS_SESSION_BUS_ADDRESS="disabled:",
                   I3SOCK=str(root / "i3.sock"), GPUTUBE_TIMING="1")
        env.update(self.extra_env)
        icd = env.get("VK_ICD_FILENAMES")
        if not icd:
            candidates = [Path("/usr/share/vulkan/icd.d/lvp_icd.x86_64.json")]
            candidates += sorted(Path("/nix/store").glob("*-mesa-*/share/vulkan/icd.d/lvp_icd.x86_64.json"))
            for candidate in candidates:
                if candidate.exists():
                    env["VK_ICD_FILENAMES"] = str(candidate)
                    break
        self.env = env

        xvfb = sp.Popen(["Xvfb", "-displayfd", "1", "-screen", "0", f"{self.screen[0]}x{self.screen[1]}x24",
                        "-nolisten", "tcp"], stdout=sp.PIPE, stderr=sp.DEVNULL, text=True)
        stack.callback(stop, xvfb)
        display = xvfb.stdout.readline().strip()
        if not display.isdigit():
            raise RuntimeError("Xvfb failed to start")
        env["DISPLAY"] = ":" + display
        conf = root / "i3.conf"
        conf.write_text("font pango:monospace 10\nfocus_follows_mouse no\n")
        i3 = sp.Popen(["i3", "-c", str(conf)], env=env, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
        stack.callback(stop, i3)
        wait(lambda: Path(env["I3SOCK"]).exists())

        log = stack.enter_context((root / "app.log").open("w"))
        proc = sp.Popen([str(APP), *self.args], env=env, stdout=log, stderr=log)
        stack.callback(stop, proc)
        self.proc = proc
        wait(self.sock.exists, timeout=15)
        wid = self.window_id()
        self.wait_geometry(wid)
        return self

    def __exit__(self, *exc):
        self.stop_recording()
        self.stack.close()
        return False

    def release_history(self):
        assert self.history_json is not None, "session was not created with slow_history"
        done = threading.Event()
        def write():
            with self.history_path.open("w") as f:
                f.write(self.history_json)
            done.set()
        threading.Thread(target=write, daemon=True).start()
        assert done.wait(5), "slow history reader did not accept the fixture"

    def window_id(self):
        def find():
            res = sp.run(["xdotool", "search", "--onlyvisible", "--name", "GPUTube"],
                         env=self.env, capture_output=True, text=True)
            ids = res.stdout.split()
            return ids[-1] if res.returncode == 0 and ids else None
        return wait(find, timeout=15)

    def wait_geometry(self, wid):
        def read():
            res = sp.run(["xdotool", "getwindowgeometry", "--shell", wid],
                         env=self.env, capture_output=True, text=True)
            if res.returncode != 0:
                return None
            values = dict(line.split("=", 1) for line in res.stdout.splitlines() if "=" in line)
            try:
                return int(values["X"]), int(values["Y"]), int(values["WIDTH"]), int(values["HEIGHT"])
            except (KeyError, ValueError):
                return None

        def stable():
            geo = read()
            if not geo or geo[2] <= 1000:
                return None
            time.sleep(0.1)
            again = read()
            return again if again == geo else None

        self.geo = wait(stable, timeout=10)

    @property
    def x(self):
        return self.geo[0]

    @property
    def y(self):
        return self.geo[1]

    @property
    def w(self):
        return self.geo[2]

    @property
    def h(self):
        return self.geo[3]

    def capture(self):
        with self.lock:
            data = sp.check_output([
                "import", "-window", "root", "-crop", f"{self.w}x{self.h}+{self.x}+{self.y}",
                "-depth", "8", "rgb:-",
            ], env=self.env, timeout=10)
        expected = self.w * self.h * 3
        if len(data) != expected:
            raise RuntimeError(f"screenshot size {len(data)} != {expected}")
        return data

    def save(self, name):
        path = self.out_dir / name
        with self.lock:
            sp.run([
                "import", "-window", "root", "-crop", f"{self.w}x{self.h}+{self.x}+{self.y}",
                "+repage", str(path),
            ], env=self.env, check=True, timeout=10)
        return name

    def png(self, data, x, y):
        i = (y * self.w + x) * 3
        return data[i], data[i + 1], data[i + 2]

    def click_client(self, x, y):
        sp.run(["xdotool", "mousemove", str(self.x + x), str(self.y + y), "click", "1"],
               env=self.env, check=True, timeout=5)

    def ctrl_click_client(self, x, y):
        sp.run(["xdotool", "keydown", "ctrl"], env=self.env, check=True, timeout=5)
        try:
            self.click_client(x, y)
        finally:
            sp.run(["xdotool", "keyup", "ctrl"], env=self.env, check=True, timeout=5)

    def right_click(self, x, y):
        sp.run(["xdotool", "mousemove", str(self.x + x), str(self.y + y), "click", "3"],
               env=self.env, check=True, timeout=5)

    def move_client(self, x, y):
        sp.run(["xdotool", "mousemove", str(self.x + x), str(self.y + y)],
               env=self.env, check=True, timeout=5)

    def clipboard(self):
        try:
            return sp.check_output(["xclip", "-o", "-selection", "clipboard"],
                                   env=self.env, input=b"", stderr=sp.DEVNULL,
                                   timeout=5).decode().strip()
        except (OSError, sp.SubprocessError):
            return ""

    def key(self, *keys):
        sp.run(["xdotool", "key", *keys], env=self.env, check=True, timeout=5)

    def type_text(self, text):
        sp.run(["xdotool", "type", "--delay", "15", text], env=self.env, check=True, timeout=10)

    def start_recording(self):
        if not MEDIA:
            return
        self.video = f"{self.label}-theme.mp4"
        self.video_preview = f"{self.label}-preview.gif"
        self.record_dir = self.root / f"rec-{self.label}"
        self.record_dir.mkdir()
        stop = self.record_stop = threading.Event()
        frames = self.record_frames = []
        self.record_error = None

        # Capture frames via ImageMagick instead of ffmpeg's x11grab, which is not built in
        # every ffmpeg package (notably the Nix shell); encode them with ffmpeg at the end.
        def loop():
            index = 0
            while not stop.is_set():
                frame = self.record_dir / f"frame-{index:04d}.png"
                try:
                    with self.lock:
                        sp.run([
                            "import", "-window", "root",
                            "-crop", f"{self.w}x{self.h}+{self.x}+{self.y}",
                            "+repage", str(frame),
                        ], env=self.env, check=True, timeout=10)
                except Exception as e:
                    self.record_error = f"{type(e).__name__}: {e}"
                    break
                frames.append((frame, time.monotonic()))
                index += 1
                stop.wait(0.18)

        self.record_thread = threading.Thread(target=loop, daemon=True)
        self.record_thread.start()
        time.sleep(0.3)
        if self.record_error:
            print(f"warning: screen recording failed: {self.record_error}")

    def stop_recording(self):
        if self.record_stop is None:
            return
        stop = self.record_stop
        thread = self.record_thread
        name = self.video
        preview_name = self.video_preview
        self.record_stop = None
        self.record_thread = None
        self.video = None
        self.video_preview = None
        stop.set()
        if thread:
            thread.join(timeout=12)
        frames = self.record_frames
        if not frames:
            print(f"warning: screen recording captured no frames: {self.record_error}")
            return
        frames_dir = frames[0][0].parent
        # Concat demuxer durations reproduce the real capture cadence.
        lines = []
        for i, (path, at) in enumerate(frames):
            duration = frames[i + 1][1] - at if i + 1 < len(frames) else 0.2
            lines.append(f"file '{path.name}'\nduration {max(0.05, duration):.3f}")
        # Some ffmpeg builds ignore the last duration unless the last image is repeated.
        lines.append(f"file '{frames[-1][0].name}'")
        (frames_dir / "frames.txt").write_text("\n".join(lines) + "\n")
        video = self.out_dir / name
        try:
            res = sp.run([
                "ffmpeg", "-y", "-loglevel", "error", "-f", "concat", "-safe", "0",
                "-i", str(frames_dir / "frames.txt"), "-vf", "fps=8,pad=ceil(iw/2)*2:ceil(ih/2)*2,format=yuv420p",
                "-c:v", "libx264", "-preset", "ultrafast", "-crf", "28",
                "-movflags", "+faststart", str(video),
            ], env=self.env, capture_output=True, text=True, timeout=30)
        except (OSError, sp.TimeoutExpired) as e:
            print(f"warning: screen recording encode failed: {e}")
            return
        if res.returncode == 0 and video.exists():
            self.video = name
            if preview_name:
                preview = self.out_dir / preview_name
                preset = "fps=5,scale=560:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse=dither=bayer:bayer_scale=3"
                try:
                    gif = sp.run([
                        "ffmpeg", "-y", "-loglevel", "error", "-i", str(video),
                        "-vf", preset, "-loop", "0", str(preview),
                    ], env=self.env, capture_output=True, text=True, timeout=30)
                except (OSError, sp.TimeoutExpired) as e:
                    gif = None
                    print(f"warning: screen preview encode failed: {e}")
                if gif is not None and gif.returncode == 0 and preview.exists():
                    self.video_preview = preview_name
                else:
                    print(f"warning: screen preview encode failed: {gif.stderr.strip() if gif else 'timeout'}")
                    try:
                        preview.unlink()
                    except OSError:
                        pass
            shutil.rmtree(frames_dir, ignore_errors=True)
        else:
            print(f"warning: screen recording encode failed: {res.stderr.strip()}")
            try:
                video.unlink()
            except OSError:
                pass


def exercise_theme(session, theme, palette, screenshots, compact):
    left_w = int(session.w * 0.45)
    pause = 0.35 if MEDIA else 0.0
    row_h = ROW_H if compact else COMFORTABLE_ROW_H
    label = session.label

    def shot(name):
        screenshots.append(session.save(f"{label}-{name}.png"))

    def color_at(data, x, y):
        return session.png(data, x, y)

    def has(pixels, color, tol=1, x0=0, y0=0, x1=None, y1=None):
        return bbox(pixels, session.w, session.h, lambda c: near(c, color, tol),
                    x0, y0, session.w if x1 is None else x1, session.h if y1 is None else y1)

    def row_has(pixels, color, tol=1, y=None):
        """The row background is painted across the row even if a scrollbar or icon sits at the edge."""
        y = row0_y if y is None else y
        top = max(0, y - row_h // 2 + 4)
        bottom = min(session.h, y + row_h // 2 - 4)
        return count_matching(pixels, session.w, session.h, lambda c: near(c, color, tol),
                              0, top, max(0, left_w - 24), bottom) >= 2000

    # 1. Theme surface + selected row.
    def selected_ready():
        d = session.capture()
        return d if has(d, palette["SELECTED"], 1, 0, 0, left_w) else None

    data = wait(selected_ready)
    assert near(color_at(data, left_w + 10, session.h - 10), palette["PANEL"], 2), \
        f"{theme}: right pane should paint PANEL"
    assert near(color_at(data, 10, session.h - 10), palette["BG"], 2), \
        f"{theme}: left pane should paint BG"
    sel = has(data, palette["SELECTED"], 1, 0, 0, left_w)
    assert sel and row_h - 6 <= sel[3] - sel[1] <= row_h + 6, \
        f"{label}: selected row height {sel}, expected {row_h}"
    row0_y = (sel[1] + sel[3]) // 2
    assert row_has(data, palette["SELECTED"], 1), f"{theme}: selected row background"
    # More is always visible (not hidden until row hover) and duration sits on the thumbnail.
    more_px = count_matching(
        data, session.w, session.h, lambda c: near(c, palette["MUTED"], 35),
        left_w - 48, row0_y - 18, left_w - 8, row0_y + 18,
    )
    assert more_px >= 8, f"{label}: visible More button missing ({more_px} px)"
    duration_px = count_matching(
        data, session.w, session.h, lambda c: c[0] > 210 and c[1] > 210 and c[2] > 210,
        52, row0_y + 2, 108, row0_y + 27,
    )
    assert duration_px >= 6, f"{label}: duration overlay missing on thumbnail ({duration_px} px)"
    # Comfortable titles use two lines; compact titles stay single-line.
    title_span = bbox(
        data, session.w, session.h, lambda c: near(c, palette["TEXT"], 45),
        116, sel[1], left_w - 52, sel[3],
    )
    if compact:
        assert not title_span or title_span[3] - title_span[1] <= 22, \
            f"{label}: compact title wrapped {title_span}"
    else:
        assert title_span and title_span[3] - title_span[1] >= 28, \
            f"{label}: comfortable title should use two lines {title_span}"
    shot("start")
    time.sleep(pause)

    # 1b. A mouse press on More opens its menu without also activating the row behind it.
    menu_box = (max(0, left_w - 350), max(0, row0_y - 20), left_w, min(session.h, row0_y + 340))
    session.click_client(left_w - 28, row0_y)
    wait(lambda: count_matching(session.capture(), session.w, session.h,
                                lambda c: near(c, palette["HOVER"], 3),
                                *menu_box) >= 1500, timeout=8)
    session.key("Escape")
    wait(lambda: count_matching(session.capture(), session.w, session.h,
                                lambda c: near(c, palette["HOVER"], 3),
                                *menu_box) < 1500, timeout=8)
    assert count_matching(session.capture(), session.w, session.h,
                          lambda c: near(c, palette["PLAYING"], 1),
                          0, 0, left_w, session.h) < 1000, \
        f"{label}: clicking row More started playback"

    # 2. Watched thumbnail dimming in Up next vs the same bright thumbnail in History.
    full = bbox(data, session.w, session.h,
                lambda c: c[0] > 150 and abs(c[0] - c[1]) < 15 and c[0] - c[2] > 80,
                0, 0, left_w, session.h)
    assert full, f"{theme}: bright History thumbnail not found"
    session.key("2")  # Up next

    def dim_found():
        d = session.capture()
        # Only the top of Up next: History's yellow row stays out of this band, so a frame
        # captured before the tab redraws cannot be mistaken for the queue.
        b = bbox(d, session.w, session.h,
                 lambda c: abs(c[0] - c[1]) <= 20 and c[0] - c[2] >= 25 and 70 <= c[0] <= 245,
                 0, 55, left_w, 230)
        return (d, b) if b else None

    data, dim = wait(dim_found)
    full_center = color_at(data, (full[0] + full[2]) // 2, (full[1] + full[3]) // 2)
    dim_center = color_at(data, (dim[0] + dim[2]) // 2, (dim[1] + dim[3]) // 2)
    assert max(abs(full_center[i] - dim_center[i]) for i in range(3)) >= 25, \
        f"{theme}: watched thumbnail should be dimmed: {full_center} vs {dim_center}"
    assert 80 <= dim[2] - dim[0] <= 112 and 44 <= dim[3] - dim[1] <= 62, \
        f"{theme}: thumbnail bounds {dim}"
    progress = count_matching(
        data, session.w, session.h, lambda c: near(c, palette["ACCENT_TEXT"], 14),
        dim[0] - 4, dim[1] - 4, dim[2] + 4, dim[3] + 4,
    )
    assert progress >= 100, f"{theme}: watched progress bar should stay bright ({progress} px)"
    watched_y = (dim[1] + dim[3]) // 2
    title_px = count_matching(
        data, session.w, session.h, lambda c: near(c, palette["TEXT"], 25),
        dim[2] + 8, watched_y - 24, left_w - 8, watched_y + 24,
    )
    assert title_px >= 20, f"{theme}: watched title should stay legible ({title_px} px)"
    session.key("1")  # back to History
    time.sleep(0.4)
    data = session.capture()

    # 3. Hovered row; the selected row keeps its own state.
    yellow_y = (full[1] + full[3]) // 2
    session.move_client(left_w // 2, yellow_y)
    data = wait(lambda: (d := session.capture()) and row_has(d, palette["HOVER"], 2, yellow_y) and d)
    assert row_has(data, palette["SELECTED"], 1), f"{theme}: selected row changed on hover"
    shot("hover")
    time.sleep(pause)

    # 3b. The row quick-action overlay stays visible and clickable once the pointer reaches it.
    action_x = left_w - 87
    session.move_client(action_x, yellow_y)

    def action_hovered():
        d = session.capture()
        n = count_matching(d, session.w, session.h, lambda c: near(c, palette["BORDER"], 2),
                           action_x - 16, yellow_y - 16, action_x + 16, yellow_y + 16)
        return d if n >= 150 else None
    wait(action_hovered, timeout=8)
    shot("hover-action")
    session.click_client(action_x, yellow_y)

    def in_watch_later():
        try:
            lists = json.loads((session.root / "XDG_DATA_HOME/gputube/local_playlists.json").read_text())
        except (OSError, ValueError):
            return False
        return any(v["id"] == "ddddddddddd" for g in lists.get("playlists", [])
                   if g.get("id") == "WL" for v in g.get("videos", []))
    wait(in_watch_later, timeout=8)

    # 4. Playing row from a click on Finished Two's red thumbnail. Playing moves
    # that History entry to the top (and into Continue watching), so check row 0.
    red = bbox(data, session.w, session.h,
               lambda c: abs(c[0] - 204) <= 15 and abs(c[1] - 51) <= 12 and abs(c[2] - 68) <= 12,
               0, 100, left_w, session.h)
    assert red, f"{theme}: History red thumbnail not found"
    red_x = (red[0] + red[2]) // 2
    red_y = (red[1] + red[3]) // 2
    session.click_client(red_x, red_y)
    data = wait(lambda: (d := session.capture()) and row_has(d, palette["PLAYING"], 2) and d, timeout=8)
    # Hovering the playing row must keep its background and show the marker.
    session.move_client(left_w // 2, row0_y)
    data = wait(lambda: (d := session.capture()) and row_has(d, palette["PLAYING"], 2) and d)
    playing_accent = count_matching(
        data, session.w, session.h, lambda c: near(c, palette["ACCENT_TEXT"], 14),
        0, row0_y - 32, left_w, row0_y + 32,
    )
    assert playing_accent >= 40, f"{theme}: playing accent marker missing ({playing_accent} px)"
    shot("playing")
    time.sleep(pause)

    # 4a. The under-video controls include the Autoplay switch; clicking it persists and
    # flips it back, matching the hover bar's switch and the Settings row.
    def saved_autoplay():
        try:
            return json.loads((session.root / "XDG_CONFIG_HOME/gputube/settings.json").read_text()).get("autoplay")
        except (OSError, ValueError):
            return None
    session.click_client(session.w - 256, 404)
    wait(lambda: saved_autoplay() is False, timeout=5)
    time.sleep(0.2)
    shot("autoplay-off")
    session.click_client(session.w - 256, 404)
    wait(lambda: saved_autoplay() is True, timeout=5)

    # 4b. Notice toast: copy keeps it open; dismiss closes it immediately.
    session.key("y", "y")
    toast_rect = (max(0, session.w - 650), session.h - 80, session.w - 4, session.h - 4)
    wait(lambda: count_matching(session.capture(), session.w, session.h,
                                lambda c: near(c, palette["HOVER"], 3), *toast_rect) >= 1200, timeout=8)
    session.click_client(session.w - 69, session.h - 35)
    time.sleep(0.15)
    assert count_matching(session.capture(), session.w, session.h,
                          lambda c: near(c, palette["HOVER"], 3), *toast_rect) >= 1200, \
        f"{label}: Copy on a notice closed it"
    session.click_client(session.w - 39, session.h - 35)
    wait(lambda: count_matching(session.capture(), session.w, session.h,
                                lambda c: near(c, palette["HOVER"], 3), *toast_rect) < 400, timeout=5)

    # 4c. Right-clicking the GPUI player surface (thumbnail/loading or idle) opens its menu too.
    px, py = left_w + 150, 180
    right_area = (left_w + 40, 100, session.w, 560)
    def hover_px():
        return count_matching(session.capture(), session.w, session.h,
                              lambda c: near(c, palette["HOVER"], 3), *right_area)
    base_hover = hover_px()
    session.right_click(px, py)
    wait(lambda: hover_px() >= base_hover + 3000, timeout=8)
    # The backdrop closes the menu without activating the row under it.
    session.click_client(40, session.h - 50)
    wait(lambda: hover_px() <= base_hover + 800, timeout=8)

    # 5. Tab reaches the visible More button; Enter opens the keyboard-navigable menu.
    session.move_client(session.w - 20, 60)
    more_ring = None
    more_x0, more_x1 = left_w - 52, left_w - 6
    more_y0, more_y1 = row0_y - row_h // 2, row0_y + row_h // 2
    last_ring = None
    for _ in range(48):
        session.key("Tab")

        def next_ring():
            d = session.capture()
            b = has(d, palette["FOCUS"], 10)
            if not b or (last_ring is not None and b[:4] == last_ring[:4]):
                return None
            return b

        ring = wait(next_ring, timeout=8)
        last_ring = ring
        rw, rh = ring[2] - ring[0], ring[3] - ring[1]
        cx, cy = (ring[0] + ring[2]) / 2, (ring[1] + ring[3]) / 2
        if 24 <= rw <= 42 and 24 <= rh <= 42 and abs(cx - (left_w - 28)) <= 10 and abs(cy - row0_y) <= 10:
            more_ring = ring
            break
    assert more_ring, f"{label}: Tab could not reach row More button"
    shot("focus-more")
    session.key("Return")
    menu_x0 = max(0, more_ring[0] - 290)
    menu_y0 = max(0, (more_ring[1] + more_ring[3]) // 2 - 20)
    menu_x1 = min(session.w, left_w)
    menu_y1 = min(session.h, menu_y0 + 340)

    def menu_visible():
        d = session.capture()
        n = count_matching(d, session.w, session.h, lambda c: near(c, palette["HOVER"], 3),
                           menu_x0, menu_y0, menu_x1, menu_y1)
        return (d, n) if n >= 1500 else None

    data, _ = wait(menu_visible)
    shot("menu")
    menu_prev_ring = last_ring
    session.key("Tab")

    def menu_ring_moved():
        d = session.capture()
        b = has(d, palette["FOCUS"], 20, menu_x0, menu_y0, menu_x1, menu_y1)
        if not b or b[2] - b[0] < 20:
            return None
        if menu_prev_ring is not None and b[:4] == menu_prev_ring[:4]:
            return None
        return b

    wait(menu_ring_moved, timeout=4)
    shot("menu-focus")
    session.key("Escape")
    session.move_client(session.w - 20, 60)

    def focus_returned():
        d = session.capture()
        b = has(d, palette["FOCUS"], 10)
        if not b:
            return None
        dx = abs((b[0] + b[2]) // 2 - (more_ring[0] + more_ring[2]) // 2)
        dy = abs((b[1] + b[3]) // 2 - (more_ring[1] + more_ring[3]) // 2)
        return b if dx <= 8 and dy <= 8 else None

    wait(focus_returned, timeout=10)
    shot("focus-restored")
    time.sleep(pause)

    # 5b. History Undo: right-click the playing row, choose Remove from history, undo with Ctrl+Z.
    session.right_click(200, row0_y)
    time.sleep(0.4)

    def find_menu_bounds(data):
        top = None
        for y in range(130, session.h):
            if count_matching(data, session.w, session.h,
                              lambda c: near(c, palette["HOVER"], 3), 0, y, left_w, y + 1) >= 200:
                top = y
                break
        if top is None:
            return None
        row = has(data, palette["HOVER"], 3, 0, top, left_w, top + 1)
        return (top, row[0]) if row else None

    bounds = wait(lambda: find_menu_bounds(session.capture()), timeout=8)
    menu_top, menu_left = bounds
    shot("history-menu")
    # Row-menu height: title, browser, download, download-audio, both copy actions, separate-window,
    # open-in-new-tab and Up next rows precede Remove from history (36 px rows after the 32 px title
    # and menu padding).
    session.click_client(menu_left + 120, menu_top + 362)
    wait(lambda: row_has(session.capture(), palette["SELECTED"], 1), timeout=8)
    shot("history-removed")
    session.key("ctrl+z")
    wait(lambda: row_has(session.capture(), palette["PLAYING"], 1), timeout=8)
    shot("history-undone")
    time.sleep(pause)

    # 6. Tab focus ring (distinct FOCUS token), moving with Tab, cleared by Escape.
    session.move_client(session.w - 20, 60)
    session.key("Tab")
    data = wait(lambda: (d := session.capture()) and has(d, palette["FOCUS"], 10) and d)
    first = has(data, palette["FOCUS"], 10)
    assert first and first[4] >= 20, f"{theme}: focus ring missing"
    shot("focus")
    session.key("Tab")

    def moved():
        d = session.capture()
        b = has(d, palette["FOCUS"], 10)
        return b if b and b[:4] != first[:4] else None

    wait(moved)
    session.key("Escape")
    wait(lambda: count_matching(session.capture(), session.w, session.h,
                                lambda c: near(c, palette["FOCUS"], 10),
                                0, 0, session.w, session.h) == 0)
    time.sleep(pause)

    # 7. Filtered-empty state offers Clear filter and recovers the list.
    session.key("ctrl+f")
    time.sleep(0.15)
    session.key("z", "z", "z", "z")
    time.sleep(0.35)
    data = session.capture()
    chip = count_matching(data, session.w, session.h,
                          lambda c: near(c, palette["HOVER"], 3), 10, 168, 120, 205)
    assert chip >= 60, f"{label}: Clear filter action missing in empty filtered list ({chip} px)"
    shot("filter-empty")
    session.click_client(56, 187)
    wait(lambda: row_has(session.capture(), palette["PLAYING"], 1), timeout=8)
    shot("filter-cleared")
    time.sleep(pause)


def run_theme(theme, root, out_dir, compact):
    palette = THEMES[theme]
    density = "compact" if compact else "comfortable"
    screenshots = []
    case = dict(name=f"{theme}-{density}", title=f"{theme.capitalize()} {density} rows and controls",
                status="passed", duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, compact)
    try:
        with session:
            session.start_recording()
            try:
                exercise_theme(session, theme, palette, screenshots, compact)
            except Exception as e:
                case["status"] = "failed"
                case["error"] = f"{type(e).__name__}: {e}"
                if session.geo:
                    try:
                        screenshots.append(session.save(f"{session.label}-failed.png"))
                    except Exception:
                        pass
            session.stop_recording()
            case["video"] = session.video
            case["video_preview"] = session.video_preview
    except Exception as e:
        if case["status"] == "passed":
            case["status"] = "failed"
            case["error"] = f"{type(e).__name__}: {e}"
    return case


def up_next_count(root):
    path = root / "XDG_DATA_HOME/gputube/up_next.json"
    try:
        return len(json.loads(path.read_text()))
    except (OSError, ValueError):
        return None


def vertical_divider(session, data, color):
    """Strongest full-height BORDER column and its pixel count (the column split divider)."""
    best = (0, 0)
    for x in range(100, session.w - 100):
        count = 0
        for y in range(50, session.h - 20):
            i = (y * session.w + x) * 3
            if all(abs(data[i + k] - color[k]) <= 2 for k in range(3)):
                count += 1
        if count > best[0]:
            best = (count, x)
    return best


def horizontal_divider(session, data, color, x0):
    """Strongest full-width BORDER row right of x0 (an expanded lower pane)."""
    best = (0, 0)
    for y in range(60, session.h - 60):
        count = 0
        for x in range(x0 + 10, session.w - 10):
            i = (y * session.w + x) * 3
            if all(abs(data[i + k] - color[k]) <= 2 for k in range(3)):
                count += 1
        if count > best[0]:
            best = (count, y)
    return best


def selected_center_y(session, data, color, left_w):
    b = bbox(data, session.w, session.h, lambda c: near(c, color, 2), 0, 100, left_w, session.h)
    return (b[1] + b[3]) // 2 if b and b[4] >= 1500 else None


def run_adaptive_case(theme, root, out_dir):
    """Narrow layout: tab overflow, direct filters and pane restore rails."""
    palette = THEMES[theme]
    screenshots = []
    case = dict(name=f"{theme}-adaptive", title=f"{theme.capitalize()} narrow layout, overflow tabs and direct filters",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    session = Session(root, theme, out_dir, True, True, label=f"{theme}-adaptive", split=0.24)
    try:
        with session:
            try:
                left_w = int(session.w * 0.24)
                def painted_split():
                    d = session.capture()
                    c, x = vertical_divider(session, d, palette["BORDER"])
                    return (d, c, x) if c >= 500 and abs(x - left_w) <= 6 else None
                data, count, divider = wait(painted_split, timeout=6)
                screenshots.append(session.save(f"{session.label}-start.png"))

                # The keyboard opens the overflow chooser from More; Escape closes it and restores More's ring.
                session.key("Tab", "Tab")
                def focus_bbox():
                    return bbox(session.capture(), session.w, session.h,
                                lambda c: near(c, palette["FOCUS"], 10), 0, 0, session.w, session.h)
                time.sleep(0.3)
                focus_before = wait(focus_bbox, timeout=8)
                session.key("Return")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["HOVER"], 3),
                                            94, 38, min(left_w, 298), 122) >= 8000, timeout=4)
                session.key("Escape")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["HOVER"], 3),
                                            94, 38, min(left_w, 298), 122) < 8000, timeout=4)
                time.sleep(0.25)
                focus_after = wait(focus_bbox, timeout=8)
                for i in range(4):
                    assert abs(focus_after[i] - focus_before[i]) <= 5, \
                        f"{theme}-adaptive: overflow close moved focus {focus_before[:4]} -> {focus_after[:4]}"

                # Header tabs that do not fit live behind More; choose History from the menu.
                session.click_client(118, 18)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["HOVER"], 3),
                                            94, 38, min(left_w, 298), 122) >= 8000, timeout=4)
                screenshots.append(session.save(f"{session.label}-overflow.png"))
                session.click_client(150, 60)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["HOVER"], 3),
                                            94, 38, min(left_w, 298), 122) < 8000, timeout=4)
                time.sleep(0.3)
                screenshots.append(session.save(f"{session.label}-history.png"))

                # Search filters open directly from the funnel, apply one option and reset.
                session.key("slash")
                time.sleep(0.35)
                session.click_client(left_w - 23, 21)  # Filters
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            8, 40, left_w - 2, 260) >= 1800, timeout=4)
                screenshots.append(session.save(f"{session.label}-filters-open.png"))
                session.click_client(190, 60)  # Upload date
                session.move_client(left_w - 20, session.h - 40)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            150, 48, 235, 72) >= 300, timeout=4)
                assert count_matching(session.capture(), session.w, session.h,
                                      lambda c: near(c, palette["ACCENT"], 5),
                                      75, 48, 145, 72) < 100, \
                    f"{theme}-adaptive: previous sort stayed selected"
                screenshots.append(session.save(f"{session.label}-filter-applied.png"))
                session.click_client(left_w - 23, 21)  # Reset filters (closes the panel)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            8, 40, left_w - 2, 260) < 100, timeout=4)
                screenshots.append(session.save(f"{session.label}-filter-reset.png"))
                session.key("Escape")
                time.sleep(0.3)

                # Play a History video: grouped labeled actions stay on the player column.
                data = session.capture()
                red = bbox(data, session.w, session.h,
                           lambda c: abs(c[0] - 204) <= 15 and abs(c[1] - 51) <= 12 and abs(c[2] - 68) <= 12,
                           0, 100, left_w, session.h)
                assert red, f"{theme}-adaptive: History red thumbnail not found"
                session.click_client((red[0] + red[2]) // 2, (red[1] + red[3]) // 2)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["PLAYING"], 2),
                                            0, 100, left_w, session.h) >= 1500, timeout=8)
                session.move_client(session.w - 20, 60)
                time.sleep(0.4)
                screenshots.append(session.save(f"{session.label}-player.png"))

                # Collapsing either pane leaves a 24 px restore rail and removes the divider.
                session.key("b")
                wait(lambda: vertical_divider(session, session.capture(), palette["BORDER"])[0] < 100, timeout=8)
                data = session.capture()
                assert near(session.png(data, 10, session.h - 10), palette["PANEL"], 2), \
                    f"{theme}-adaptive: left restore rail missing"
                screenshots.append(session.save(f"{session.label}-rail-left.png"))
                session.key("b")
                wait(lambda: (lambda d: vertical_divider(session, d, palette["BORDER"])[0] >= 500 and d)(session.capture()), timeout=8)
                session.key("shift+b")
                wait(lambda: vertical_divider(session, session.capture(), palette["BORDER"])[0] < 100, timeout=8)
                screenshots.append(session.save(f"{session.label}-rail-right.png"))
                session.key("shift+b")
                wait(lambda: (lambda d: vertical_divider(session, d, palette["BORDER"])[0] >= 500 and d)(session.capture()), timeout=8)
            except Exception as e:
                case["status"] = "failed"
                case["error"] = f"{type(e).__name__}: {e}"
                try:
                    screenshots.append(session.save(f"{session.label}-failed.png"))
                except Exception:
                    pass
    except Exception as e:
        if case["status"] == "passed":
            case["status"] = "failed"
            case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_cinematic_case(theme, root, out_dir):
    """Cinematic mode narrows playback, folds the queue and restores split, focus and scroll."""
    palette = THEMES[theme]
    screenshots = []
    case = dict(name=f"{theme}-cinematic", title=f"{theme.capitalize()} reversible Cinematic viewing mode",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    session = Session(root, theme, out_dir, True, False, label=f"{theme}-cinematic",
                      split=0.45, extra_history=28)
    try:
        with session:
            try:
                left_w = int(session.w * 0.45)
                def initial_split():
                    data = session.capture()
                    count, x = vertical_divider(session, data, palette["BORDER"])
                    return (data, count, x) if count >= 500 and abs(x - left_w) <= 6 else None
                data, _, before_x = wait(initial_split, timeout=12)
                def split_near(x, tol=6, min_count=500):
                    count, at = vertical_divider(session, session.capture(), palette["BORDER"])
                    return count >= min_count and abs(at - x) <= tol
                red = bbox(data, session.w, session.h,
                           lambda c: abs(c[0] - 204) <= 15 and abs(c[1] - 51) <= 12 and abs(c[2] - 68) <= 12,
                           0, 100, left_w, session.h)
                assert red, f"{theme}-cinematic: red thumbnail not found"
                session.click_client((red[0] + red[2]) // 2, (red[1] + red[3]) // 2)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["PLAYING"], 2),
                                            0, 100, left_w, session.h) >= 1500, timeout=8)
                session.move_client(session.w - 20, 60)
                session.key(*(["j"] * 18))
                wait(lambda: selected_center_y(session, session.capture(), palette["SELECTED"], left_w) is not None, timeout=8)
                data = session.capture()
                selected_y = selected_center_y(session, data, palette["SELECTED"], left_w)
                assert selected_y and 90 < selected_y < session.h - 40, \
                    f"{theme}-cinematic: scrolled selection out of view ({selected_y})"
                session.key("Tab")
                def focus_bbox():
                    return bbox(session.capture(), session.w, session.h,
                                lambda c: near(c, palette["FOCUS"], 10), 0, 0, session.w, session.h)
                focus_before = wait(focus_bbox, timeout=10)
                screenshots.append(session.save(f"{session.label}-before.png"))

                session.key("z")
                wait(lambda: split_near(int(session.w * 0.28)), timeout=10)
                time.sleep(0.3)
                data = session.capture()
                strip_hover = count_matching(data, session.w, session.h,
                                             lambda c: near(c, palette["HOVER"], 3),
                                             int(session.w * 0.28), session.h - 48, session.w, session.h)
                assert strip_hover >= 800, f"{theme}-cinematic: folded queue strip missing ({strip_hover} px)"
                screenshots.append(session.save(f"{session.label}-cinematic.png"))

                # E expands the queue strip; E again folds it.
                session.key("e")
                wait(lambda: (lambda d: horizontal_divider(session, d, palette["BORDER"], int(session.w * 0.28))[0] >= 600)(session.capture()), timeout=8)
                screenshots.append(session.save(f"{session.label}-queue.png"))
                session.key("e")
                wait(lambda: (lambda d: horizontal_divider(session, d, palette["BORDER"], int(session.w * 0.28))[0] < 150)(session.capture()), timeout=8)
                time.sleep(0.25)

                session.key("z")
                wait(lambda: split_near(before_x, tol=4), timeout=10)
                time.sleep(0.35)
                data = session.capture()
                focus_after = bbox(data, session.w, session.h,
                                   lambda c: near(c, palette["FOCUS"], 10), 0, 0, session.w, session.h)
                assert focus_after, f"{theme}-cinematic: focus ring not restored"
                for i in range(4):
                    assert abs(focus_after[i] - focus_before[i]) <= 5, \
                        f"{theme}-cinematic: focus ring moved {focus_before[:4]} -> {focus_after[:4]}"
                selected_after = selected_center_y(session, data, palette["SELECTED"], left_w)
                assert selected_after and abs(selected_after - selected_y) <= 8, \
                    f"{theme}-cinematic: scroll moved {selected_y} -> {selected_after}"
                settings = json.loads((root / "XDG_CONFIG_HOME/gputube/settings.json").read_text())
                assert settings["split"] == 0.45, f"{theme}-cinematic: saved split changed to {settings['split']}"
                screenshots.append(session.save(f"{session.label}-restored.png"))
            except Exception as e:
                case["status"] = "failed"
                case["error"] = f"{type(e).__name__}: {e}"
                try:
                    screenshots.append(session.save(f"{session.label}-failed.png"))
                except Exception:
                    pass
    except Exception as e:
        if case["status"] == "passed":
            case["status"] = "failed"
            case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_queue_case(theme, root, out_dir):
    palette = THEMES[theme]
    screenshots = []
    case = dict(name=f"{theme}-queue", title=f"{theme.capitalize()} Play-all queue protection",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    session = Session(root, theme, out_dir, True, True, label=f"{theme}-queue")
    try:
        with session:
            try:
                time.sleep(0.8)
                screenshots.append(session.save(f"{session.label}-playlists.png"))

                def prompt_ready():
                    data = session.capture()
                    b = bbox(data, session.w, session.h,
                             lambda c: near(c, palette["ACCENT"], 5),
                             300, 240, 1000, 660)
                    return data if b and b[4] >= 1000 else None

                def open_prompt():
                    session.click_client(553, 64)
                    wait(prompt_ready, timeout=8)

                session.click_client(150, 153)  # open Queue Test Playlist
                time.sleep(0.7)
                open_prompt()
                screenshots.append(session.save(f"{session.label}-prompt.png"))
                assert up_next_count(root) == 3, "queue prompt appeared after modifying Up next"
                session.key("Escape")
                time.sleep(0.3)
                assert up_next_count(root) == 3, "Esc changed Up next"
                wait(lambda: not prompt_ready(), timeout=3)
                open_prompt()
                session.key("k")
                wait(lambda: up_next_count(root) == 3, timeout=8)
                wait(lambda: bbox(session.capture(), session.w, session.h,
                                  lambda c: near(c, palette["PLAYING"], 1),
                                  0, 0, int(session.w * 0.45), session.h), timeout=4)
                time.sleep(0.35)
                screenshots.append(session.save(f"{session.label}-kept.png"))
                open_prompt()
                session.key("r")
                wait(lambda: up_next_count(root) == 0, timeout=8)
                time.sleep(0.35)
                screenshots.append(session.save(f"{session.label}-replaced.png"))
            except Exception as e:
                case["status"] = "failed"
                case["error"] = f"{type(e).__name__}: {e}"
                try:
                    screenshots.append(session.save(f"{session.label}-failed.png"))
                except Exception:
                    pass
    except Exception as e:
        if case["status"] == "passed":
            case["status"] = "failed"
            case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_settings_case(theme, root, out_dir):
    """Settings subpages/search/motion + a 1004-row History list."""
    palette = THEMES[theme]
    screenshots = []
    case = dict(name=f"{theme}-settings", title=f"{theme.capitalize()} Settings subpages, search and large History list",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    session = Session(root, theme, out_dir, False, False, label=f"{theme}-settings",
                      extra_history=1000, reduce_motion=False)
    def saved():
        try:
            return json.loads((root / "XDG_CONFIG_HOME/gputube/settings.json").read_text())
        except (OSError, ValueError):
            return {}
    try:
        with session:
            try:
                time.sleep(0.8)
                screenshots.append(session.save(f"{session.label}-start.png"))
                left_w = int(session.w * 0.45)

                # A 1004-row History list jumps to the end without losing the selected row.
                session.key("shift+g")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["SELECTED"], 3),
                                            0, session.h - 70, left_w, session.h - 4) >= 5000, timeout=5)
                screenshots.append(session.save(f"{session.label}-end.png"))

                # Motion is enabled for this fixture: the funnel opens the filter panel, a choice
                # applies without closing it, and Escape closes the panel then leaves search.
                session.key("slash")
                time.sleep(0.3)
                session.click_client(left_w - 23, 21)  # Filters
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            8, 70, left_w - 2, 300) >= 1800, timeout=4)
                time.sleep(0.3)
                screenshots.append(session.save(f"{session.label}-filters.png"))
                session.click_client(190, 60)  # apply Upload date
                session.move_client(left_w - 20, session.h - 40)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            150, 48, 235, 72) >= 300, timeout=4)
                session.key("Escape")  # close the filter panel
                time.sleep(0.25)
                session.key("Escape")  # leave search
                time.sleep(0.3)

                # Settings is the third header tab with no extra tabs (History, Up next, Settings).
                session.key("3")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            4, 98, 82, 124) >= 300, timeout=8)
                time.sleep(0.25)
                screenshots.append(session.save(f"{session.label}-general.png"))

                # Appearance is a separate subpage with its own restart note.
                session.click_client(119, 111)
                session.move_client(session.w - 20, 40)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            86, 98, 154, 124) >= 300, timeout=8)
                time.sleep(0.25)
                screenshots.append(session.save(f"{session.label}-appearance.png"))
                assert not saved().get("reduce_motion"), f"{theme}-settings: reduce_motion started on"
                session.click_client(544, 832)
                wait(lambda: saved().get("reduce_motion") is True, timeout=3)
                screenshots.append(session.save(f"{session.label}-motion-on.png"))

                # Search reaches a setting from another subpage; Escape restores the subpage.
                session.click_client(100, 76)
                for ch in "compact":
                    session.key(ch)
                time.sleep(0.35)
                screenshots.append(session.save(f"{session.label}-search.png"))
                session.click_client(540, 240)  # turn Compact video rows on
                wait(lambda: saved().get("compact_rows") is True, timeout=3)
                session.click_client(544, 76)  # clear Settings search
                session.move_client(session.w - 20, 40)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            86, 98, 154, 124) >= 300, timeout=8)
                screenshots.append(session.save(f"{session.label}-search-cleared.png"))

                # Quick jump has its own Settings page, not tucked inside Appearance.
                session.click_client(207, 111)
                session.move_client(session.w - 20, 40)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            172, 98, 244, 124) >= 300, timeout=8)
                time.sleep(0.25)
                screenshots.append(session.save(f"{session.label}-quick-jump.png"))
            except Exception:
                screenshots.append(session.save(f"{session.label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_quick_jump_case(theme, root, out_dir):
    """Ctrl+K quick jump navigates tabs, Settings pages and channels."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-quick-jump"
    case = dict(name=label, title=f"{theme.capitalize()} quick jump for channels, settings and actions",
                status="passed", duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, with_playlists=True, with_channels=True, label=label)
    try:
        with session:
            try:
                left = max(0, (session.w - 640) // 2)

                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))

                def marker():
                    data = session.capture()
                    box = bbox(data, session.w, session.h, lambda c: near(c, palette["ACCENT"], 5),
                               max(0, left - 2), 70, min(session.w, left + 8), min(session.h, 600))
                    return (box[1], box[3]) if box and box[4] >= 50 else None

                def closed():
                    data = session.capture()
                    return near(session.png(data, 10, session.h - 10), palette["BG"], 2)

                def wait_open():
                    value = wait(marker, timeout=6)
                    time.sleep(0.15)
                    return value

                time.sleep(0.4)
                session.key("ctrl+k")
                y0 = wait_open()
                shot("palette")
                session.key("Down")
                wait(lambda: (lambda v: v if v and v[0] >= y0[0] + 30 else None)(marker()), timeout=4)
                session.key("Up")
                wait(lambda: (lambda v: v if v and abs(v[0] - y0[0]) <= 3 else None)(marker()), timeout=4)
                shot("navigated")
                session.key("ctrl+k")
                wait(closed, timeout=4)

                # Settings scope + alias: Enter opens the Appearance subpage.
                session.key("ctrl+k")
                wait_open()
                session.key("colon")
                for ch in "app":
                    session.key(ch)
                time.sleep(0.25)
                shot("settings-query")
                session.key("Return")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            86, 98, 154, 124) >= 300, timeout=8)
                wait(closed, timeout=4)
                time.sleep(0.2)
                shot("settings-appearance")

                # Settings can hide quick-jump categories; disabled commands stop matching.
                session.click_client(100, 76)
                for ch in "commands":
                    session.key(ch)
                time.sleep(0.35)
                shot("quick-jump-settings-query")
                session.click_client(540, 240)
                wait(lambda: json.loads((root / "XDG_CONFIG_HOME/gputube/settings.json").read_text())
                     .get("quick_jump_commands") is False, timeout=3)
                session.key("ctrl+k")
                wait_open()
                for ch in "cinematic viewing":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.3)
                assert marker() is None, f"{label}: disabled commands still matched Cinematic"
                shot("commands-disabled")
                session.key("Escape")
                wait(closed, timeout=4)
                session.click_client(540, 240)  # turn quick-jump commands back on
                wait(lambda: json.loads((root / "XDG_CONFIG_HOME/gputube/settings.json").read_text())
                     .get("quick_jump_commands") is True, timeout=3)
                session.click_client(544, 76)  # clear Settings search
                time.sleep(0.2)

                # An individual Settings row is scrolled to and highlighted from Ctrl+K.
                session.key("ctrl+k")
                wait_open()
                for ch in "pasted links":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.3)
                shot("setting-row-query")
                session.key("Return")
                # The 4 px accent bar is partly clipped under the footer on the shorter CI
                # display (~45 accent pixels remain); absence of the bar is 0.
                highlight_px = 20
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            0, 70, 6, session.h - 20) >= highlight_px, timeout=8)
                time.sleep(0.2)
                shot("setting-row-highlight")

                # Scoped channel query opens the channel's Videos tab.
                session.key("ctrl+k")
                wait_open()
                session.key("at")
                for ch in " channel a":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.25)
                box = wait(lambda: (lambda b: b if b and b[4] >= 40 else None)(bbox(
                    session.capture(), session.w, session.h, lambda c: near(c, palette["ACCENT"], 5),
                    max(0, left - 2), 70, min(session.w, left + 8), min(session.h, 600))), timeout=4)
                shot("channel-query")
                session.click_client(left + 200, (box[1] + box[3]) // 2)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            0, 85, int(session.w * 0.45), 150) >= 30, timeout=8)
                wait(closed, timeout=4)
                time.sleep(0.2)
                shot("channel")

                # Play a History video; current-video commands act on it and copy real URLs.
                session.key("2")
                def history_thumbnail():
                    data = session.capture()
                    found = bbox(data, session.w, session.h,
                                 lambda c: abs(c[0] - 204) <= 15 and abs(c[1] - 51) <= 12 and abs(c[2] - 68) <= 12,
                                 0, 100, int(session.w * 0.45), session.h)
                    return found if found else None
                thumb = wait(history_thumbnail, timeout=8)
                session.click_client((thumb[0] + thumb[2]) // 2, (thumb[1] + thumb[3]) // 2)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["PLAYING"], 2),
                                            0, 100, int(session.w * 0.45), 300) >= 1500, timeout=8)
                time.sleep(0.4)

                session.key("ctrl+k")
                wait_open()
                for ch in "copy link":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.25)
                shot("current-actions")
                session.key("Return")
                plain = wait(lambda: (lambda t: t if t.startswith("https://youtu.be/") else None)(
                    session.clipboard()), timeout=5)
                time.sleep(0.2)
                assert plain.startswith("https://youtu.be/bbbbbbbbbbb"), \
                    f"{label}: Copy link clipboard {plain!r}"

                # Replace the clipboard so the next action has to write its own link.
                sentinel = sp.Popen(["xclip", "-selection", "clipboard", "-i"], env=session.env,
                                    stdin=sp.PIPE, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
                sentinel.communicate(b"quick-jump-sentinel")
                wait(lambda: session.clipboard() == "quick-jump-sentinel", timeout=5)

                session.key("ctrl+k")
                wait_open()
                for ch in "copy link current time":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.25)
                shot("copy-time-query")
                session.key("Return")
                timed = wait(lambda: (lambda t: t if t.startswith(plain) else None)(
                    session.clipboard()), timeout=5)
                assert timed == plain or timed.startswith(plain + "?t="), \
                    f"{label}: Copy link at time clipboard {timed!r}"

                # A contextual command changes persistent state and its title flips.
                def up_next_ids():
                    data = json.loads((session.root / "XDG_DATA_HOME/gputube/up_next.json").read_text())
                    return [v["id"] for v in data]
                session.key("ctrl+k")
                wait_open()
                for ch in "add to up next":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.25)
                session.key("Return")
                wait(lambda: "bbbbbbbbbbb" in up_next_ids(), timeout=5)
                session.key("ctrl+k")
                wait_open()
                for ch in "remove from up next":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.25)
                shot("remove-up-next")
                session.key("Return")
                wait(lambda: "bbbbbbbbbbb" not in up_next_ids(), timeout=5)
                wait(closed, timeout=4)

                # Empty palette puts the most recent/frequent jump first: the Up next action
                # we just used toggles the video back in.
                session.key("ctrl+k")
                wait_open()
                session.key("Return")
                wait(lambda: "bbbbbbbbbbb" in up_next_ids(), timeout=5)
                wait(closed, timeout=4)

                # Autoplay toggles from Ctrl+K and persists.
                def saved_autoplay():
                    try:
                        return json.loads((root / "XDG_CONFIG_HOME/gputube/settings.json").read_text()).get("autoplay")
                    except (OSError, ValueError):
                        return None
                for expected in (False, True):
                    session.key("ctrl+k")
                    wait_open()
                    for ch in "toggle autoplay":
                        session.key("space" if ch == " " else ch)
                    time.sleep(0.25)
                    if not expected:
                        shot("autoplay-query")
                    session.key("Return")
                    wait(lambda: saved_autoplay() is expected, timeout=5)
                    wait(closed, timeout=4)

                # A pasted YouTube link is the top result and opens through open_link.
                link_url = "https://youtu.be/bbbbbbbbbbb?t=42"
                setter = sp.Popen(["xclip", "-selection", "clipboard", "-i"], env=session.env,
                                  stdin=sp.PIPE, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
                setter.communicate(link_url.encode())
                wait(lambda: session.clipboard() == link_url, timeout=5)
                session.key("ctrl+k")
                wait_open()
                session.key("ctrl+v")
                session.key("ctrl+a")
                session.key("ctrl+c")
                wait(lambda: session.clipboard() == link_url, timeout=5)
                time.sleep(0.25)
                shot("link-query")
                session.key("Return")
                wait(closed, timeout=4)
                time.sleep(0.2)
                shot("link-opened")

                # Empty search state; Esc closes and leaves the app undimmed.
                session.key("ctrl+k")
                wait_open()
                for ch in "zzzzzz":
                    session.key(ch)
                time.sleep(0.3)
                shot("no-matches")
                session.key("Escape")
                wait(closed, timeout=4)
                time.sleep(0.2)
                shot("closed")
            except Exception:
                screenshots.append(session.save(f"{session.label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_tabs_case(theme, root, out_dir):
    """Workspace tabs: top strip appears with a second tab, restores page/video, closes and reopens."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-tabs"
    case = dict(name=label, title=f"{theme.capitalize()} horizontal workspace tabs and open-in-new-tab", status="passed",
                duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, with_playlists=True, label=label)
    try:
        with session:
            try:
                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))

                def strip_shown():
                    data = session.capture()
                    return near(session.png(data, 4, 2), palette["PANEL"], 2)

                def strip_hidden():
                    data = session.capture()
                    return near(session.png(data, 4, 2), palette["BG"], 2)

                def accent_in(x0, x1):
                    return count_matching(session.capture(), session.w, session.h,
                                          lambda c: near(c, palette["ACCENT"], 6), x0, 0, x1, 39)

                def is_green(c):
                    return c[1] > 100 and c[1] > c[0] * 1.8 and c[1] > c[2] * 1.8

                def right_green():
                    return count_matching(session.capture(), session.w, session.h,
                                          is_green, int(session.w * 0.48), 40, session.w, min(session.h, 460))

                def first_green_row():
                    data = session.capture()
                    for y in range(80, min(session.h - 40, 520)):
                        count = 0
                        for x in range(8, min(130, int(session.w * 0.45))):
                            if is_green(session.png(data, x, y)):
                                count += 1
                        if count > 45:
                            return y
                    return None

                time.sleep(0.8)
                wait(strip_hidden, timeout=4)
                shot("start")
                session.key("2")
                row_y = wait(first_green_row, timeout=6) + 20
                time.sleep(0.3)
                session.ctrl_click_client(190, row_y)
                wait(lambda: accent_in(190, min(session.w, 370)) > 80, timeout=8)
                wait(lambda: right_green() > 20000, timeout=8)
                shot("new-tab-playing")

                session.key("ctrl+Tab")
                wait(lambda: accent_in(0, 185) > 80, timeout=5)
                wait(lambda: right_green() < 3000, timeout=5)
                shot("history-tab-restored")

                session.key("ctrl+Tab")
                wait(lambda: accent_in(190, min(session.w, 370)) > 80, timeout=5)
                wait(lambda: right_green() > 20000, timeout=8)
                shot("video-tab-restored")

                # All-tabs popover lists both tabs and switches to the first.
                session.click_client(session.w - 58, 19)
                time.sleep(0.35)
                shot("all-tabs")
                session.click_client(session.w - 300, 100)
                wait(lambda: accent_in(0, 185) > 80, timeout=5)
                wait(lambda: right_green() < 3000, timeout=5)
                shot("all-tabs-switched")

                # Mouse close on the inactive second tab leaves one tab and hides the top strip.
                session.click_client(350, 19)
                wait(strip_hidden, timeout=5)
                shot("mouse-closed")

                # Reopen the closed tab: the top strip is back and the video tab is active again.
                session.key("ctrl+shift+t")
                wait(strip_shown, timeout=5)
                wait(lambda: accent_in(190, min(session.w, 370)) > 80, timeout=5)
                wait(lambda: right_green() > 20000, timeout=8)
                shot("reopened")

                # Direct tab clicks switch both ways.
                session.click_client(92, 19)
                wait(lambda: accent_in(0, 185) > 80, timeout=5)
                wait(lambda: right_green() < 3000, timeout=5)
                session.click_client(272, 19)
                wait(lambda: accent_in(190, min(session.w, 370)) > 80, timeout=5)
                wait(lambda: right_green() > 20000, timeout=8)
                shot("mouse-switched")

                # Vim mode keeps C-w for resize; Ctrl+Shift+W closes the active tab.
                session.key("ctrl+shift+w")
                wait(strip_hidden, timeout=5)
                wait(lambda: right_green() < 3000, timeout=5)
                shot("closed")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_column_layout_case(theme, root, out_dir):
    """Video-left/menu-right default, Column layout setting, physical rails and docked picker."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-column-layout"
    case = dict(name=label, title=f"{theme.capitalize()} swapped column layout and Column layout setting",
                status="passed", duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    # No column_layout key: the app default must be Video left.
    session = Session(root, theme, out_dir, True, with_playlists=True, label=label, split=0.45,
                      column_layout=None)
    try:
        with session:
            try:
                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))

                def saved():
                    try:
                        return json.loads((root / "XDG_CONFIG_HOME/gputube/settings.json").read_text())
                    except (OSError, ValueError):
                        return {}

                def divider():
                    return vertical_divider(session, session.capture(), palette["BORDER"])

                def left_right_panes():
                    data = session.capture()
                    return (session.png(data, 20, session.h - 20),
                            session.png(data, session.w - 20, session.h - 20))

                def is_green(c):
                    return c[1] > 100 and c[1] > c[0] * 1.8 and c[1] > c[2] * 1.8

                def green_in(x0, x1, y0=60, y1=420):
                    return count_matching(session.capture(), session.w, session.h, is_green, x0, y0, x1, y1)

                default_divider = int(session.w * 0.55)
                wait(lambda: (lambda p: near(p[0], palette["PANEL"], 2) and near(p[1], palette["BG"], 2))(left_right_panes()), timeout=8)
                count, x = wait(lambda: (lambda c: c if c[0] >= 500 and abs(c[1] - default_divider) <= 12 else None)(divider()), timeout=8)
                assert near(left_right_panes()[0], palette["PANEL"], 2) and near(left_right_panes()[1], palette["BG"], 2), \
                    f"{label}: player should be left and menu right by default"
                # History sits in the right menu column.
                session.key("2")
                red = wait(lambda: bbox(session.capture(), session.w, session.h,
                                        lambda c: abs(c[0] - 204) <= 15 and abs(c[1] - 51) <= 12 and abs(c[2] - 68) <= 12,
                                        default_divider, 90, session.w, session.h), timeout=8)
                assert red and red[4] >= 800, f"{label}: History list missing from the right column ({red})"
                shot("default")

                # B hides physical left (player); Shift+B hides physical right (menu).
                session.key("b")
                wait(lambda: divider()[0] < 100, timeout=8)
                assert near(session.png(session.capture(), 10, session.h - 10), palette["PANEL"], 2), \
                    f"{label}: left player restore rail missing"
                shot("player-hidden")
                session.key("b")
                wait(lambda: (lambda c: c[0] >= 500 and abs(c[1] - default_divider) <= 12)(divider()), timeout=8)
                session.key("shift+b")
                wait(lambda: divider()[0] < 100, timeout=8)
                assert near(session.png(session.capture(), session.w - 10, session.h - 10), palette["PANEL"], 2), \
                    f"{label}: right menu restore rail missing"
                shot("menu-hidden")
                session.key("shift+b")
                wait(lambda: (lambda c: c[0] >= 500 and abs(c[1] - default_divider) <= 12)(divider()), timeout=8)

                # Save picker replaces the right menu column; the left player keeps its width.
                def first_green_row():
                    data = session.capture()
                    for y in range(90, min(session.h - 40, 520)):
                        count = sum(1 for x in range(default_divider + 8, min(default_divider + 130, session.w))
                                    if is_green(session.png(data, x, y)))
                        if count > 45:
                            return y
                    return None

                row_y = wait(first_green_row, timeout=8) + 20
                session.click_client(default_divider + 45, row_y)
                wait(lambda: green_in(20, default_divider - 20) > 12000, timeout=8)
                session.key("ctrl+k")
                time.sleep(0.25)
                for ch in "save to playlist":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.3)
                session.key("Return")
                wait(lambda: near(session.png(session.capture(), session.w - 20, session.h - 20), palette["PANEL"], 2)
                     and count_matching(session.capture(), session.w, session.h,
                                        lambda c: near(c, palette["ACCENT"], 5),
                                        default_divider, 0, session.w, 48) < 40, timeout=8)
                # Player width and divider stay put; no collapsed-menu rail appears.
                wait(lambda: (lambda c: c[0] >= 500 and abs(c[1] - default_divider) <= 12)(divider()), timeout=8)
                assert green_in(20, default_divider - 20) > 12000, f"{label}: player should stay visible beside the picker"
                assert count_matching(session.capture(), session.w, session.h,
                                      lambda c: near(c, palette["BORDER"], 5),
                                      20, 80, 28, session.h - 30) < 300, \
                    f"{label}: no collapsed-menu rail should appear while the picker is open"
                shot("picker")
                session.key("Escape")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            default_divider, 0, session.w, 48) > 40, timeout=8)
                wait(lambda: green_in(20, default_divider - 20) > 12000, timeout=8)
                wait(lambda: (lambda c: c[0] >= 500 and abs(c[1] - default_divider) <= 12)(divider()), timeout=8)

                # Settings -> Appearance -> Column layout switches to Video right and persists.
                session.key("ctrl+k")
                time.sleep(0.25)
                for ch in "column layout":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.3)
                session.key("Return")
                pill = wait(lambda: bbox(session.capture(), session.w, session.h,
                                         lambda c: near(c, palette["ACCENT"], 5),
                                         default_divider + 10, 240, session.w, 280), timeout=8)
                session.click_client(pill[2] + 45, (pill[1] + pill[3]) // 2)  # Video right
                wait(lambda: saved().get("column_layout") == "video_right", timeout=4)
                old_divider = int(session.w * 0.45)
                wait(lambda: (lambda c: c[0] >= 500 and abs(c[1] - old_divider) <= 12)(divider()), timeout=8)
                assert near(session.png(session.capture(), session.w - 20, session.h - 20), palette["PANEL"], 2), \
                    f"{label}: player did not move to the right"
                shot("video-right")

                # Choosing Video left switches back and saves the default.
                pill = wait(lambda: bbox(session.capture(), session.w, session.h,
                                         lambda c: near(c, palette["ACCENT"], 5),
                                         old_divider - 200, 240, old_divider, 280), timeout=8)
                session.click_client(pill[0] - 45, (pill[1] + pill[3]) // 2)  # Video left
                wait(lambda: saved().get("column_layout") == "video_left", timeout=4)
                wait(lambda: (lambda c: c[0] >= 500 and abs(c[1] - default_divider) <= 12)(divider()), timeout=8)
                assert near(session.png(session.capture(), 20, session.h - 20), palette["PANEL"], 2), \
                    f"{label}: player did not move back to the left"
                shot("video-left")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_left_menu_case(theme, root, out_dir):
    """Left menu tabs carry Recommended, Watch later and Up next; Startup tab chooses the default."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-left-menu"
    case = dict(name=label, title=f"{theme.capitalize()} left menu tabs and Startup tab setting",
                status="passed", duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, with_playlists=True, with_channels=True, label=label,
                      split=0.62, screen=(1600, 900), subscriptions=True, recommendations=True,
                      watch_later_tab=True, startup_tab="up_next", offline=True)
    try:
        with session:
            try:
                left_w = int(session.w * 0.62)
                time.sleep(0.8)
                # The fixture's Startup tab is Up next: its first row (the yellow queued video) is
                # at the top of the left column, unlike History's green first row.
                box = wait(lambda: bbox(session.capture(), session.w, session.h,
                                        lambda c: abs(c[0] - c[1]) <= 20 and c[0] - c[2] >= 25 and 70 <= c[0] <= 245,
                                        0, 60, left_w, 210), timeout=8)
                assert box and box[4] >= 800, f"{label}: Up next did not open from Startup tab ({box})"
                screenshots.append(session.save(f"{label}-menu.png"))

                # Tabs in order: Recommended(1), Subscriptions(2), Playlists(3), History(4),
                # Watch later(5), Up next(6), Settings(7).
                session.key("5")
                time.sleep(0.4)
                screenshots.append(session.save(f"{label}-watch-later.png"))
                session.key("7")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            4, 98, 82, 124) >= 300, timeout=8)
                time.sleep(0.25)
                screenshots.append(session.save(f"{label}-startup-setting.png"))
                pill = bbox(session.capture(), session.w, session.h,
                            lambda c: near(c, palette["ACCENT"], 5), 0, 128, left_w, 225)
                assert pill and pill[4] >= 200, f"{label}: selected Startup tab option missing ({pill})"
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_recs_filters_case(theme, root, out_dir):
    """Signed-in Recommended: YouTube filter chips, per-chip pagination and the local filter box."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-recs-filters"
    case = dict(name=label, title=f"{theme.capitalize()} Recommended filter chips and local search",
                status="passed", duration_ms=0, screenshots=screenshots, video=None, video_preview=None)

    def video(i, title, channel, duration, views):
        return dict(id=f"r{i:010d}", title=title, channel=channel, duration=float(duration), views=views, short=False, live=False)

    videos = [
        video(1, "Partial One — a very long title about UI states and readable video rows", "Channel A", 180, 12000),
        video(2, "Finished Two", "Channel B", 240, 50000),
        video(3, "Partial Three", "Channel C", 300, 800),
        video(4, "Finished Four", "Channel D", 90, 90000),
    ]
    extras = [video(i, f"Extra {i}", "Channel X", 120, 1000) for i in range(5, 17)]
    more = [video(20 + i, f"Next page {i}", "Channel Y", 200, 2000) for i in range(8)]
    more2 = video(40, "After the queue", "Channel Z", 210, 3000)
    shelf_a = video(30, "Shelf first", "Channel S", 100, 500)
    shelf_b = video(31, "Shelf next", "Channel S", 110, 600)
    all_videos = [videos[0], videos[1], *extras]
    recs_thumbs = [(videos[i]["id"], color) for i, color in enumerate(("0x33cc55", "0xcc3344", "0x3366cc", "0xcccc44"))]
    recs_thumbs += [(v["id"], "0x33cc55" if i % 2 == 0 else "0xcc3344") for i, v in enumerate(extras)]
    recs_thumbs += [(v["id"], "0xff00ff") for v in more]
    recs_thumbs += [(more2["id"], "0x00cccc"), (shelf_a["id"], "0x00cccc"), (shelf_b["id"], "0xff8800")]

    def chips(selected):
        return [
            {"label": "All", "selected": selected == 0},
            {"label": "From this series", "params": "series", "selected": selected == 1},
            {"label": "From Channel A", "params": "channel-a", "selected": selected == 2},
            {"label": "Related", "token": "related", "selected": selected == 3},
            {"label": "Shelf", "shelf": {"videos": [shelf_a], "next": "shelf-more"}, "selected": selected == 4},
        ]

    fixture = {"pages": {
        "all": {"videos": all_videos, "next": "all-more", "chips": chips(0)},
        "all-more": {"videos": more, "more": ["all-more-dup"], "chips": chips(0)},
        # A page whose videos are all already shown still advances to the next token.
        "all-more-dup": {"videos": [videos[0], videos[1]], "more": ["all-more-2"]},
        "all-more-2": {"videos": [more2]},
        "series": {"videos": [videos[2]], "chips": chips(1)},
        "channel-a": {"videos": [videos[2]], "next": "channel-a-more", "chips": chips(2)},
        "channel-a-more": {"videos": [videos[3]]},
        "related": {"videos": [videos[0]], "chips": chips(3)},
        "shelf-more": {"videos": [shelf_b]},
    }}
    session = Session(root, theme, out_dir, True, label=label, recommendations=True,
                      signed_in=True, recs_fixture=fixture, recs_thumbs=recs_thumbs, offline=True,
                      history=False, posted={v["id"]: "Dec 20, 2026" for v in videos + extras + more + [more2, shelf_a, shelf_b]})
    try:
        with session:
            try:
                lw = int(session.w * 0.45)

                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))

                def is_green(c):
                    return c[1] > 150 and c[1] > c[0] * 1.8 and c[1] > c[2] * 1.8

                def is_red(c):
                    return c[0] > 150 and c[0] > c[1] * 1.8 and c[0] > c[2] * 1.5

                def is_blue(c):
                    return c[2] > 150 and c[2] > c[0] * 1.8 and c[2] > c[1] * 1.2

                def is_yellow(c):
                    return c[0] > 150 and c[1] > 150 and c[2] < c[0] * 0.7

                def is_magenta(c):
                    return c[0] > 150 and c[2] > 150 and c[1] < 80

                def is_cyan(c):
                    return c[1] > 150 and c[2] > 150 and c[0] < 80

                def is_orange(c):
                    return c[0] > 200 and 80 < c[1] < 180 and c[2] < 80

                def seen(pred):
                    return count_matching(session.capture(), session.w, session.h, pred, 0, 120, lw - 4, session.h) >= 600

                def chip_spans(data):
                    ys = range(96, 124)
                    spans, start, gap, flags = [], None, 0, []
                    for x in range(0, lw - 2):
                        active = any(near(session.png(data, x, y), palette["ACCENT"], 6) for y in ys)
                        hover = any(near(session.png(data, x, y), palette["HOVER"], 3) for y in ys)
                        flags.append(active)
                        if active or hover:
                            if start is None:
                                start = x
                            gap = 0
                        elif start is not None:
                            gap += 1
                            if gap > 2:
                                end = x - gap
                                if end - start >= 20:
                                    spans.append((start, end, any(flags[start:end + 1])))
                                start, gap = None, 0
                    if start is not None and len(flags) - start >= 20:
                        spans.append((start, len(flags) - 1, any(flags[start:])))
                    return spans

                def chip_row(active=None):
                    # Move clear of the chips so hover opacity cannot hide the active fill, and
                    # poll until the row has painted four chips with one active chip.
                    session.move_client(session.w - 20, 300)

                    def good():
                        spans = chip_spans(session.capture())
                        if len(spans) != 5:
                            return None
                        actives = [i for i, s in enumerate(spans) if s[2]]
                        if active is not None and actives != [active]:
                            return None
                        return spans if len(actives) == 1 else None

                    return wait(good, timeout=4)

                def click_chip(index):
                    spans = chip_row()
                    session.click_client((spans[index][0] + spans[index][1]) // 2, 110)

                def open_chips():
                    session.click_client(lw - 27, 65)
                    return chip_row(0)

                def close_chips():
                    session.click_client(lw - 27, 65)
                    wait(lambda: len(chip_spans(session.capture())) == 0, timeout=4)

                # The signed-in home page opens on All with its two rows and closed chips panel.
                wait(lambda: seen(is_green) and seen(is_red), timeout=8)
                assert len(chip_spans(session.capture())) == 0, f"{label}: chips panel should start closed"
                spans = open_chips()
                assert spans[0][2] and not any(s[2] for s in spans[1:]), \
                    f"{label}: All should be the active chip ({spans})"
                shot("all")

                # The local filter box narrows Recommended as you type; its × clears it.
                session.key("ctrl+f")
                session.type_text("Partial")
                wait(lambda: seen(is_green) and not seen(is_red), timeout=5)
                shot("filtered")
                session.click_client(lw - 62, 65)
                wait(lambda: seen(is_green) and seen(is_red), timeout=5)
                # Escape clears it too (and closes the panel).
                session.key("ctrl+f")
                session.type_text("Finished")
                wait(lambda: seen(is_red) and not seen(is_green), timeout=5)
                session.key("Escape")
                wait(lambda: seen(is_green) and seen(is_red), timeout=5)
                open_chips()

                # A chip with browse params replaces the list and paginates inside the chip.
                click_chip(2)
                wait(lambda: seen(is_blue) and not seen(is_green) and not seen(is_red), timeout=8)
                wait(lambda: seen(is_yellow), timeout=8)
                spans = chip_row(2)
                assert spans[2][2] and not any(s[2] for s in spans[:2] + spans[3:]), \
                    f"{label}: From Channel A should be active ({spans})"
                shot("channel-a")

                # A chip with a continuation token replaces the previous chip's results.
                click_chip(3)
                wait(lambda: seen(is_green) and not seen(is_blue) and not seen(is_yellow) and not seen(is_red), timeout=8)
                spans = chip_row(3)
                assert spans[3][2] and not any(s[2] for s in spans[:3] + spans[4:]), f"{label}: Related should be active ({spans})"
                shot("related")

                # A TV-style shelf chip shows its loaded shelf videos and continues its own token.
                click_chip(4)
                wait(lambda: seen(is_cyan) and seen(is_orange), timeout=8)
                spans = chip_row(4)
                assert spans[4][2] and not any(s[2] for s in spans[:4]), f"{label}: Shelf should be active ({spans})"
                shot("shelf")

                # The reset cross clears the selected chip back to All and closes the panel.
                session.click_client(lw - 27, 65)
                wait(lambda: seen(is_green) and seen(is_red), timeout=8)
                spans = open_chips()
                assert spans[0][2] and not any(s[2] for s in spans[1:]), f"{label}: reset should return to All ({spans})"
                close_chips()

                # All restores the unfiltered feed; scrolling to the bottom loads its next page.
                wait(lambda: seen(is_green) and seen(is_red), timeout=8)
                assert not seen(is_magenta), f"{label}: next page loaded before scrolling"
                sp.run(["xdotool", "mousemove", str(session.x + 200), str(session.y + 500),
                        "click", "--repeat", "50", "--delay", "10", "5"], env=session.env, check=True, timeout=10)
                wait(lambda: seen(is_magenta), timeout=8)
                sp.run(["xdotool", "mousemove", str(session.x + 200), str(session.y + 500),
                        "click", "--repeat", "60", "--delay", "10", "5"], env=session.env, check=True, timeout=10)
                wait(lambda: seen(is_cyan), timeout=8)
                shot("all-restored")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_comments_case(theme, root, out_dir):
    """Comments: react, post comment/reply, sort, load more comments and expand/collapse replies."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-comments"
    case = dict(name=label, title=f"{theme.capitalize()} nested comment threads", status="passed",
                duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, label=label, with_comments=True)
    try:
        with session:
            try:
                left_w = int(session.w * 0.45)
                # The player pane takes 45% of the area under the 30 px window bar; calibrate
                # fixed y coordinates when the test window is shorter than the 876 px baseline.
                shift = round((session.h - 30) * 0.45) - round((876 - 30) * 0.45)
                def Y(y):
                    return round(y + shift)

                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))

                def accent(y0, y1, x0=left_w + 10, x1=None):
                    return count_matching(session.capture(), session.w, session.h,
                                          lambda c: near(c, palette["ACCENT"], 5),
                                          x0, y0, session.w - 5 if x1 is None else x1, y1)

                def header_accent():
                    return accent(Y(470), Y(525))

                def body_accent():
                    return accent(Y(525), session.h - 10)

                def selected_row():
                    d = session.capture()
                    b = bbox(d, session.w, session.h, lambda c: near(c, palette["SELECTED"], 1),
                             0, 0, left_w, session.h)
                    return b if b else None

                time.sleep(0.8)
                b = wait(selected_row, timeout=8)
                row_y = (b[1] + b[3]) // 2
                session.click_client(60, row_y)
                time.sleep(0.8)
                # Header tabs are History, Up next and Settings; lower tabs are Description and Comments.
                session.key("5")
                base = wait(lambda: body_accent() if header_accent() > 300 and body_accent() > 200 else None, timeout=8)
                time.sleep(0.25)
                shot("initial")

                # Like/dislike write the fixture's performCommentAction tokens and toggle
                # optimistically: unlike, like, dislike, undislike.
                writes_file = root / "comments-writes.jsonl"
                def writes():
                    try:
                        return [json.loads(line) for line in writes_file.read_text().splitlines() if line.strip()]
                    except (OSError, ValueError):
                        return []
                for action, (x, y) in (("unlike-a", (730, Y(645))), ("like-a", (730, Y(645))),
                                       ("dislike-a", (764, Y(645))), ("undislike-a", (764, Y(645)))):
                    before = len(writes())
                    session.click_client(x, y)
                    wait(lambda: len(writes()) > before, timeout=8)
                    got = writes()[before]
                    assert got["kind"] == "perform_comment_action" and got["actions"] == [action], \
                        f"{theme}: reaction {action} wrote {got}"
                    time.sleep(0.6)
                shot("reactions")

                # Top-level composer posts createComment with the page token and clears the draft.
                def typed_in(x0, y0, x1, y1):
                    return count_matching(session.capture(), session.w, session.h,
                                          lambda c: near(c, palette["TEXT"], 12), x0, y0, x1, y1)
                session.click_client(850, Y(551))
                session.type_text("Hello from UI")
                wait(lambda: typed_in(620, Y(538), 1150, Y(564)) > 30, timeout=5)
                shot("comment-draft")
                before = len(writes())
                session.click_client(1222, Y(551))
                wait(lambda: len(writes()) > before, timeout=8)
                got = writes()[before]
                assert got["kind"] == "create_comment" and got["params"] == "comment-create" \
                    and got["text"] == "Hello from UI", f"{theme}: top-level write {got}"
                wait(lambda: body_accent() > 200 and typed_in(620, Y(538), 1150, Y(564)) < 30, timeout=8)
                shot("comment-posted")

                # Reply opens inline on the pinned comment, posts with its reply token, and reloads.
                session.click_client(810, Y(645))
                session.type_text("Reply from UI")
                wait(lambda: typed_in(640, Y(700), 1120, Y(724)) > 30, timeout=5)
                shot("reply-draft")
                before = len(writes())
                session.click_client(1235, Y(711))
                wait(lambda: len(writes()) > before, timeout=8)
                got = writes()[before]
                assert got["kind"] == "create_comment_reply" and got["params"] == "reply-params-a" \
                    and got["text"] == "Reply from UI", f"{theme}: reply write {got}"
                wait(lambda: body_accent() > 200, timeout=8)
                time.sleep(0.3)
                shot("reply-posted")

                # Expand replies: first nested reply adds its creator badge.
                session.click_client(681, Y(677))
                after_expand = wait(lambda: body_accent() if body_accent() > base + 200 else None, timeout=8)
                shot("replies")

                # Load more replies appends the second nested reply from its continuation token.
                session.click_client(711, Y(769))
                after_replies = wait(lambda: body_accent() if body_accent() > after_expand + 200 else None, timeout=8)
                shot("more-replies")

                # Hide replies collapses the nested rows; the loaded replies stay in state.
                session.click_client(686, Y(840))
                hidden = wait(lambda: body_accent() if body_accent() < after_expand - 200 else None, timeout=5)
                assert hidden < after_replies, f"{theme}: Hide replies left nested rows visible"
                shot("replies-hidden")

                # Load more top-level comments adds the third thread's creator badge.
                session.click_client(927, Y(812))
                after_more = wait(lambda: body_accent() if body_accent() > hidden + 200 else None, timeout=8)
                shot("more-comments")

                # Expanding again restores both already-loaded replies without losing the thread.
                session.click_client(681, Y(677))
                # The third thread may scroll below the fold, so check the reply creator badge.
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            left_w + 100, Y(660), session.w - 40, Y(705)) >= 150, timeout=5)
                shot("reopened-replies")

                # Newest sort replaces the list with the fixture's newest comment and moves the
                # selected accent sort chip; its author has no creator badge, so body accent drops.
                session.click_client(1228, Y(503))
                session.move_client(60, 300)
                wait(lambda: header_accent() > 300 and body_accent() < 100, timeout=8)
                shot("sorted-newest")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_comments_readonly_case(theme, root, out_dir):
    """Comments without cookie login: read threads, show the cookie note, hide the composer."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-comments-readonly"
    case = dict(name=label, title=f"{theme.capitalize()} comments without cookie login", status="passed",
                duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, label=label, with_comments=True, comments_cookie=False)
    try:
        with session:
            try:
                left_w = int(session.w * 0.45)
                shift = round((session.h - 30) * 0.45) - round((876 - 30) * 0.45)
                def Y(y):
                    return round(y + shift)
                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))
                time.sleep(0.8)
                def selected_row():
                    d = session.capture()
                    b = bbox(d, session.w, session.h, lambda c: near(c, palette["SELECTED"], 1),
                             0, 0, left_w, session.h)
                    return b if b else None
                b = wait(selected_row, timeout=8)
                session.click_client(60, (b[1] + b[3]) // 2)
                time.sleep(0.8)
                session.key("5")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            left_w + 10, Y(525), session.w - 5, session.h - 10) > 200, timeout=8)
                time.sleep(0.25)
                shot("readonly")
                data = session.capture()
                note = count_matching(data, session.w, session.h,
                                      lambda c: near(c, palette["MUTED"], 12),
                                      left_w + 10, Y(493), session.w - 5, Y(512))
                assert note > 60, f"{theme}: browser-cookie note missing ({note} px)"
                composer = count_matching(data, session.w, session.h,
                                          lambda c: near(c, palette["HOVER"], 1),
                                          left_w + 20, Y(532), session.w - 5, Y(568))
                assert composer < 100, f"{theme}: comment composer shown without cookie login ({composer} px)"
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_downloads_case(theme, root, out_dir):
    """Downloads manager: batch queue, progress, cancel/retry and completed library at narrow width."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-downloads"
    case = dict(name=label, title=f"{theme.capitalize()} download queue, batch downloads and manager (narrow)",
                status="passed", duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, label=label, with_downloads=True, screen=(1120, 760))
    try:
        with session:
            try:
                def downloaded_files():
                    return sorted((root / "HOME/Downloads").glob("**/fixture-*.mp4"))

                def downloaded_audio():
                    return sorted((root / "HOME/Downloads").glob("**/fixture-*.m4a"))

                def library_entries():
                    p = root / "XDG_DATA_HOME/gputube/downloads.json"
                    try:
                        return json.loads(p.read_text())
                    except (FileNotFoundError, json.JSONDecodeError):
                        return []

                def toast_visible():
                    data = session.capture()
                    return count_matching(data, session.w, session.h,
                                          lambda c: near(c, palette["ACCENT"], 8),
                                          int(session.w * 0.55), session.h - 110, session.w, session.h) >= 80

                def progress_visible(lw):
                    data = session.capture()
                    return count_matching(data, session.w, session.h,
                                          lambda c: near(c, palette["ACCENT_TEXT"], 12),
                                          8, 90, lw - 2, 380) >= 60

                def modal_visible():
                    data = session.capture()
                    r, g, b = session.png(data, session.w - 20, 100)
                    return r + g + b <= sum(palette["PANEL"]) * 0.65

                def confirm_dialog():
                    wait(modal_visible, timeout=4)
                    for y in (425, 435, 415, 445, 405, 455):
                        session.click_client(410, y)
                        time.sleep(0.15)
                        if not modal_visible():
                            return

                def click_menu_row(index):
                    # Find clickable rows by their hover color; menu row positions vary by settings.
                    x = 420

                    def hovered_band(y):
                        session.move_client(x, y)
                        time.sleep(0.12)
                        data = session.capture()

                        def row(yy):
                            r, g, b = session.png(data, x, yy)
                            return near((r, g, b), palette["BORDER"], 6)

                        if not row(y):
                            return None
                        top = bottom = y
                        while top > 0 and row(top - 1):
                            top -= 1
                        while bottom + 1 < session.h and row(bottom + 1):
                            bottom += 1
                        return (top, bottom) if bottom - top >= 12 else None

                    bands, y = [], 70
                    while len(bands) <= index and y < 520:
                        band = hovered_band(y)
                        if band:
                            bands.append(band)
                            y = band[1] + 8
                        else:
                            y += 6
                    assert len(bands) > index, f"{label}: video menu rows not found ({len(bands)})"
                    session.click_client(x, (bands[index][0] + bands[index][1]) // 2)

                def delete_download_from_menu():
                    session.right_click(150, 110)
                    time.sleep(0.4)
                    # Download audio only, Remove from list, then Delete downloaded file.
                    click_menu_row(5)

                def open_actions():
                    # The compact bar keeps actions in a toggle panel; find the chips by color.
                    # Park the pointer clear of the panel so hover tooltips don't cover it.
                    session.move_client(session.w - 20, 40)
                    time.sleep(0.15)

                    def chips(data):
                        covered = [any(near(session.png(data, x, y), palette["HOVER"], 3) for y in range(96, 128))
                                   for x in range(0, lw - 2)]
                        spans, start, gap = [], None, 0
                        for x, on in enumerate(covered):
                            if on:
                                if start is None:
                                    start = x
                                gap = 0
                            elif start is not None:
                                gap += 1
                                if gap > 2:
                                    if x - gap - start >= 20:
                                        spans.append((start, x - gap - 1))
                                    start, gap = None, 0
                        if start is not None and len(covered) - start >= 20:
                            spans.append((start, len(covered) - 1))
                        return [((a + b) // 2, 112) for a, b in spans]

                    def panel_open():
                        return near(session.png(session.capture(), lw - 20, 100), palette["PANEL"], 2)

                    if not panel_open():
                        session.click_client(lw - 27, 64)
                        session.move_client(session.w - 20, 40)
                        wait(panel_open, timeout=4)
                    time.sleep(0.15)
                    return chips(session.capture())

                def click_action(index):
                    points = open_actions()
                    assert len(points) > index, f"{label}: download action {index} missing ({points})"
                    session.click_client(*points[index])

                time.sleep(0.8)
                lw = int(session.w * 0.45)
                session.right_click(150, 153)  # Download Playlist in the playlist context menu
                time.sleep(0.4)
                screenshots.append(session.save(f"{label}-playlist-menu.png"))
                session.click_client(210, 227)  # Download playlist
                wait(toast_visible, timeout=4)
                session.key("3")  # Downloads tab appears after the queue starts
                wait(lambda: progress_visible(lw), timeout=4)
                time.sleep(0.25)
                screenshots.append(session.save(f"{label}-queue.png"))

                # Cancel the first active job; the queued third job starts in its place.
                session.click_client(lw - 23, 187)
                wait(lambda: any("bbbbbbbbbbb" in p.name for p in downloaded_files()), timeout=8)
                files = downloaded_files()
                assert not any("aaaaaaaaaaa" in p.name for p in files), f"{label}: cancelled job still wrote a file"
                screenshots.append(session.save(f"{label}-cancelled.png"))

                # Retry the cancelled job and let the whole batch finish.
                session.click_client(lw - 48, 187)
                wait(lambda: len(downloaded_files()) == 3 and len(library_entries()) == 3, timeout=16)
                assert all(p.parent.name == "Download Playlist" for p in downloaded_files()), \
                    f"{label}: batch downloads were not saved in the playlist folder"
                time.sleep(0.3)
                screenshots.append(session.save(f"{label}-completed.png"))

                # Completed video downloads carry LOCAL on their thumbnails in other lists too.
                session.key("2")  # History
                time.sleep(0.5)
                screenshots.append(session.save(f"{label}-history-video-local.png"))
                session.key("3")  # Back to Downloads
                time.sleep(0.4)

                # Triggering the same batch again skips downloaded videos and adds no jobs.
                session.key("1")
                time.sleep(0.4)
                session.click_client(40, 64)  # back to the Playlists list
                time.sleep(0.4)
                session.click_client(150, 153)
                time.sleep(0.5)
                session.click_client(lw - 92, 64)  # Download all
                wait(toast_visible, timeout=4)
                time.sleep(0.4)
                assert len(downloaded_files()) == 3 and len(library_entries()) == 3, \
                    f"{label}: duplicate batch changed completed downloads"
                screenshots.append(session.save(f"{label}-duplicate.png"))

                # Delete asks for Yes/No confirmation; Esc keeps the file, Yes removes it.
                session.key("3")
                time.sleep(0.5)
                delete_download_from_menu()
                wait(modal_visible, timeout=4)
                assert len(downloaded_files()) == 3, f"{label}: delete row removed file before confirmation"
                session.key("Escape")
                wait(lambda: not modal_visible(), timeout=4)
                assert len(downloaded_files()) == 3, f"{label}: Esc still deleted the file"
                delete_download_from_menu()
                confirm_dialog()
                wait(lambda: len(downloaded_files()) == 2 and len(library_entries()) == 2, timeout=4)
                screenshots.append(session.save(f"{label}-deleted.png"))

                # Ctrl+click selects a download; Remove 1 from list forgets only the entry.
                session.ctrl_click_client(150, 110)
                time.sleep(0.4)
                screenshots.append(session.save(f"{label}-selected.png"))
                click_action(0)  # Remove 1 from list
                wait(lambda: len(library_entries()) == 1, timeout=4)
                assert len(downloaded_files()) == 2, f"{label}: Remove from list deleted a file"
                screenshots.append(session.save(f"{label}-removed-from-list.png"))

                # Clear list is non-destructive: Esc cancels, Clear list removes entries but keeps files.
                click_action(0)  # Clear list
                wait(modal_visible, timeout=4)
                assert len(downloaded_files()) == 2, f"{label}: Clear list removed a file before confirmation"
                session.key("Escape")
                wait(lambda: not modal_visible(), timeout=4)
                assert len(library_entries()) == 1, f"{label}: Esc cleared the download list"
                click_action(0)  # Clear list
                wait(modal_visible, timeout=4)
                screenshots.append(session.save(f"{label}-clear-list-prompt.png"))
                confirm_dialog()
                wait(lambda: len(library_entries()) == 0, timeout=4)
                assert len(downloaded_files()) == 2, f"{label}: Clear list deleted downloaded files"
                screenshots.append(session.save(f"{label}-cleared-list.png"))
                for p in downloaded_files():
                    p.unlink()

                # Single-video Download audio only: fifth menu row saves an m4a directly in Downloads.
                session.key("1")
                time.sleep(0.4)
                session.right_click(150, 164)
                time.sleep(0.4)
                click_menu_row(4)
                wait(lambda: len(downloaded_audio()) == 1 and len(library_entries()) == 1, timeout=10)
                assert downloaded_audio()[0].parent.name == "Downloads", \
                    f"{label}: single audio download was not saved in Downloads"
                assert str(library_entries()[0].get("path", "")).endswith(".m4a"), \
                    f"{label}: single audio download was not m4a"
                session.key("3")
                time.sleep(0.4)
                session.ctrl_click_client(150, 110)
                time.sleep(0.4)
                click_action(1)  # Delete 1 file
                wait(modal_visible, timeout=4)
                assert len(downloaded_audio()) == 1, f"{label}: selection delete removed file before confirmation"
                confirm_dialog()
                wait(lambda: len(downloaded_audio()) == 0 and len(library_entries()) == 0, timeout=4)

                # Audio-only for a playlist: the header music button saves m4a files in the folder.
                session.key("1")
                time.sleep(0.4)
                session.click_client(lw - 124, 64)  # Download audio only
                wait(toast_visible, timeout=4)
                session.key("3")
                time.sleep(0.4)
                screenshots.append(session.save(f"{label}-audio-queue.png"))
                wait(lambda: len(downloaded_audio()) == 3 and len(library_entries()) == 3, timeout=16)
                assert all(p.parent.name == "Download Playlist" for p in downloaded_audio()), \
                    f"{label}: audio batch was not saved in the playlist folder"
                assert all(str(entry.get("path", "")).endswith(".m4a") for entry in library_entries()), \
                    f"{label}: audio downloads were not saved as m4a"
                assert not downloaded_files(), f"{label}: audio-only download wrote video files"
                screenshots.append(session.save(f"{label}-audio-completed.png"))

                # Audio-only downloads leave History's video rows without a video LOCAL badge.
                session.key("2")  # History
                time.sleep(0.5)
                screenshots.append(session.save(f"{label}-history-local.png"))

                # Selected rows' context menu deletes the whole selection after a count confirmation.
                session.key("3")  # Back to Downloads
                time.sleep(0.4)
                session.ctrl_click_client(150, 110)
                session.ctrl_click_client(150, 166)
                time.sleep(0.4)
                screenshots.append(session.save(f"{label}-audio-selected.png"))
                session.right_click(150, 110)
                time.sleep(0.4)
                click_menu_row(5)  # Delete 2 downloaded files
                wait(modal_visible, timeout=4)
                assert len(downloaded_audio()) == 3, f"{label}: multi delete removed files before confirmation"
                screenshots.append(session.save(f"{label}-multi-delete-prompt.png"))
                confirm_dialog()
                wait(lambda: len(downloaded_audio()) == 1 and len(library_entries()) == 1, timeout=4)

                # Delete all files removes the remaining download after confirmation.
                click_action(1)  # Delete all files
                wait(modal_visible, timeout=4)
                assert len(downloaded_audio()) == 1, f"{label}: Delete all files removed file before confirmation"
                confirm_dialog()
                wait(lambda: len(downloaded_audio()) == 0 and len(library_entries()) == 0, timeout=4)
                screenshots.append(session.save(f"{label}-delete-all-done.png"))
            except Exception as e:
                case["status"] = "failed"
                case["error"] = f"{type(e).__name__}: {e}"
                try:
                    screenshots.append(session.save(f"{label}-failed.png"))
                except Exception:
                    pass
    except Exception as e:
        if case["status"] == "passed":
            case["status"] = "failed"
            case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_side_picker_case(theme, root, out_dir):
    """Wide pickers replace the menu column in place, keep the player column fixed, and restore on close."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-side-picker"
    case = dict(name=label, title=f"{theme.capitalize()} side picker replaces the menu column", status="passed",
                duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, with_playlists=True, label=label, reduce_motion=False)
    try:
        with session:
            try:
                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))

                def is_green(c):
                    return c[1] > 100 and c[1] > c[0] * 1.8 and c[1] > c[2] * 1.8

                def first_green_row():
                    data = session.capture()
                    for y in range(80, min(session.h - 40, 520)):
                        count = sum(1 for x in range(8, min(130, int(session.w * 0.45)))
                                    if is_green(session.png(data, x, y)))
                        if count > 45:
                            return y
                    return None

                def green_in(x0, x1, y0=60, y1=420):
                    return count_matching(session.capture(), session.w, session.h, is_green, x0, y0, x1, y1)

                def tab_accent(x1):
                    return count_matching(session.capture(), session.w, session.h,
                                          lambda c: near(c, palette["ACCENT"], 6), 0, 0, x1, 48)

                left_w = int(session.w * 0.45)

                def picker_open(menu_w):
                    # Menu tabs gone and the divider still at the unchanged split: the picker
                    # replaced the menu column, not the quick-jump backdrop showing.
                    return (tab_accent(menu_w) < 40 and
                            count_matching(session.capture(), session.w, session.h,
                                           lambda c: near(c, palette["BORDER"], 5),
                                           menu_w - 4, 80, menu_w + 5, session.h - 30) > 300)

                time.sleep(0.8)
                session.key("2")
                row_y = wait(first_green_row, timeout=6) + 20
                time.sleep(0.3)
                session.click_client(190, row_y)
                wait(lambda: green_in(min(500, session.w // 2), session.w) > 20000, timeout=8)
                shot("start")

                session.key("ctrl+k")
                time.sleep(0.25)
                for ch in "save to playlist":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.3)
                session.key("Return")
                wait(lambda: picker_open(left_w), timeout=6)
                time.sleep(0.2)
                shot("open")
                # The video stays in the unchanged right player column while the picker takes the menu side.
                assert green_in(left_w + 20, session.w) > 12000, \
                    f"{label}: video square should stay visible beside the picker"
                assert tab_accent(left_w) < 40, \
                    f"{label}: menu tabs should be replaced by the picker"
                assert green_in(20, left_w - 20) < 1500, \
                    f"{label}: picker should replace the menu list, not cover the video"
                rail = count_matching(session.capture(), session.w, session.h,
                                      lambda c: near(c, palette["BORDER"], 5),
                                      20, 80, 28, session.h - 30)
                assert rail < 300, f"{label}: no collapsed-menu rail should appear while the picker is open ({rail} px)"

                # Escape closes the picker, restores the menu and leaves the player column unchanged.
                session.key("Escape")
                wait(lambda: tab_accent(left_w) > 80, timeout=5)
                shot("closed")
                assert green_in(left_w + 20, session.w) > 12000, \
                    f"{label}: video should remain visible after closing the picker"

                # Reopening and closing with Escape behaves the same.
                session.key("ctrl+k")
                time.sleep(0.25)
                for ch in "save to playlist":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.3)
                session.key("Return")
                wait(lambda: picker_open(left_w), timeout=6)
                time.sleep(0.2)
                session.key("Escape")
                wait(lambda: tab_accent(left_w) > 80, timeout=5)
                shot("closed-escape")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_vertical_tabs_case(theme, root, out_dir):
    """Vertical auto-hiding rail expands on hover; Ctrl+T keeps tabs in the left sidebar."""
    palette = THEMES[theme]
    screenshots = []
    label = f"{theme}-vertical-tabs"
    case = dict(name=label, title=f"{theme.capitalize()} vertical workspace tabs", status="passed",
                duration_ms=0, screenshots=screenshots, video=None, video_preview=None)
    session = Session(root, theme, out_dir, True, with_playlists=True, label=label,
                      tab_position="left", vertical_tabs="hover")
    try:
        with session:
            try:
                def shot(name):
                    screenshots.append(session.save(f"{label}-{name}.png"))

                def accent(x0, x1):
                    return count_matching(session.capture(), session.w, session.h,
                                          lambda c: near(c, palette["ACCENT"], 6), x0, 0, x1, session.h)

                time.sleep(0.8)
                assert accent(0, 12) < 5, f"{label}: collapsed rail should not show accent"
                shot("collapsed")
                session.move_client(5, session.h // 2)
                wait(lambda: accent(0, 70) > 80, timeout=5)
                time.sleep(0.25)
                shot("expanded-hover")
                session.key("ctrl+t")
                time.sleep(0.8)
                wait(lambda: accent(0, 70) > 80, timeout=5)
                shot("two-tabs-expanded")
                session.move_client(session.w // 2, session.h // 2)
                wait(lambda: accent(0, 12) < 5, timeout=5)
                time.sleep(0.2)
                shot("collapsed-again")

                # Closing back to one tab keeps the vertical strip; switching that single
                # tab's position to Top must keep the horizontal strip reachable too.
                session.key("ctrl+shift+w")
                time.sleep(0.4)
                session.key("ctrl+k")
                time.sleep(0.25)
                for ch in "tab position":
                    session.key("space" if ch == " " else ch)
                time.sleep(0.3)
                session.key("Return")
                time.sleep(0.7)
                session.click_client(322, 340)  # Appearance → Tab position → Top
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 6),
                                            0, 0, 185, 39) > 80, timeout=5)
                time.sleep(0.2)
                shot("top-one-tab")

                # Hidden removes the entire strip.
                session.click_client(535, 340)  # Appearance → Tab position → Hidden
                wait(lambda: near(session.png(session.capture(), 4, 2), palette["BG"], 2), timeout=5)
                time.sleep(0.2)
                shot("hidden-one-tab")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_accent_case(theme, root, out_dir):
    """Settings → Appearance accent swatches apply live, save, and paint the selected fill."""
    palette = THEMES[theme]
    label = f"{theme}-accent"
    screenshots = []
    case = dict(name=label, title=f"{theme.capitalize()} Settings accent color swatches",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)

    def saved():
        try:
            return json.loads((root / "XDG_CONFIG_HOME/gputube/settings.json").read_text())
        except (OSError, ValueError):
            return {}

    session = Session(root, theme, out_dir, False, False, label=label, reduce_motion=True)
    try:
        with session:
            try:
                time.sleep(0.8)
                session.key("3")
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            4, 98, 82, 124) >= 300, timeout=8)
                session.click_client(119, 111)  # Appearance
                session.move_client(session.w - 20, 40)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            86, 98, 154, 124) >= 300, timeout=8)
                time.sleep(0.3)
                screenshots.append(session.save(f"{label}-red.png"))

                def active_pill(color):
                    return count_matching(session.capture(), session.w, session.h,
                                          lambda c: near(c, color, 4), 86, 98, 154, 124) >= 300

                assert active_pill(ACCENT_PRESETS["red"][theme]), f"{label}: default accent not painted"
                session.click_client(171, 528)  # Blue swatch
                wait(lambda: saved().get("accent_color") == "blue", timeout=3)
                wait(lambda: active_pill(ACCENT_PRESETS["blue"][theme]), timeout=4)
                assert not active_pill(ACCENT_PRESETS["red"][theme]), f"{label}: old accent lingered after Blue"
                session.move_client(session.w - 20, 40)
                time.sleep(0.2)
                screenshots.append(session.save(f"{label}-blue.png"))

                session.click_client(74, 528)  # Pink swatch
                wait(lambda: saved().get("accent_color") == "pink", timeout=3)
                wait(lambda: active_pill(ACCENT_PRESETS["pink"][theme]), timeout=4)
                assert not active_pill(ACCENT_PRESETS["blue"][theme]), f"{label}: old accent lingered after Pink"
                session.move_client(session.w - 20, 40)
                time.sleep(0.2)
                screenshots.append(session.save(f"{label}-pink.png"))

                session.key("ctrl+k")
                time.sleep(0.3)
                for ch in "accent":
                    session.key(ch)
                time.sleep(0.3)
                screenshots.append(session.save(f"{label}-quick-jump.png"))
                session.key("Escape")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_accent_narrow_case(theme, root, out_dir):
    """Narrow Settings and search-result panes keep the accent row readable and wrapped."""
    palette = THEMES[theme]
    label = f"{theme}-accent-narrow"
    screenshots = []
    case = dict(name=label, title=f"{theme.capitalize()} narrow Settings accent row and search",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    session = Session(root, theme, out_dir, False, False, label=label, split=0.24, reduce_motion=True)
    try:
        with session:
            try:
                time.sleep(0.8)
                session.key("3")
                time.sleep(0.6)
                left_w = int(session.w * 0.24)
                session.key("ctrl+k")
                time.sleep(0.35)
                for ch in "accent":
                    session.key(ch)
                time.sleep(0.35)
                screenshots.append(session.save(f"{label}-quick-jump.png"))
                session.key("Return")
                time.sleep(0.6)
                session.move_client(session.w - 20, 40)
                time.sleep(0.3)

                def assert_row(name, shot):
                    data = session.capture()
                    screenshots.append(session.save(f"{label}-{shot}.png"))
                    boxes = {}
                    for preset in ("pink", "purple", "blue", "teal", "green", "amber"):
                        color = ACCENT_PRESETS[preset][theme]
                        box = bbox(data, session.w, session.h,
                                   lambda c, col=color: near(c, col, 4), 0, 100, left_w, session.h)
                        assert box and box[4] >= 30, f"{label} {name}: {preset} swatch missing ({box})"
                        boxes[preset] = box
                    for preset, box in boxes.items():
                        assert box[2] < left_w, f"{label} {name}: {preset} swatch overflows narrow pane ({box})"
                    rows = {round(((box[1] + box[3]) / 2) / 20) for box in boxes.values()}
                    assert len(rows) >= 2, f"{label} {name}: swatches did not wrap in narrow pane"
                    swatch_top = min(box[1] for box in boxes.values())
                    label_box = bbox(data, session.w, session.h,
                                     lambda c: near(c, palette["TEXT"], 8),
                                     0, max(0, swatch_top - 90), left_w, max(0, swatch_top - 55))
                    hint_box = bbox(data, session.w, session.h,
                                    lambda c: near(c, palette["MUTED"], 8),
                                    0, max(0, swatch_top - 55), left_w, max(0, swatch_top - 8))
                    assert label_box and label_box[2] - label_box[0] >= 60, \
                        f"{label} {name}: accent label squeezed ({label_box})"
                    assert hint_box and hint_box[2] - hint_box[0] >= 120, \
                        f"{label} {name}: accent hint squeezed ({hint_box})"

                assert_row("appearance", "appearance")

                session.click_client(100, 76)
                for ch in "accent":
                    session.key(ch)
                time.sleep(0.45)
                session.move_client(session.w - 20, 40)
                time.sleep(0.2)
                assert_row("search", "search")
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def startup_log(root):
    try:
        return (root / "app.log").read_text()
    except OSError:
        return ""


def startup_marker_ms(root, name):
    match = re.search(rf"startup {re.escape(name)}: (\d+) ms", startup_log(root))
    return int(match.group(1)) if match else None


def run_gpu_fallback_case(theme, root, out_dir):
    """Opting into the experimental GPU path on software Vulkan falls back cleanly."""
    label = f"{theme}-gpu-fallback"
    screenshots = []
    case = dict(name=label, title=f"{theme.capitalize()} GPU video falls back on software Vulkan",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    session = Session(root, theme, out_dir, True, False, label=label, reduce_motion=True,
                      extra_env={"GPUTUBE_GPU_VIDEO": "1"})
    try:
        with session:
            res = sp.run([str(APP), "status"], env=session.env, capture_output=True, text=True, timeout=10)
            assert res.returncode == 0, f"{label}: status failed: {res.stderr.strip()}"
            assert "video fallback: software Vulkan device" in res.stdout, f"{label}: {res.stdout!r}"
            assert "GPU video unavailable" in startup_log(root), f"{label}: missing fallback log"
            assert "panicked at" not in startup_log(root), f"{label}: app panicked"
            screenshots.append(session.save(f"{label}.png"))
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_startup_case(theme, root, out_dir):
    """Startup timing markers, slow history, and an early navigation key."""
    palette = THEMES[theme]
    label = f"{theme}-startup"
    screenshots = []
    case = dict(name=label, title=f"{theme.capitalize()} startup markers and slow history guard",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    session = Session(root, theme, out_dir, False, False, label=label, slow_history=True, reduce_motion=True)
    try:
        with session:
            try:
                session.key("3")
                wait(lambda: startup_marker_ms(root, "first paint") is not None, timeout=5)
                wait(lambda: startup_marker_ms(root, "first keyboard input") is not None, timeout=5)
                wait(lambda: count_matching(session.capture(), session.w, session.h,
                                            lambda c: near(c, palette["ACCENT"], 5),
                                            4, 98, 82, 124) >= 200, timeout=5)
                assert startup_marker_ms(root, "first usable list") is None, \
                    f"{label}: list marker logged before the slow history arrived"
                screenshots.append(session.save(f"{label}-early-settings.png"))
                session.release_history()
                time.sleep(0.4)
                assert session.proc.poll() is None, f"{label}: app exited after history arrived"
                assert count_matching(session.capture(), session.w, session.h,
                                      lambda c: near(c, palette["ACCENT"], 5),
                                      4, 98, 82, 124) >= 200, \
                    f"{label}: delayed history overwrote early navigation"
                assert startup_marker_ms(root, "first usable list") is None, \
                    f"{label}: list marker logged while Settings was selected"
                session.key("1")
                wait(lambda: startup_marker_ms(root, "first usable list") is not None, timeout=5)
                assert startup_marker_ms(root, "first paint") is not None
                assert startup_marker_ms(root, "first keyboard input") < startup_marker_ms(root, "first usable list"), \
                    f"{label}: keyboard input was not accepted before the list became usable"
                screenshots.append(session.save(f"{label}-history.png"))
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def run_startup_launch_case(theme, root, out_dir):
    """A launch URL is applied while the slow history read is still in flight."""
    label = f"{theme}-startup-launch"
    screenshots = []
    case = dict(name=label, title=f"{theme.capitalize()} launch URL during slow startup history",
                status="passed", duration_ms=0, screenshots=screenshots, video=None)
    url = "https://www.youtube.com/watch?v=aaaaaaaaaaa"
    session = Session(root, theme, out_dir, False, False, label=label, slow_history=True,
                      args=[url], reduce_motion=True)
    try:
        with session:
            try:
                session.key("3")
                wait(lambda: startup_marker_ms(root, "first paint") is not None, timeout=10)
                wait(lambda: startup_marker_ms(root, "first keyboard input") is not None, timeout=10)
                session.release_history()
                time.sleep(0.4)
                assert session.proc.poll() is None, f"{label}: app exited after launch URL/history"
                assert "panicked at" not in startup_log(root), f"{label}: app panicked"
                screenshots.append(session.save(f"{label}-after.png"))
            except Exception:
                screenshots.append(session.save(f"{label}-failed.png"))
                raise
    except Exception as e:
        case["status"] = "failed"
        case["error"] = f"{type(e).__name__}: {e}"
    return case


def main():
    if not APP.exists():
        raise SystemExit(f"app binary not found: {APP} (build first)")
    OUT.mkdir(parents=True, exist_ok=True)
    # Drop stale media from previous runs so the PR comment only points at this run.
    for pattern in ("*.png", "*.mp4", "*.webm", "*.gif", "results.json"):
        for old in OUT.glob(pattern):
            old.unlink()
    results = {"passed": 0, "failed": 0, "cases": []}
    with tempfile.TemporaryDirectory(prefix="gputube-ui-") as tmp:
        for theme in ("dark", "light"):
            for compact in (True, False):
                density = "compact" if compact else "comfortable"
                started = time.monotonic()
                root = Path(tmp) / f"{theme}-{density}"
                root.mkdir()
                case = run_theme(theme, root, OUT, compact)
                case["duration_ms"] = round((time.monotonic() - started) * 1000)
                if case["status"] == "passed":
                    results["passed"] += 1
                    print(f"PASS {case['name']} ({case['duration_ms']} ms)")
                else:
                    results["failed"] += 1
                    print(f"FAIL {case['name']} ({case['duration_ms']} ms): {case['error']}")
                results["cases"].append(case)
        for theme in ("dark", "light"):
            started = time.monotonic()
            root = Path(tmp) / f"{theme}-queue"
            root.mkdir()
            case = run_queue_case(theme, root, OUT)
            case["duration_ms"] = round((time.monotonic() - started) * 1000)
            if case["status"] == "passed":
                results["passed"] += 1
                print(f"PASS {case['name']} ({case['duration_ms']} ms)")
            else:
                results["failed"] += 1
                print(f"FAIL {case['name']} ({case['duration_ms']} ms): {case['error']}")
            results["cases"].append(case)
        for theme in ("dark", "light"):
            for name, runner in (("adaptive", run_adaptive_case), ("cinematic", run_cinematic_case),
                                 ("settings", run_settings_case), ("quick-jump", run_quick_jump_case),
                                 ("tabs", run_tabs_case), ("column-layout", run_column_layout_case),
                                 ("left-menu", run_left_menu_case),
                                 ("recs-filters", run_recs_filters_case),
                                 ("vertical-tabs", run_vertical_tabs_case),
                                 ("side-picker", run_side_picker_case),
                                 ("downloads", run_downloads_case),
                                 ("comments", run_comments_case),
                                 ("comments-readonly", run_comments_readonly_case),
                                 ("accent", run_accent_case),
                                 ("accent-narrow", run_accent_narrow_case),
                                 ("gpu-fallback", run_gpu_fallback_case),
                                 ("startup", run_startup_case),
                                 ("startup-launch", run_startup_launch_case)):
                started = time.monotonic()
                root = Path(tmp) / f"{theme}-{name}"
                root.mkdir()
                case = runner(theme, root, OUT)
                case["duration_ms"] = round((time.monotonic() - started) * 1000)
                if case["status"] == "passed":
                    results["passed"] += 1
                    print(f"PASS {case['name']} ({case['duration_ms']} ms)")
                else:
                    results["failed"] += 1
                    print(f"FAIL {case['name']} ({case['duration_ms']} ms): {case['error']}")
                results["cases"].append(case)
    (OUT / "results.json").write_text(json.dumps(results, indent=2))
    print(f"UI e2e: {results['passed']} passed, {results['failed']} failed")
    if results["failed"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
