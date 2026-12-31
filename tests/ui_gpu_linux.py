#!/usr/bin/env python3
"""Real GPU-texture playback check on Linux (X11/Xwayland and Wayland).

Runs the opt-in `GPUTUBE_GPU_VIDEO=1` path under a private headless Weston with a hardware
Vulkan/EGL device. Covers orientation/letterbox, live frame updates, Quick jump above video,
100 Quick jump cycles, pause/seek, window resize and both display servers. Needs weston,
weston-screenshooter, Xwayland, xdotool, ffmpeg/ffprobe and a hardware Vulkan ICD.

Run:  TEST_APP=target/debug/gputube GPUTUBE_GPU_ICD=/path/to/icd.json python3 tests/ui_gpu_linux.py
Set E2E_GPU_POSTERS=1 for delayed playback, broken thumbnails and rapid switching.
Set E2E_GPU_STRESS_SECONDS=300 for the isolated release-compatible Xwayland stress run instead.
Set E2E_GPU_RECOVERY=1 for corrupt local downloads and resize recovery in release builds.
Set E2E_GPU_HWDEC=vaapi to require direct VAAPI for the H.264 playback checks.
Set WESTON=/path/to/weston if it is not on PATH. Screenshots go to E2E_GPU_OUT
(default: e2e-artifacts/gpu) and the private test data is removed on exit.
"""
import http.server
import json
import os
import re
import shutil
import signal
import socket
import subprocess as sp
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import ui_x11

APP = Path(os.getenv("TEST_APP", "target/debug/gputube")).resolve()
OUT = Path(os.getenv("E2E_GPU_OUT", "e2e-artifacts/gpu")).resolve()
SOCKET = "wl-gpu-test"


def need_tool(name, env_name=None):
    value = os.getenv(env_name) if env_name else None
    path = value or shutil.which(name)
    if not path or not Path(path).exists():
        raise SystemExit(f"SKIP: {name} not found" + (f" (set {env_name})" if env_name else ""))
    return Path(path).resolve()


def wait(check, timeout=10.0, interval=0.05):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            value = check()
        except Exception as exc:
            last = exc
            value = None
        if value:
            return value
        time.sleep(interval)
    raise TimeoutError(f"timed out ({last})")


def stop_group(proc):
    if proc is None or proc.poll() is not None:
        return
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    try:
        proc.wait(timeout=4)
    except sp.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait(timeout=4)


def stop_proc(proc):
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=4)
    except sp.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=4)


def make_dirs(root):
    root.mkdir(parents=True, exist_ok=True)
    for name in ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"):
        (root / name).mkdir(mode=0o700, exist_ok=True)


def make_clip(root):
    clip = root / "gpu-test.mp4"
    sp.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", "color=c=red:s=160x120:r=30:d=30",
        "-f", "lavfi", "-i", "color=c=lime:s=160x120:r=30:d=30",
        "-f", "lavfi", "-i", "color=c=blue:s=160x120:r=30:d=30",
        "-f", "lavfi", "-i", "color=c=yellow:s=160x120:r=30:d=30",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=30",
        "-filter_complex",
        "[0:v][1:v]hstack=inputs=2[top];[2:v][3:v]hstack=inputs=2[bot];"
        "[top][bot]vstack=inputs=2,drawbox=x='mod(t*100,300)':y=110:w=20:h=20:color=white:t=fill,"
        "drawbox=x=60:y=40:w=40:h=40:color=white:t=fill:enable='between(t,20,24)'[v]",
        "-map", "[v]", "-map", "4:a", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "30",
        "-preset", "veryfast", "-c:a", "aac", "-shortest", "-movflags", "+faststart", str(clip),
    ], check=True)
    return clip


def make_hdr_clip(root):
    clip = root / "gpu-hdr.mp4"
    sp.run([
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", "color=c=gray:s=320x180:r=30:d=4",
        "-vf", "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc",
        "-c:v", "libx265", "-pix_fmt", "yuv420p10le",
        "-color_primaries", "bt2020", "-color_trc", "smpte2084", "-colorspace", "bt2020nc",
        "-x265-params", "log-level=error", str(clip),
    ], check=True)
    return clip


def make_fixture(root, clip, theme="dark"):
    make_dirs(root)
    ui_x11.write_fixture(root, theme, compact=True, reduce_motion=True)
    settings = root / "XDG_CONFIG_HOME/gputube/settings.json"
    data = json.loads(settings.read_text())
    data["mpv_args"] = "--ao=null --loop-file=inf"
    settings.write_text(json.dumps(data))
    history = root / "XDG_DATA_HOME/gputube/history.json"
    items = json.loads(history.read_text())
    for item in items["items"]:
        item["position"] = 0.0
        item["finished"] = False
    history.write_text(json.dumps(items))
    return clip


def status(env):
    r = sp.run([str(APP), "status"], env=env, capture_output=True, text=True, timeout=5)
    fields = {}
    for line in r.stdout.splitlines():
        if ": " in line:
            key, value = line.split(": ", 1)
            fields[key.strip()] = value.strip()
    return fields


def cli(env, *args):
    r = sp.run([str(APP), *args], env=env, capture_output=True, text=True, timeout=5)
    if r.returncode != 0:
        raise AssertionError(f"gputube {' '.join(args)} failed: {r.stderr or r.stdout}")
    return r.stdout.strip()


def position_seconds(text):
    value = text.split("/", 1)[0].strip()
    minutes, seconds = value.split(":", 1)
    return int(minutes) * 60 + float(seconds)


def app_env(root, rt, icd, fixture, display=None, wayland=None):
    env = {k: v for k, v in os.environ.items()
           if not k.startswith("GPUTUBE_") or k in ("GPUTUBE_LIBMPV", "GPUTUBE_SPONSORBLOCK")}
    for name in ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"):
        env[name] = str(root / name)
    env.update(
        XDG_RUNTIME_DIR=str(rt),
        VK_ICD_FILENAMES=str(icd),
        LIBGL_ALWAYS_SOFTWARE="0",
        GPUTUBE_GPU_VIDEO="1",
        GPUTUBE_VIDEO_FIXTURE=str(fixture),
    )
    if wayland:
        env["WAYLAND_DISPLAY"] = wayland
        env.pop("DISPLAY", None)
    else:
        env["DISPLAY"] = display
        env.pop("WAYLAND_DISPLAY", None)
    return env


