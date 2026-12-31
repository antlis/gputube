"""Embedded GPUI playback, seek and fallback using disposable X11 and cache directories."""
from contextlib import ExitStack
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess as sp
import tempfile
import time

from native_sabr import fixture

# TEST_CHAPTERS=1 runs the picker scenario instead, with xdotool on the 1280x900 Xvfb display.
CHAPTERS = os.getenv("TEST_CHAPTERS") == "1"
# TEST_INLINE=1 checks click-to-seek with the hover bar disabled.
INLINE = os.getenv("TEST_INLINE") == "1"
# TEST_WORKSPACES=1 samples the X11 root window across i3 workspace switches.
WORKSPACES = os.getenv("TEST_WORKSPACES") == "1"
GPU = os.getenv("TEST_X11_GPU") == "1"
APP = Path(os.getenv("TEST_APP", "target/debug/gputube")).resolve()
HELPER = Path("target/debug/sabr-probe").resolve()
FORMAT = ("bestvideo[height<=?1080][vcodec!^=av01]+bestaudio/"
          "bestvideo[height<=?1080]+bestaudio/best[height<=?1080]/best")


def wait(check):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(.08)
    raise TimeoutError(check)


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=4)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait()


def seed(cache, video, base):
    def digest(data):
        return hashlib.sha256(data).hexdigest()[:24]

    scope = digest((cache / "network").read_bytes() + bytes(1))
    path = cache / f"{video}-{scope}-{digest(FORMAT.encode())}.json"
    ext, codec = ("mp4", "avc1") if GPU else ("webm", "vp9")
    path.write_text(json.dumps(dict(
        id=video, title="Fixture " + video, live_status="not_live", duration=90,
        url=base+"/v", ext=ext, format_id="1", requested_formats=[
            dict(url=base+"/v", format_id="1", vcodec=codec, acodec="none", ext=ext),
            dict(url=base+"/a", format_id="2", vcodec="none", acodec="aac", ext="mp4")],
        webpage_url="https://www.youtube.com/watch?v="+video)))


class PreviewSheets(BaseHTTPRequestHandler):
    def do_GET(self):
        image = self.server.sheets.get(self.path)
        if image is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(image)))
        self.end_headers()
        self.wfile.write(image)

    def log_message(self, *_):
        pass