def launch(root, env, label):
    log = (root / f"{label}.log").open("w")
    proc = sp.Popen([str(APP)], env=env, stdout=log, stderr=log)
    return proc, root / f"{label}.log"


def shot(shot_env, out_dir, name):
    work = out_dir / name
    work.mkdir(parents=True, exist_ok=True)
    sp.run([str(SHOT), ], env=shot_env, cwd=work, check=True,
           stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    files = sorted(work.glob("wayland-screenshot-*.png"), key=lambda p: p.stat().st_mtime)
    if not files:
        raise AssertionError(f"weston-screenshooter wrote no screenshot in {work}")
    target = out_dir / f"{name}.png"
    shutil.copy(files[-1], target)
    return target


def color_boxes(path, dimmed=False, region=None):
    probe = sp.run([
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=width,height", "-of", "csv=p=0", str(path),
    ], capture_output=True, text=True, check=True).stdout.strip().split(",")
    w, h = int(probe[0]), int(probe[1])
    raw = sp.check_output([
        "ffmpeg", "-v", "error", "-i", str(path), "-f", "rawvideo", "-pix_fmt", "rgb24", "-",
    ])
    boxes = {}
    step = 2
    x0, y0, x1, y1 = region if region else (0, 0, w, h)
    hi, lo = (90, 50) if dimmed else (220, 40)
    for y in range(max(0, y0), min(h, y1), step):
        row = y * w * 3
        for x in range(max(0, x0), min(w, x1), step):
            i = row + x * 3
            r, g, b = raw[i], raw[i + 1], raw[i + 2]
            if r > hi and g < lo and b < lo:
                color = "red"
            elif g > hi and r < lo and b < lo:
                color = "green"
            elif b > hi and r < lo and g < lo:
                color = "blue"
            elif r > hi and g > hi and b < lo:
                color = "yellow"
            else:
                continue
            box = boxes.get(color)
            if box is None:
                boxes[color] = [x, y, x, y]
            else:
                box[0] = min(box[0], x)
                box[1] = min(box[1], y)
                box[2] = max(box[2], x)
                box[3] = max(box[3], y)
    return boxes


def verify_test_pattern(path, expected_aspect=4/3):
    boxes = color_boxes(path)
    missing = [color for color in ("red", "green", "blue", "yellow") if color not in boxes]
    if missing:
        raise AssertionError(f"{path.name}: test pattern colors missing: {missing}")
    r, g, b, y = (boxes[k] for k in ("red", "green", "blue", "yellow"))
    if not (r[0] < g[0] and b[0] < y[0] and r[1] < b[1] and g[1] < y[1]):
        raise AssertionError(f"{path.name}: video is mirrored or flipped: {boxes}")
    left = min(r[0], b[0])
    right = max(g[2], y[2])
    top = min(r[1], g[1])
    bottom = max(b[3], y[3])
    aspect = (right - left) / max(1, bottom - top)
    if abs(aspect - expected_aspect) > 0.25:
        raise AssertionError(f"{path.name}: aspect {aspect:.2f}, expected {expected_aspect:.2f} ({boxes})")
    return boxes


def verify_paused_seek(env, shot_env, out_dir, label, target):
    """The mpv time can change before GPUI gets a new texture. Inspect the pixels too."""
    cli(env, "seek", str(target))
    wait(lambda: abs(position_seconds(status(env)["position"]) - target) < 1.0, timeout=3)
    # A white patch in the red quadrant exists only from 20 to 24 seconds.
    # Allow for delayed presentation after the new position reaches IPC.
    deadline = time.monotonic() + 3
    while True:
        path = shot(shot_env, out_dir, label)
        boxes = verify_test_pattern(path)
        left, top, right, bottom = boxes["red"]
        x, y = (left + right) // 2, (top + bottom) // 2
        rgb = sp.check_output([
            "ffmpeg", "-v", "error", "-i", str(path), "-vf", f"crop=2:2:{x}:{y}",
            "-f", "rawvideo", "-pix_fmt", "rgb24", "-",
        ])[:3]
        white = 20 <= target <= 24
        if len(rgb) == 3 and rgb[0] > 200 and (min(rgb) > 200 if white else max(rgb[1:]) < 50):
            return
        if time.monotonic() >= deadline:
            raise AssertionError(f"{label} stale picture at {target}s: {rgb}")


def verify_video_visible_behind_overlay(path, video_boxes):
    left = min(min(video_boxes[c][0], video_boxes[c][2]) for c in ("red", "blue"))
    right = max(max(video_boxes[c][0], video_boxes[c][2]) for c in ("green", "yellow"))
    top = min(min(video_boxes[c][1], video_boxes[c][3]) for c in ("red", "green"))
    bottom = max(max(video_boxes[c][1], video_boxes[c][3]) for c in ("blue", "yellow"))
    boxes = color_boxes(path, dimmed=True, region=(left - 4, top - 4, right + 4, bottom + 4))
    if not all(color in boxes for color in ("green", "yellow")):
        raise AssertionError(f"{path.name}: video disappeared behind Quick jump: {boxes}")


def proc_stats(pid):
    rss = None
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            rss = int(line.split()[1])
    return rss, len(list(Path(f"/proc/{pid}/fd").iterdir())), len(list(Path(f"/proc/{pid}/task").iterdir()))


def wait_gpu_ready(env, proc, log):
    def ready():
        if proc.poll() is not None:
            raise AssertionError(f"app exited ({proc.returncode})\n{log.read_text()}")
        fields = status(env)
        # mpv can be paused before the UI registers its first texture.
        if fields.get("state") in ("paused", "playing") and "video backend" in fields:
            if "no slots" in fields["video backend"]:
                return None
            return fields
        return None
    time.sleep(2.5)
    try:
        fields = wait(ready, timeout=25, interval=0.25)
    except TimeoutError as exc:
        raise AssertionError(f"{exc}\nstatus={status(env)}\n{log.read_text()}") from None
    if not fields["video backend"].startswith("gpu-texture"):
        raise AssertionError(f"GPU backend was not active: {fields}\n{log.read_text()}")
    return fields


def mpv_property(rt, proc, name):
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(3)
        client.connect(str(rt / f"gputube-mpv-{proc.pid}.sock"))
        request = {"command": ["get_property", name], "request_id": 42}
        client.sendall((json.dumps(request) + "\n").encode())
        with client.makefile("rb") as stream:
            for line in stream:
                reply = json.loads(line)
                if reply.get("request_id") == 42:
                    assert reply["error"] == "success", reply
                    return reply["data"]
    raise AssertionError(f"mpv closed the connection before reporting {name}")


def verify_decoder(rt, proc, env):
    """A working picture alone could be a silent fallback to software decoding."""
    expected = os.getenv("E2E_GPU_HWDEC")
    if not expected:
        return
    actual = mpv_property(rt, proc, "hwdec-current")
    assert actual == expected, actual
    wait(lambda: status(env).get("video decoder") == expected, timeout=5)
    print(f"PASS active hardware decoder {expected}")


def progress_pixels(path):
    """Find the accent seek fill below the picture and sample the elapsed clock beneath it."""
    # The private Weston fixture is 1280x900 with the player in the right column.
    raw = sp.check_output([
        "ffmpeg", "-v", "error", "-i", str(path), "-vf", "crop=640:220:600:310",
        "-f", "rawvideo", "-pix_fmt", "rgb24", "-",
    ])
    def accent(x, y):
        i = (640 * y + x) * 3
        r, g, b = raw[i:i + 3]
        return r > 230 and 110 < g < 160 and 85 < b < 130

    for y in range(160):
        if not accent(10, y):
            continue
        length = sum(accent(x, y) for x in range(640))
        clock = b"".join(raw[(640 * row + 118) * 3:(640 * row + 164) * 3]
                         for row in range(y + 21, y + 49))
        return length, clock
    raise AssertionError(f"{path.name}: inline seek fill missing")


def run_x11(rt, display, shot_env, icd, root, clip, out_dir):
    make_fixture(root, clip)
    env = app_env(root, rt, icd, clip, display=display)
    proc, log = launch(root, env, "x11")
    try:
        fields = wait_gpu_ready(env, proc, log)
        verify_decoder(rt, proc, env)
        assert fields["state"] == "paused", fields
        assert "slots 320x240" in fields["video backend"], fields
        wid = wait(lambda: sp.run(["xdotool", "search", "--onlyvisible", "--name", "GPUTube"],
                                  env=env, capture_output=True, text=True).stdout.split()[-1:], timeout=5)[0]
        cli(env, "play")

        def is_playing():
            state = status(env)
            return state if state.get("state") == "playing" else None

        fields = wait(is_playing, timeout=5, interval=0.2)
        start = position_seconds(fields["position"])
        time.sleep(1.2)
        wait(lambda: position_seconds(status(env)["position"]) > start, timeout=5, interval=0.2)
        playing = shot(shot_env, out_dir, "x11-playing")
        boxes = verify_test_pattern(playing)
        length, clock = progress_pixels(playing)
        # No keyboard/mouse input or forced refresh between the captures.
        time.sleep(2.1)
        later, elapsed = progress_pixels(shot(shot_env, out_dir, "x11-progress"))
        assert later > length and elapsed != clock, "seek fill or elapsed clock froze"
        print("PASS x11-inline-playback-progress")

        sp.run(["xdotool", "windowfocus", wid, "key", "ctrl+k"], env=env, check=True)
        time.sleep(0.4)
        verify_video_visible_behind_overlay(shot(shot_env, out_dir, "x11-quick-jump"), boxes)
        sp.run(["xdotool", "key", "Escape"], env=env, check=True)
        time.sleep(0.2)
        verify_test_pattern(shot(shot_env, out_dir, "x11-after-quick-jump"))

        rss0, fds0, threads0 = proc_stats(proc.pid)
        started = time.monotonic()
        for _ in range(100):
            sp.run(["xdotool", "key", "ctrl+k"], env=env, check=True)
            time.sleep(0.02)
            sp.run(["xdotool", "key", "Escape"], env=env, check=True)
            time.sleep(0.02)
        elapsed = time.monotonic() - started
        time.sleep(0.4)
        rss1, fds1, threads1 = proc_stats(proc.pid)
        fields = status(env)
        assert fields["state"] == "playing" and fields["video backend"].startswith("gpu-texture"), fields
        assert fds1 <= fds0 + 2, f"FDs grew across 100 Quick jump cycles: {fds0} -> {fds1}"
        assert threads1 <= threads0 + 4, f"threads grew: {threads0} -> {threads1}"
        if "panicked" in log.read_text().lower():
            raise AssertionError(f"app panicked\n{log.read_text()}")
        verify_test_pattern(shot(shot_env, out_dir, "x11-after-100-cycles"))
        print(f"PASS x11-100-quick-jump-cycles ({elapsed:.1f}s, rss {rss0}->{rss1} kB, "
              f"fds {fds0}->{fds1}, threads {threads0}->{threads1})")

        cli(env, "pause")
        wait(lambda: status(env).get("state") == "paused", timeout=3)
        paused_at = position_seconds(status(env)["position"])
        # A static video must survive keyboard input with no new mpv frames.
        # Opening and closing the overlay must still redraw immediately.
        sp.run(["xdotool", "key", "Shift_L", "ctrl+k"], env=env, check=True)
        time.sleep(0.4)
        verify_video_visible_behind_overlay(shot(shot_env, out_dir, "x11-paused-quick-jump"), boxes)
        sp.run(["xdotool", "key", "Escape"], env=env, check=True)
        time.sleep(0.3)
        verify_test_pattern(shot(shot_env, out_dir, "x11-paused-after-input"))
        assert abs(position_seconds(status(env)["position"]) - paused_at) < 0.1
        verify_paused_seek(env, shot_env, out_dir, "x11-seek-22", 22)
        # Read mpv directly. The optimistic seek preview can be ahead of the decoder.
        for key, target in (("Left", 2), ("Right", 22)):
            sp.run(["xdotool", "key", "--delay", "13", *([key] * 4)], env=env, check=True)
            wait(lambda: abs(mpv_property(rt, proc, "time-pos") - target) < .06, timeout=4)
            time.sleep(.2)
            assert abs(mpv_property(rt, proc, "time-pos") - target) < .06
            assert mpv_property(rt, proc, "pause")
            wait(lambda: abs(position_seconds(status(env)["position"]) - target) < 1., timeout=4)
        print("PASS x11-paused-rapid-keyboard-seek")
        verify_paused_seek(env, shot_env, out_dir, "x11-seek-10", 10)
        cli(env, "play")
        wait(lambda: status(env).get("state") == "playing", timeout=3)
        wait(lambda: position_seconds(status(env)["position"]) > 10, timeout=3)

        sp.run(["xdotool", "windowsize", wid, "1000", "650"], env=env, check=True)
        time.sleep(0.8)
        verify_test_pattern(shot(shot_env, out_dir, "x11-resized-1000x650"))
        # Wrapped metadata and controls used to consume the entire video pane.
        sp.run(["xdotool", "windowsize", wid, "900", "550"], env=env, check=True)
        time.sleep(0.8)
        small = verify_test_pattern(shot(shot_env, out_dir, "x11-resized-900x550"))
        height = max(box[3] for box in small.values()) - min(box[1] for box in small.values())
        assert height >= 50, small
        sp.run(["xdotool", "windowsize", wid, "1240", "800"], env=env, check=True)
        time.sleep(0.8)
        verify_test_pattern(shot(shot_env, out_dir, "x11-resized-back"))
        fields = status(env)
        assert fields["video backend"].startswith("gpu-texture"), fields
        print(f"PASS x11-playback-pause-seek-resize (boxes={boxes})")
    finally:
        stop_proc(proc)
        log.unlink(missing_ok=True)


def verify_slow_video_start(rt, proc, env, root):
    """Expose MP4 dimensions before the decoder has enough bytes for a picture."""
    path = root / "slow.mp4"
    sp.run([
        "ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30",
        "-t", "1", "-c:v", "libx264", "-threads", "2", "-preset", "ultrafast",
        "-movflags", "+faststart", str(path),
    ], check=True)
    data = path.read_bytes()
    split = 32768
    assert 0 < data.find(b"mdat") < split < len(data)
    release = threading.Event()

    class SlowVideo(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "video/mp4")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data[:split])
            if release.wait(timeout=10):
                self.wfile.write(data[split:])

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), SlowVideo) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(3)
                client.connect(str(rt / f"gputube-mpv-{proc.pid}.sock"))
                with client.makefile("rb") as stream:
                    def command(*args):
                        client.sendall((json.dumps({"command": args, "request_id": 1}) + "\n").encode())
                        for line in stream:
                            reply = json.loads(line)
                            if reply.get("request_id") == 1:
                                return reply.get("data")
                        raise AssertionError("Lost mpv while waiting for the first picture")

                    command("loadfile", f"http://127.0.0.1:{server.server_port}/slow.mp4", "replace")
                    def dimensions_only():
                        params = command("get_property", "video-params") or {}
                        return params.get("h") == 1080 and not params.get("gamma")

                    wait(dimensions_only, timeout=5)
                    time.sleep(2)
                    assert status(env)["video backend"].startswith("gpu-texture")
                    release.set()
                    wait(lambda: command("get_property", "video-params/gamma"), timeout=5)
                    wait(lambda: "slots 960x540" in status(env)["video backend"], timeout=5)
                    assert command("get_property", "video-params/h") == 1080
                    print("PASS x11-slow-first-picture")
        finally:
            release.set()
            server.shutdown()
            worker.join()


def run_texture_resize(rt, display, shot_env, icd, root, clip, out_dir, hd=False):
    """Changing texture sizes must redraw a paused frame without a seek."""
    root.mkdir(parents=True, exist_ok=True)
    large = root / "large.mp4"
    source = "1920:1080" if hd else "1920:1440"
    small, full = ("960x540", "1920x1080") if hd else ("960x720", "1280x960")
    sp.run([
        "ffmpeg", "-loglevel", "error", "-y", "-i", str(clip), "-t", "3",
        "-vf", f"scale={source},setsar=1", "-an", "-c:v", "libx264", "-preset", "ultrafast",
        "-threads", "2", str(large),
    ], check=True)
    make_fixture(root, large)
    env = app_env(root, rt, icd, large, display=display)
    proc, log = launch(root, env, "resize")
    try:
        initial = wait_gpu_ready(env, proc, log)
        wid = sp.check_output(["xdotool", "search", "--onlyvisible", "--name", "GPUTube"],
                              env=env, text=True).split()[-1]
        for label, size in (("split", small), ("full", full), ("back", small)):
            if label != "split":
                sp.run(["xdotool", "windowfocus", wid, "key", "f"], env=env, check=True)
            wait(lambda: f"slots {size}" in status(env).get("video backend", ""), timeout=6)
            time.sleep(0.5)
            fields = status(env)
            assert fields["state"] == "paused" and fields["position"] == initial["position"], fields
            image = shot(shot_env, out_dir, f"x11-paused-{size}-{label}")
            boxes = verify_test_pattern(image, 16/9 if hd else 4/3)
            if hd:
                assert mpv_property(rt, proc, "video-params/h") == 1080
                left, top = boxes["red"][:2]
                right, bottom = boxes["yellow"][2:]
                assert abs((right - left) / (bottom - top) - 16/9) < 0.04, boxes
            width = max(box[2] for box in boxes.values()) - min(box[0] for box in boxes.values())
            assert (width > 960) == (label == "full"), boxes
        print(f"PASS x11-paused-texture-resize {small} → {full} → {small}")
        if not hd:
            verify_slow_video_start(rt, proc, env, root)
    finally:
        stop_proc(proc)
        log.unlink(missing_ok=True)