class RejectedTrack(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.rejected.set()
        self.send_response(403)
        self.end_headers()

    def log_message(self, *_):
        pass


def exercise_chapters(env, cli, visible):
    def send(*args):
        sp.run(["xdotool", *args], env=env, check=True, timeout=4)

    def click(x, y):
        send("mousemove", str(x), str(y), "click", "1")

    def open_panel():
        wait(visible)
        click(1018, 575)  # Chapters beside Open in browser
        wait(lambda: not visible())

    def thumbnail_colors():
        # Sample the center of each chapter thumbnail, including the second
        # cell of the first sheet and the first cell of the partial sheet.
        pixels = sp.check_output(["import", "-window", "root", "-crop", "1x133+700+179",
                                  "-depth", "8", "rgb:-"], env=env, timeout=4)
        return [tuple(channel > 180 for channel in pixels[i:i+3]) for i in (0, 198, 396)]

    cli("pause")
    wait(lambda: "state: paused" in cli("status"))
    open_panel()
    wait(lambda: thumbnail_colors() == [(False, False, True), (False, True, False), (True, False, False)])
    # The long second title should wrap within its row at this panel width.
    pixels = sp.check_output(["import", "-window", "root", "-crop", "420x54+826+217",
                              "-depth", "8", "gray:-"], env=env, timeout=4)
    ink = [y for y in range(54) if max(pixels[y*420:(y+1)*420]) - min(pixels[y*420:(y+1)*420]) > 50]
    assert ink and ink[-1] - ink[0] > 20, "expected two lines of chapter text"
    # Clearing a query restores all rows and leaves the field ready to type.
    send("type", "final")
    wait(lambda: thumbnail_colors()[0] == (True, False, False))
    click(1244, 123)
    wait(lambda: thumbnail_colors() == [(False, False, True), (False, True, False), (True, False, False)])
    send("type", "mid")
    wait(lambda: thumbnail_colors()[0] == (False, True, False))
    click(1244, 123)
    send("type", "missing")
    send("key", "Return", "Escape")
    wait(visible)
    assert "position: 0:0" in cli("status")
    open_panel()
    send("type", "mid")
    send("key", "Return")
    wait(lambda: "position: 0:30" in cli("status"))
    open_panel()
    send("type", "final")
    wait(lambda: thumbnail_colors()[0] == (True, False, False))
    click(830, 178)  # First filtered row, originally the third chapter
    wait(lambda: "position: 1:00" in cli("status"))
    wait(visible)
    def playlist_row():
        # The local fixture has a single playlist. Look for its title in row one.
        pixels = sp.check_output(["import", "-window", "root", "-crop", "120x34+732+156",
                                  "-depth", "8", "gray:-"], env=env, timeout=4)
        return pixels if max(pixels) - min(pixels) > 50 else None

    # Both pickers reserve the top row for the heading and close button.
    for x in (1018, 828):
        click(x, 575)
        wait(lambda: not visible())
        if x == 828:
            original = wait(playlist_row)
            for query in ("missing", "unknown"):
                send("type", query)
                wait(lambda: playlist_row() != original)
                click(1244, 123)
                wait(lambda: playlist_row() == original)
                assert not visible(), "clearing the playlist filter closed the picker"
        click(1247, 45)
        wait(visible)
    # Narrow the player until the Chapters action must wrap. Click the icon
    # on the last row and verify that it still opens a working picker.
    send("mousemove", "642", "500", "sleep", "0.1", "mousedown", "1",
         "sleep", "0.1", "mousemove", "890", "500", "sleep", "0.2", "mouseup", "1")
    click(923, 575)
    send("type", "mid")
    send("key", "Return")
    wait(lambda: "position: 0:30" in cli("status"))
    print("Chapter previews, narrow layout, wrapping, filtering, seeking and both picker close buttons passed")


def exercise_workspaces(env, cli):
    import ctypes as c

    # Read the sidebar and testsrc2 video in one server snapshot. Spawning
    # ImageMagick for every sample misses flashes lasting just one frame.
    x = c.CDLL("libX11.so.6")
    x.XOpenDisplay.restype = x.XGetImage.restype = c.c_void_p
    display = c.c_void_p(x.XOpenDisplay(env["DISPLAY"].encode()))
    assert display
    root = x.XDefaultRootWindow(display)

    def sample():
        image = c.c_void_p(x.XGetImage(display, root, 30, 120, 1150, 1, -1, 2))
        assert image
        try:
            sidebar = x.XGetPixel(image, 0, 0)
            pixels = [x.XGetPixel(image, i, 0) for i in range(730, 1080, 25)]
            colors = [(p & 255, p >> 8 & 255, p >> 16 & 255) for p in pixels]
            return sidebar, any(max(rgb) - min(rgb) > 150 for rgb in colors)
        finally:
            x.XDestroyImage(image)

    def switch(number):
        sp.run(["i3-msg", "workspace", str(number)], env=env, check=True, timeout=4, stdout=sp.DEVNULL)

    try:
        sidebar, playing = sample()
        assert playing
        for i, delay in enumerate((.15, .5, .25, .6, .2)):
            if i == 3:
                assert "state: playing" in cli("status")
                cli("pause")
                wait(lambda: "state: paused" in cli("status"))
            switch(2)
            wait(lambda: sample()[0] != sidebar)
            time.sleep(delay)
            switch(1)
            deadline = time.monotonic() + 3
            while True:
                left, video = sample()
                assert not video or left == sidebar, "video appeared before the sidebar"
                if video:
                    break
                assert time.monotonic() < deadline, "video did not return"
                time.sleep(.001)
        assert "state: paused" in cli("status")
        print("Workspace switches restored the interface before playing and paused video")
    finally:
        x.XCloseDisplay(display)


def exercise(root, stack):
    def launch(args, **opts):
        p = sp.Popen(args, text=True, **opts)
        stack.callback(stop, p)
        return p

    files = fixture(root, h264=GPU)
    origin = launch([HELPER, "--fixture", *files], stdout=sp.PIPE, stdin=sp.PIPE)
    base = origin.stdout.readline().strip()
    assert base.startswith("http://127.0.0.1:")
    # Exercise sibling discovery exactly as a packaged install, with no helper override.
    app = root / "gputube"
    shutil.copy2(APP, app)
    helper = root / "sabr-probe"
    pidfile = root / "helper.pid"
    pending = root / "pending.pid"
    helper.write_text(f'#!{shutil.which("sh")}\n'
                      f'if [ "$2" = "bbbbbbbbbbb" ]; then echo $$ > {shlex.quote(str(pending))}; exec sleep 20; fi\n'
                      'if [ "$2" = "ccccccccccc" ]; then exit 1; fi\n'
                      f'echo $$ > {shlex.quote(str(pidfile))}\n'
                      f'exec {shlex.join([str(HELPER), "--fixture", *map(str, files)])}\n')
    helper.chmod(0o700)
    env = {k: v for k, v in os.environ.items() if not k.startswith("GPUTUBE_") or k in ("GPUTUBE_LIBMPV", "GPUTUBE_MPV_LOG")}
    for name in ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
                 "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        (root / name).mkdir(mode=0o700)
        env[name] = str(root / name)
    # Only a checked foreground retry may obtain the working track URL.
    resolver = root / "yt-dlp"
    resolver.write_text(f'#!{shutil.which("sh")}\n'
                        f'echo "$*" >> {shlex.quote(str(root / "requests.log"))}\n'
                        'case " $* " in\n'
                        f'  *" --check-formats "*) cat {shlex.quote(str(root / "working.json"))} ;;\n'
                        '  *) exit 1 ;;\n'
                        'esac\n')
    resolver.chmod(0o700)
    env["PATH"] = str(root) + os.pathsep + env["PATH"]
    env.pop("WAYLAND_DISPLAY", None)
    env.update(GPUTUBE_TIMING="1",
               LIBGL_ALWAYS_SOFTWARE="1", DBUS_SESSION_BUS_ADDRESS="disabled:",
               I3SOCK=str(root / "i3.sock"))
    folder = root / "XDG_CONFIG_HOME/gputube"
    folder.mkdir()
    (folder / "settings.json").write_text(json.dumps(dict(
        welcome_seen=True, local_only=True, prefetch=False, native_sabr=not CHAPTERS, video_controls=not INLINE,
        mpv_args="--ao=null" if GPU else "--ao=null --vo=x11", hwdec=GPU)))
    x = launch(["Xvfb", "-displayfd", "1", "-screen", "0", "1280x900x24",
                "-nolisten", "tcp"], stdout=sp.PIPE, stderr=sp.DEVNULL)
    display = x.stdout.readline().strip()
    if not display.isdigit():
        raise RuntimeError("Xvfb failed")
    env["DISPLAY"] = ":" + display
    conf = root / "i3.conf"
    conf.write_text("font pango:monospace 10\nfocus_follows_mouse no\n")
    launch(["i3", "-c", conf], env=env, stdout=sp.DEVNULL)
    wait(Path(env["I3SOCK"]).exists)
    log = root / "app.log"
    out = stack.enter_context(log.open("w"))
    proc = launch([app], env=env, stdout=out, stderr=out)
    sock = root / "XDG_RUNTIME_DIR/gputube.sock"
    wait(sock.exists)

    def cli(*args):
        if proc.poll() is not None or not sock.exists():
            raise RuntimeError("app exited")
        return sp.run([app, *args], capture_output=True, env=env, timeout=6,
                      check=True, text=True).stdout.strip()

    def visible():
        # testsrc2 fills much of the surface with highly saturated primary colours.
        data = sp.check_output(["import", "-window", "root", "-resize", "80x60!",
                                "-depth", "8", "rgb:-"], env=env, timeout=4)
        return sum(max(rgb)-min(rgb) > 160 for rgb in zip(*[iter(data)]*3)) > (300 if INLINE else 500)

    video = "abcdefghijk"
    cache = root / "XDG_CACHE_HOME/gputube"
    seed(cache / "ytdl", video, base)
    # A missing first preview must not block later sheets or keep a worker asleep.
    previews = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), PreviewSheets))
    def sheet(source):
        return sp.check_output(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", source,
                                "-frames:v", "1", "-f", "mjpeg", "-"])

    previews.sheets = {"/second": sheet("color=red:s=160x90")}
    if CHAPTERS:
        # A blue frame above a green one, followed by a partial sheet in red.
        previews.sheets["/first"] = sheet("color=blue:s=160x180,drawbox=y=90:w=160:h=90:c=lime:t=fill")
    threading.Thread(target=previews.serve_forever, daemon=True).start()
    stack.callback(previews.shutdown)
    answer = next((cache / "ytdl").glob(f"{video}-*.json"))
    info = json.loads(answer.read_text())
    if CHAPTERS:
        info["title"] = ("A long video title that wraps below the heading in the Chapters and Save to playlist "
                         "panels without getting clipped by the close button")
        info["chapters"] = [dict(start_time=t, end_time=t + 30, title=name)
                            for t, name in [(0, "Introduction"), (30, "Middle — Асинхронность в Python, asyncio, Event Loop и корутины в рабочих проектах"), (60, "Finale")]]
    parts = [("first", 60), ("second", 30)] if CHAPTERS else [("missing", 45), ("second", 45)]
    info["formats"] = [dict(format_id="sb0", width=160, height=90, columns=1, rows=2 if CHAPTERS else 1,
                            fragments=[dict(url=f"http://127.0.0.1:{previews.server_port}/{part}",
                                            duration=duration) for part, duration in parts])]
    answer.write_text(json.dumps(info))
    start = time.monotonic()
    cli("open", "https://www.youtube.com/watch?v="+video)
    wait(visible)
    print(f"open to screen sample {(time.monotonic()-start)*1000:.0f} ms")
    wait(lambda: "state: playing" in cli("status"))
    if WORKSPACES:
        exercise_workspaces(env, cli)
        cli("quit")
        proc.wait(timeout=6)
        return
    if CHAPTERS:
        exercise_chapters(env, cli, visible)
        cli("quit")
        proc.wait(timeout=6)
        return
    second = cache / "sb-raw/1.bgra"
    wait(lambda: second.exists() and second.stat().st_size == 160 * 90 * 4)
    assert not (cache / "sb-raw/0.bgra").exists()
    if INLINE:
        cli("pause")
        wait(lambda: "state: paused" in cli("status"))
        # Halfway across the inline track on the 1280x900 fixture.
        sp.run(["xdotool", "mousemove", "963", "499", "click", "1"], env=env, check=True, timeout=4)
        wait(lambda: "position: 0:45" in cli("status"))
        cli("quit")
        proc.wait(timeout=6)
        print("Inline seek with hover controls disabled passed")
        return
    cli("seek", "70")
    wait(lambda: "position: 1:1" in cli("status"))
    cli("pause")
    wait(lambda: "state: paused" in cli("status"))
    before = cli("status")
    pid = int(pidfile.read_text())
    with os.fdopen(os.pidfd_open(pid), "rb") as child:
        if Path(f"/proc/{pid}/exe").resolve() != HELPER:
            raise RuntimeError("expected fixture helper")
        signal.pidfd_send_signal(child.fileno(), signal.SIGTERM)
    wait(lambda: "result=paused" in log.read_text().split("native SABR fallback")[-1]
         and "native SABR fallback" in log.read_text())
    wait(visible)
    after = cli("status")
    assert before == after, (before, after)
    assert log.read_text().count("native SABR fallback") == 1
    # Replace a blocked bootstrap, then fail before the first frame.
    for other in ("bbbbbbbbbbb", "ccccccccccc"):
        seed(cache / "ytdl", other, base)
    cli("open", "https://www.youtube.com/watch?v=bbbbbbbbbbb")

    blocked = Path("/proc") / wait(lambda: pending.exists() and pending.read_text().strip())
    assert blocked.exists()
    cli("open", "https://www.youtube.com/watch?v="+video)
    wait(lambda: not blocked.exists())
    wait(lambda: int(pidfile.read_text() or 0) not in (0, pid))
    wait(lambda: "state: playing" in cli("status"))
    assert log.read_text().count("native SABR fallback") == 1
    server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), RejectedTrack))
    server.rejected = threading.Event()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    answer = next((cache / "ytdl").glob("ccccccccccc-*.json"))
    shutil.copyfile(answer, root / "working.json")
    broken = json.loads(answer.read_text())
    track = 0 if os.getenv("TEST_REJECT_VIDEO") == "1" else 1
    broken["requested_formats"][track]["url"] = f"http://127.0.0.1:{server.server_port}/track?itag={track+1}"
    answer.write_text(json.dumps(broken))
    rejected_start = time.monotonic()
    cli("open", "https://www.youtube.com/watch?v=ccccccccccc")
    wait(lambda: log.read_text().count("native SABR fallback") == 2)
    wait(lambda: "state: playing\ntitle: Fixture ccccccccccc" in cli("status"))
    wait(visible)
    print(f"Track {track+1} rejection scenario took {time.monotonic()-rejected_start:.2f}s")
    assert server.rejected.is_set()
    checked = [line for line in (root / "requests.log").read_text().splitlines() if "--check-formats" in line]
    assert len(checked) == 1
    if track == 0:
        assert 'bestvideo[format_id!="1"][height<=?1080]' in checked[0]
        # Exercise the actual selector offline. A numeric comparison can silently
        # accept the rejected string ID, even if the request looks correct.
        if resolver_bin := shutil.which("yt-dlp"):
            selector = checked[0].split("--format ", 1)[1].split()[0]
            info = root / "formats.info.json"
            video_fmt, audio_fmt = broken["requested_formats"]
            info.write_text(json.dumps(dict(id="test", title="test", formats=[
                dict(audio_fmt, ext="m4a"), dict(video_fmt, height=1080),
                dict(video_fmt, format_id="3", height=720),
                dict(video_fmt, format_id="4", height=2160),
            ])))
            selected = sp.check_output([
                resolver_bin, "--ignore-config", "--no-warnings", "--simulate",
                "--load-info-json", info, "--format", selector, "--print", "%(format_id)s",
            ], text=True, timeout=15)
            assert selected.strip() == "3+2", selected
    assert "bestaudio[ext=m4a]" in checked[0]
    assert log.read_text().count("verified retry") == 1
    assert log.read_text().count("native SABR fallback") == 2
    if GPU and env.get("GPUTUBE_MPV_LOG") == "1":
        assert "auto-copy" in (cache / "mpv.log").read_text(errors="replace")
    assert "starting the mpv program" not in log.read_text()
    assert "using mpv's own window" not in log.read_text()
    if env.get("GPUTUBE_MPV_LOG") == "1":
        assert (cache / "mpv.log").stat().st_size > 0
    else:
        assert not (cache / "mpv.log").exists()
    cli("quit")
    proc.wait(timeout=6)
    print("embedded playback, paused fallback, cancellation, bootstrap failure and rejected track recovery passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        exercise(Path(tmp), stack)