def run_inline_hover(rt, display, shot_env, icd, root, clip, out_dir):
    """The visible seek track and the pointer must agree after texture scaling."""
    root.mkdir(parents=True, exist_ok=True)
    wide = root / "wide.mp4"
    sp.run([
        "ffmpeg", "-loglevel", "error", "-i", str(clip), "-vf", "scale=1920:1080,setsar=1",
        "-an", "-c:v", "libx264", "-preset", "ultrafast", "-threads", "2", str(wide),
    ], check=True)
    make_fixture(root, wide)
    settings = root / "XDG_CONFIG_HOME/gputube/settings.json"
    values = json.loads(settings.read_text())
    values.update(video_controls=True, split=0.4, player=0.68, window_buttons=False)
    settings.write_text(json.dumps(values))
    history = root / "XDG_DATA_HOME/gputube/history.json"
    videos = json.loads(history.read_text())
    for item in videos["items"]:
        item["video"]["title"] = "Long inline title with enough words to wrap across two lines of metadata"
    history.write_text(json.dumps(videos))
    env = app_env(root, rt, icd, wide, display=display)
    proc, log = launch(root, env, "inline-hover")
    try:
        wait_gpu_ready(env, proc, log)
        wid = sp.check_output(["xdotool", "search", "--onlyvisible", "--name", "GPUTube"],
                              env=env, text=True).split()[-1]
        for label, w, h in (("wide", 1200, 620), ("tall", 920, 870)):
            sp.run(["xdotool", "windowfocus", wid, "windowsize", wid, str(w), str(h),
                    "windowmove", wid, "0", "0", "mousemove", "20", "20"], env=env, check=True)
            time.sleep(1)
            boxes = color_boxes(shot(shot_env, out_dir, f"inline-{label}"), region=(int(w * .4), 0, 1280, 900))
            left, top = boxes["red"][:2]
            right, bottom = boxes["yellow"][2:]
            assert abs((right - left) / (bottom - top) - 16/9) < 0.04, boxes
            backend = status(env)["video backend"]
            match = re.search(r"slots (\d+)x(\d+)", backend)
            assert match, backend
            pane_w, pane_h = map(int, match.groups())
            # The picture stays centered. Native mpv anchors its seek line
            # to the whole player, even when the pointer is over black bars.
            x = (left + right) // 2
            y = (top + bottom + pane_h) // 2 - round(54 * max(1, pane_h / 540))
            if label == "wide":
                x -= pane_w // 2 - 64
                assert x < left, (boxes, backend)
                target = 30 * (64 - 12) / (pane_w - 24)
            else:
                assert y > bottom, (boxes, backend)
                target = 15
            sp.run(["xdotool", "mousemove", str(x), str(y)], env=env, check=True)
            time.sleep(0.5)
            shot(shot_env, out_dir, f"inline-hover-{label}")
            sp.run(["xdotool", "click", "1"], env=env, check=True)
            # CLI status truncates fractional seconds.
            wait(lambda: abs(position_seconds(status(env)["position"]) - target) <= 1, timeout=5)
            assert status(env)["state"] == "paused"
            print(f"PASS inline GPU {label} hover seek ({left}, {top}, {right}, {bottom}) {backend}")
    finally:
        stop_proc(proc)

    env = app_env(root, rt, icd, wide, wayland=SOCKET)
    proc, log = launch(root, env, "wayland-inline")
    try:
        wait_gpu_ready(env, proc, log)
        boxes = color_boxes(shot(shot_env, out_dir, "wayland-inline"))
        left, top = boxes["red"][:2]
        right, bottom = boxes["yellow"][2:]
        assert abs((right - left) / (bottom - top) - 16/9) < 0.04, boxes
        print(f"PASS Wayland inline aspect ({left}, {top}, {right}, {bottom})")
    finally:
        stop_proc(proc)


def run_software_decoder(rt, display, icd, root, clip):
    for case, enabled, extra, tile in (
        ("disabled", False, "", 5),
        ("override", True, " --hwdec=no --dither-size-fruit=6", 6),
    ):
        folder = root / case
        folder.mkdir(parents=True)
        make_fixture(folder, clip)
        settings = folder / "XDG_CONFIG_HOME/gputube/settings.json"
        data = json.loads(settings.read_text())
        data["hwdec"] = enabled
        data["mpv_args"] += extra
        settings.write_text(json.dumps(data))
        env = app_env(folder, rt, icd, clip, display=display)
        proc, log = launch(folder, env, case)
        try:
            wait_gpu_ready(env, proc, log)
            wait(lambda: status(env).get("video decoder") == "software", timeout=5)
            assert mpv_property(rt, proc, "options/dither-size-fruit") == tile
            print(f"PASS x11-software-decoder-{case}")
        finally:
            stop_proc(proc)


def run_hdr_replacement(rt, display, icd, root, clip, out_dir):
    """SDR → HDR → SDR should use textures, native playback, then textures again."""
    backend = "x11" if display else "wayland"
    root.mkdir(parents=True, exist_ok=True)
    fixture = root / "fixture.mp4"
    make_fixture(root, fixture)
    shutil.copyfile(clip, fixture)
    env = app_env(root, rt, icd, fixture, display=display, wayland=None if display else SOCKET)
    proc, log = launch(root, env, "hdr")
    try:
        fields = wait_gpu_ready(env, proc, log)
        assert fields["state"] == "paused", fields
        cli(env, "play")
        wait(lambda: status(env).get("state") == "playing", timeout=5)
        time.sleep(1.0)
        fields = status(env)
        assert fields["video backend"].startswith("gpu-texture"), fields
        assert "video fallback" not in fields, fields

        hdr = make_hdr_clip(root)
        os.replace(hdr, fixture)
        cli(env, "next")

        def fell_back():
            f = status(env)
            return f if f.get("video fallback") == "HDR video (gamma pq) uses native playback" else None

        fields = wait(fell_back, timeout=15, interval=0.2)
        assert fields["video fallback"] == "HDR video (gamma pq) uses native playback", fields
        assert not fields["video backend"].startswith("gpu-texture"), fields
        decoder = wait(lambda: status(env).get("video decoder"), timeout=10)
        print(f"{backend} HDR native decoder {decoder}")
        # Keep the HDR file open until the native player has actually loaded it.
        restored = root / "sdr.mp4"
        shutil.copyfile(clip, restored)
        os.replace(restored, fixture)
        cli(env, "next")
        fields = wait_gpu_ready(env, proc, log)
        assert "video fallback" not in fields, fields
        assert "slots 320x240" in fields["video backend"], fields
        verify_decoder(rt, proc, env)
        text = log.read_text()
        assert text.count("HDR video (gamma pq) uses native playback") == 1, text
        assert "GPU video failed" not in text and "panicked" not in text, text
        print(f"PASS {backend}-sdr-hdr-sdr-backend-recovery")
    except BaseException:
        print(f"status={status(env)}\n{log.read_text()}", file=sys.stderr)
        raise
    finally:
        stop_proc(proc)
        log.unlink(missing_ok=True)


def run_wayland(rt, shot_env, icd, root, clip, out_dir):
    make_fixture(root, clip)
    env = app_env(root, rt, icd, clip, wayland=SOCKET)
    proc, log = launch(root, env, "wayland")
    try:
        fields = wait_gpu_ready(env, proc, log)
        verify_decoder(rt, proc, env)
        assert fields["state"] == "paused", fields
        cli(env, "play")
        wait(lambda: status(env).get("state") == "playing", timeout=5)
        time.sleep(0.6)
        verify_test_pattern(shot(shot_env, out_dir, "wayland-playing"))
        cli(env, "pause")
        wait(lambda: status(env).get("state") == "paused", timeout=3)
        verify_paused_seek(env, shot_env, out_dir, "wayland-seek-22", 22)
        verify_paused_seek(env, shot_env, out_dir, "wayland-seek-8", 8)
        fields = status(env)
        assert fields["video backend"].startswith("gpu-texture"), fields
        if "panicked" in log.read_text().lower():
            raise AssertionError(f"app panicked\n{log.read_text()}")
        print("PASS wayland-playback-pause-seek")
    finally:
        stop_proc(proc)
        log.unlink(missing_ok=True)


def resource_sample(pid):
    """Report driver allocations by DRM client, counting duplicated handles once."""
    rss, fds, threads = proc_stats(pid)
    sample = dict(rss_kib=rss, fds=fds, threads=threads)
    clients = {}
    for path in Path(f"/proc/{pid}/fdinfo").iterdir():
        try:
            info = dict(line.split(":", 1) for line in path.read_text().splitlines()
                        if line.startswith("drm-") and ":" in line)
        except FileNotFoundError:
            continue  # The player closed this descriptor while we sampled.
        if "drm-client-id" in info:
            clients[info.get("drm-pdev"), info["drm-client-id"]] = info
    sample["drm_clients"] = len(clients)
    for info in clients.values():
        for key, value in info.items():
            if key.startswith(("drm-resident-", "drm-total-")) and value.endswith(" KiB"):
                sample[key] = sample.get(key, 0) + int(value.split()[0])
    return sample


def run_posters(rt, display, shot_env, icd, root, clip, out_dir):
    """Hold each local load long enough to inspect the poster before its first frame."""
    make_fixture(root, clip)
    hook = root / "delay.lua"
    hook.write_text("""mp.add_hook("on_load", 10, function(h)
        h:defer()
        mp.add_timeout(1.5, function() h:cont() end)
    end)
""")
    settings = root / "XDG_CONFIG_HOME/gputube/settings.json"
    prefs = json.loads(settings.read_text())
    prefs["mpv_args"] += f" --script={hook}"
    settings.write_text(json.dumps(prefs))
    data = root / "XDG_DATA_HOME/gputube"
    first = json.loads((data / "history.json").read_text())["items"][0]["video"]
    queue = [dict(first, id=f"p{i:010d}", title=f"Poster {i}") for i in range(5)]
    (data / "up_next.json").write_text(json.dumps(queue))
    thumbs = root / "XDG_CACHE_HOME/gputube/thumbs"
    thumbs.mkdir(parents=True, exist_ok=True)
    (thumbs / ".hq720").touch()
    downloads = []
    for video in [first, *queue]:
        path = root / (video["id"] + ".mp4")
        os.link(clip, path)
        downloads.append(dict(video=video, path=str(path)))
        (thumbs / (video["id"] + ".jpg")).write_bytes(b"invalid jpeg")
    (data / "downloads.json").write_text(json.dumps(downloads))
    env = app_env(root, rt, icd, clip, display=display)
    del env["GPUTUBE_VIDEO_FIXTURE"]
    env["DBUS_SESSION_BUS_ADDRESS"] = "disabled:"
    proc, log = launch(root, env, "posters")
    try:
        wait(lambda: status(env).get("state") == "idle")
        wid = wait(lambda: sp.run(["xdotool", "search", "--onlyvisible", "--name", "GPUTube"],
                                  env=env, capture_output=True, text=True).stdout.split()[-1:])[0]
        time.sleep(1)
        sp.run(["xdotool", "windowfocus", wid, "key", "--delay", "100", "g", "g", "Return"],
               env=env, check=True)
        wait_gpu_ready(env, proc, log)
        boxes = verify_test_pattern(shot(shot_env, out_dir, "poster-first"))
        # Sample inside the old picture, away from the loading label and letterbox.
        x0, y0, x1, y1 = boxes["green"]
        sp.run(["xdotool", "key", "--delay", "120", *(["n"] * len(queue))], env=env, check=True)
        time.sleep(.35)
        poster = shot(shot_env, out_dir, "poster-loading")
        pixel = sp.check_output([
            "ffmpeg", "-v", "error", "-i", str(poster), "-vf",
            f"crop=1:1:{(x0+x1)//2}:{(y0+y1)//2}", "-pix_fmt", "rgb24", "-f", "rawvideo", "-",
        ])
        assert min(pixel) > 8 and max(pixel) < 60, f"black gap or stale picture: {tuple(pixel)}"
        fields = wait_gpu_ready(env, proc, log)
        assert fields.get("title") == queue[-1]["title"], fields
        verify_test_pattern(shot(shot_env, out_dir, "poster-final"))
        cli(env, "quit")
        proc.wait(timeout=6)
        print("PASS delayed GPU playback, invalid thumbnails and rapid switching")
    finally:
        stop_proc(proc)


def run_download_recovery(rt, display, shot_env, icd, root, clip, out_dir):
    """A broken download must not strand the next video on a stale texture."""
    make_fixture(root, clip)
    data = root / "XDG_DATA_HOME/gputube"
    first = json.loads((data / "history.json").read_text())["items"][0]["video"]
    queue = [dict(first, id=f"r{i:010d}", title=f"Recovery {i}") for i in range(1, 7)]
    (data / "up_next.json").write_text(json.dumps(queue))
    downloads = []
    for index, video in enumerate([first, *queue]):
        path = root / f"clip-{index}.mp4"
        if index % 2:
            path.write_bytes(b"invalid mp4 data")
        else:
            os.link(clip, path)
        downloads.append(dict(video=video, path=str(path)))
    (data / "downloads.json").write_text(json.dumps(downloads))
    env = app_env(root, rt, icd, clip, display=display)
    del env["GPUTUBE_VIDEO_FIXTURE"]
    env["DBUS_SESSION_BUS_ADDRESS"] = "disabled:"
    proc, log = launch(root, env, "recovery")

    def playing(index):
        fields = status(env)
        return (fields.get("state") == "playing"
                and fields.get("title") == downloads[index]["video"]["title"]
                and fields.get("video backend", "").startswith("gpu-texture")
                and mpv_property(rt, proc, "path") == downloads[index]["path"]
                and mpv_property(rt, proc, "time-pos") > 0)

    try:
        wait(lambda: status(env).get("state") == "idle", timeout=15)
        wid = wait(lambda: sp.run(["xdotool", "search", "--onlyvisible", "--name", "GPUTube"],
                                  env=env, capture_output=True, text=True).stdout.split()[-1:])[0]
        time.sleep(1)
        sp.run(["xdotool", "windowfocus", wid, "key", "--delay", "100", "g", "g", "Return"],
               env=env, check=True)
        wait(lambda: playing(0), timeout=15, interval=.2)
        # Select the next good file immediately, in the retry window and
        # after the 3 s load grace plus the 10 s stall timeout.
        cases = [(0, (1000, 650)), (4, (900, 550)), (16, (1240, 800))]
        for index, (delay, size) in enumerate(cases, 1):
            cli(env, "next")
            wait(lambda: status(env).get("state") == "idle"
                 and mpv_property(rt, proc, "idle-active"), timeout=15, interval=.2)
            time.sleep(delay)
            fields = status(env)
            assert fields["state"] == "idle", fields
            assert int(fields["up next"]) == len(queue) - 2 * index + 1, fields
            cli(env, "next")
            wait(lambda: playing(2 * index), timeout=15, interval=.2)
            verify_decoder(rt, proc, env)
            start = mpv_property(rt, proc, "time-pos")
            sp.run(["xdotool", "windowsize", wid, *map(str, size)], env=env, check=True)
            wait(lambda: mpv_property(rt, proc, "time-pos") > start + 1, timeout=5)
            geometry = sp.check_output(["xdotool", "getwindowgeometry", "--shell", wid],
                                       env=env, text=True)
            assert all(f"{key}={value}" in geometry.splitlines()
                       for key, value in zip(("WIDTH", "HEIGHT"), size)), geometry
            # A playing mpv clock can precede the first visible texture.
            wait(lambda: verify_test_pattern(shot(shot_env, out_dir, f"recovered-{index}-playing")),
                 timeout=3, interval=.1)
            cli(env, "pause")
            wait(lambda: status(env).get("state") == "paused", timeout=5)
            for target in (22, 10):
                verify_paused_seek(env, shot_env, out_dir, f"recovered-{index}-{target}", target)
            cli(env, "play")
            wait(lambda: playing(2 * index) and mpv_property(rt, proc, "time-pos") > 10.5)
            print(f"PASS recovered clip {2 * index} at {size}", flush=True)
        text = log.read_text()
        assert "panicked" not in text and "GPU video failed" not in text, text
        cli(env, "quit")
        assert proc.wait(timeout=10) == 0
    except Exception:
        print(status(env), log.read_text()[-2000:], file=sys.stderr)
        raise
    finally:
        stop_proc(proc)


def run_stress(rt, display, icd, root, seconds):
    """Exercise local downloads in a disposable profile, including release builds."""
    clip = root / "stress.mp4"
    make_fixture(root, clip)
    sp.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=60:d=14",
            "-c:v", "libx264", "-threads", "2", "-preset", "ultrafast", "-g", "120",
            "-crf", "23", str(clip)], check=True)
    data = root / "XDG_DATA_HOME/gputube"
    first = json.loads((data / "history.json").read_text())["items"][0]["video"]
    queue = [dict(first, id=f"s{i:010d}", title=f"Stress {i}") for i in range(120)]
    (data / "up_next.json").write_text(json.dumps(queue))
    downloads = []
    for video in [first, *queue]:
        path = root / (video["id"] + ".mp4")
        os.link(clip, path)
        downloads.append(dict(video=video, path=str(path)))
    (data / "downloads.json").write_text(json.dumps(downloads))
    env = app_env(root, rt, icd, clip, display=display)
    del env["GPUTUBE_VIDEO_FIXTURE"]
    env["DBUS_SESSION_BUS_ADDRESS"] = "disabled:"
    proc, log = launch(root, env, "stress")
    started = time.monotonic()

    def sample(stage):
        row = resource_sample(proc.pid)
        print(json.dumps(dict(stage=stage, elapsed=round(time.monotonic() - started, 2),
                              **row)), flush=True)
        return row

    def prop(name):
        return mpv_property(rt, proc, name)

    def ready(index):
        fields = status(env)
        return (fields.get("state") == "playing"
                and fields.get("video backend", "").startswith("gpu-texture")
                and fields.get("title") == downloads[index]["video"]["title"]
                and prop("path") == downloads[index]["path"]
                and prop("time-pos") > 0)

    try:
        wait(lambda: status(env).get("state") == "idle", timeout=15)
        wid = wait(lambda: sp.run(["xdotool", "search", "--onlyvisible", "--name", "GPUTube"],
                                  env=env, capture_output=True, text=True).stdout.split()[-1:])[0]
        time.sleep(1)
        sp.run(["xdotool", "windowfocus", wid, "key", "--delay", "100", "g", "g", "Return"],
               env=env, check=True)
        wait(lambda: ready(0), timeout=15, interval=.2)
        verify_decoder(rt, proc, env)
        end = time.monotonic() + seconds
        last = prop("time-pos")
        sample("start")
        while time.monotonic() < end:
            time.sleep(min(5, max(0, end - time.monotonic())))
            position = prop("time-pos")
            wait(lambda: ready(0), timeout=3)
            assert position != last, status(env)
            last = position
            sample("playback")
        cli(env, "pause")
        wait(lambda: status(env).get("state") == "paused")
        for i in range(120):
            target = 1 + (i * 7) % 12
            cli(env, "seek", str(target))
            time.sleep(.08)
            if i % 20 == 19:
                sample(f"seek-{i+1}")
        wait(lambda: abs(prop("time-pos") - target) < .06)
        time.sleep(2)
        sample("seek-settled")
        for i in range(20):
            old = status(env)["video backend"]
            sp.run(["xdotool", "key", "f"], env=env, check=True)
            def resized():
                backend = status(env).get("video backend", "")
                return backend.startswith("gpu-texture") and "slots " in backend and backend != old

            wait(resized, timeout=6)
        assert prop("pause") and abs(prop("time-pos") - target) < .06
        sample("resize")
        cli(env, "play")
        wait(lambda: ready(0))
        for index in range(1, len(downloads)):
            cli(env, "next")
            wait(lambda: ready(index), timeout=12, interval=.2)
            if index % 10 == 0:
                time.sleep(2)
                current = sample(f"switch-{index}")
                if index == 10:
                    warm = current
            if index % 40 == 0:
                verify_decoder(rt, proc, env)
                cli(env, "pause")
                wait(lambda: status(env).get("state") == "paused")
                time.sleep(3)
                sample(f"settled-{index}")
                if index < len(queue):
                    cli(env, "play")
                    wait(lambda: ready(index))
        # A fresh seek burst exercises the glibc idle cleanup after decoder changes.
        for target in (4, 9, 2, 8, 3):
            cli(env, "seek", str(target))
            wait(lambda: abs(prop("time-pos") - target) < .06)
        time.sleep(2)
        sample("post-switch-seek-settled")
        text = log.read_text()
        assert "panicked" not in text and "GPU video failed" not in text
        cli(env, "play")
        wait(lambda: ready(len(queue)))
        cli(env, "quit")
        code = proc.wait(timeout=10)
        assert code == 0, code
        for name in ("gputube.sock", f"gputube-mpv-{proc.pid}.sock", f"gputube-ytdl-{proc.pid}.sock"):
            assert not (rt / name).exists(), name
        # Allow small fluctuations in worker pool size and transient IPC connections.
        assert current["fds"] <= warm["fds"] + 4, (warm, current)
        assert current["threads"] <= warm["threads"] + 4, (warm, current)
        assert current["drm_clients"] <= warm["drm_clients"] + 1, (warm, current)
        print("PASS GPU playback, seek, resize, replacement and clean exit")
    except Exception:
        print(status(env), log.read_text()[-2000:], file=sys.stderr)
        raise
    finally:
        stop_proc(proc)


def main():
    if not APP.exists():
        raise SystemExit(f"app binary not found: {APP} (build first)")
    weston = need_tool("weston", "WESTON")
    source = os.getenv("GPUTUBE_GPU_ICD", "/run/opengl-driver/share/vulkan/icd.d/intel_icd.x86_64.json")
    icd = Path(source)
    if not icd.exists():
        raise SystemExit(f"SKIP: hardware Vulkan ICD not found: {icd} (set GPUTUBE_GPU_ICD)")
    for tool in ("xdotool", "ffmpeg", "ffprobe"):
        if not shutil.which(tool):
            raise SystemExit(f"SKIP: {tool} not found")
    seconds = int(os.getenv("E2E_GPU_STRESS_SECONDS", "0"))
    if seconds < 0:
        raise SystemExit("E2E_GPU_STRESS_SECONDS must be non-negative")
    global SHOT
    SHOT = weston.parent / "weston-screenshooter"
    if not seconds and not SHOT.exists():
        raise SystemExit(f"SKIP: weston-screenshooter not found next to {weston}")

    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="gputube-gpu-") as tmp:
        tmp = Path(tmp)
        rt = tmp / "run"
        rt.mkdir(mode=0o700)
        weston_env = os.environ.copy()
        weston_env.update(XDG_RUNTIME_DIR=str(rt), LIBGL_ALWAYS_SOFTWARE="0")
        weston_log = tmp / "weston.log"
        weston_proc = sp.Popen([
            str(weston), "--backend=headless", "--renderer=gl", "--width=1280", "--height=900",
            "--fake-seat", "--xwayland", "--debug", f"--socket={SOCKET}", "--idle-time=0",
            f"--log={weston_log}",
        ], env=weston_env, stdout=sp.DEVNULL, stderr=sp.DEVNULL, start_new_session=True)
        try:
            log_text = wait(lambda: weston_log.read_text() if weston_log.exists() else None, timeout=5)
            match = wait(lambda: re.search(r"xserver listening on display (:\d+)",
                                           weston_log.read_text()), timeout=10)
            display = match.group(1)
            wait(lambda: (rt / SOCKET).exists(), timeout=5)
            wait(lambda: Path(f"/tmp/.X11-unix/X{display.lstrip(':')}").exists(), timeout=5)
            time.sleep(2.5)
            shot_env = {"XDG_RUNTIME_DIR": str(rt), "WAYLAND_DISPLAY": SOCKET, "PATH": os.environ.get("PATH", "")}
            if seconds:
                run_stress(rt, display, icd, tmp / "stress", seconds)
                return
            clip = make_clip(tmp)
            if os.getenv("E2E_GPU_RECOVERY") == "1":
                run_download_recovery(rt, display, shot_env, icd, tmp / "recovery", clip, OUT)
                return
            if os.getenv("E2E_GPU_POSTERS") == "1":
                run_posters(rt, display, shot_env, icd, tmp / "posters", clip, OUT)
                return
            run_x11(rt, display, shot_env, icd, tmp / "x11", clip, OUT)
            run_texture_resize(rt, display, shot_env, icd, tmp / "resize", clip, OUT)
            run_texture_resize(rt, display, shot_env, icd, tmp / "hd", clip, OUT, hd=True)
            run_inline_hover(rt, display, shot_env, icd, tmp / "inline", clip, OUT)
            run_software_decoder(rt, display, icd, tmp / "software", clip)
            run_hdr_replacement(rt, display, icd, tmp / "hdr", clip, OUT)
            run_hdr_replacement(rt, None, icd, tmp / "hdr-wayland", clip, OUT)
            run_wayland(rt, shot_env, icd, tmp / "wayland", clip, OUT)
            print(f"PASS GPU texture playback on X11/Xwayland and Wayland; screenshots in {OUT}")
        finally:
            stop_group(weston_proc)


if __name__ == "__main__":
    # Let the existing finally blocks reap the private compositor on cancellation.
    def terminate(signum, _frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, terminate)
    main()
