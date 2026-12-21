"""Paired headless libmpv timings. No network access beyond loopback."""
import argparse
import ctypes as c
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import threading
import time

from segmented_playback import check


class Event(c.Structure):
    _fields_ = [("event_id", c.c_int), ("error", c.c_int),
                ("reply_userdata", c.c_uint64), ("data", c.c_void_p)]


class Server(ThreadingHTTPServer):
    daemon_threads = True


class Handler(SimpleHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def do_GET(self):
        time.sleep(self.server.delay)
        super().do_GET()

    def copyfile(self, source, output):
        try:
            while data := source.read(16384):
                if self.server.rate:
                    time.sleep(len(data) / self.server.rate)
                output.write(data)
                with self.server.lock:
                    self.server.sent += len(data)
        except (BrokenPipeError, ConnectionResetError):
            pass


def library():
    lib = c.CDLL(os.getenv("GPUTUBE_LIBMPV") or "libmpv.so.2")
    lib.mpv_create.restype = c.c_void_p
    lib.mpv_wait_event.argtypes = [c.c_void_p, c.c_double]
    lib.mpv_wait_event.restype = c.POINTER(Event)
    lib.mpv_get_property_string.restype = c.c_void_p
    lib.mpv_free.restype = None
    lib.mpv_terminate_destroy.restype = None
    return lib


def run(lib, url, overrides, settle):
    start = time.monotonic()
    ctx = c.c_void_p(lib.mpv_create())
    if not ctx:
        raise RuntimeError("mpv_create failed")

    def get(name):
        s = lib.mpv_get_property_string(ctx, name.encode())
        if s:
            try:
                return c.string_at(s).decode()
            finally:
                lib.mpv_free(c.c_void_p(s))

    def restart(*args):
        argv = (c.c_char_p * (len(args)+1))(*(a.encode() for a in args))
        check(lib.mpv_command(ctx, argv))
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            event = lib.mpv_wait_event(ctx, 0.1).contents
            if event.event_id == 7 and event.error < 0:  # MPV_EVENT_END_FILE
                raise RuntimeError("load error")
            if event.event_id == 21:  # MPV_EVENT_PLAYBACK_RESTART
                return time.monotonic()
        raise TimeoutError("no playback restart")

    try:
        options = {"vo": "null", "ao": "null", "config": "no", "ytdl": "no",
                   "idle": "yes", "stream-lavf-o": "request_size=1048576", **overrides}
        for key, value in options.items():
            check(lib.mpv_set_option_string(ctx, key.encode(), value.encode()))
        check(lib.mpv_initialize(ctx))
        result = {}
        for label, target in [("open", 0), ("forward", 70), ("back", 12)]:
            if target:
                start = time.monotonic()
                end = restart("seek", str(target), "absolute+exact")
            else:
                end = restart("loadfile", url)
            result[label] = round((end-start)*1000, 3)
            time.sleep(settle)
            pos = float(get("time-pos") or -1)
            if not (target <= pos < target+settle+1) or not get("video-codec") or not get("audio-codec"):
                raise RuntimeError(f"bad {label} at {pos}")
            if get("paused-for-cache") == "yes":
                raise RuntimeError(f"buffering after {label}")
        return result
    finally:
        lib.mpv_terminate_destroy(ctx)


def summarize(rows):
    out = {}
    for name in rows[0]:
        values = sorted(r[name] for r in rows)
        out[name] = {"p50": round(statistics.median(values), 2),
                     "p95": values[math.ceil(0.95 * len(values))-1]}
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=30)
    parser.add_argument("--delay-ms", type=float, default=10)
    parser.add_argument("--kib-sec", type=float, default=0)
    parser.add_argument("--settle", type=float, default=0.1)
    parser.add_argument("--candidate", required=True, help="one mpv property=value")
    args = parser.parse_args()
    if args.pairs < 1 or min(args.delay_ms, args.kib_sec, args.settle) < 0:
        parser.error("invalid run configuration")
    key, value = args.candidate.split("=", 1)
    lib = library()
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-f", "lavfi", "-i",
                        "testsrc2=size=320x180:rate=24", "-f", "lavfi", "-i", "sine=frequency=440",
                        "-t", "90", "-c:v", "libx264", "-preset", "ultrafast", "-g", "48",
                        "-sc_threshold", "0", "-c:a", "aac", "-f", "dash", "-seg_duration", "2",
                        "-use_timeline", "1", str(Path(tmp)/"test.mpd")], check=True)
        with Server(("127.0.0.1", 0), partial(Handler, directory=tmp)) as server:
            server.delay = args.delay_ms / 1000
            server.rate = args.kib_sec * 1024
            server.sent = 0
            server.lock = threading.Lock()
            thread = threading.Thread(target=server.serve_forever)
            thread.start()
            url = f"http://127.0.0.1:{server.server_port}/test.mpd"
            rows = {"baseline": [], "candidate": []}
            failures = {"baseline": [], "candidate": []}
            try:
                for i in range(args.pairs):
                    for name in (list(rows) if i % 2 == 0 else list(reversed(rows))):
                        before = server.sent
                        try:
                            result = run(lib, url, {} if name == "baseline" else {key: value}, args.settle)
                            result["sent_kib"] = round((server.sent-before)/1024, 1)
                            rows[name].append(result)
                        except (TimeoutError, RuntimeError) as err:
                            failures[name].append(str(err))
            finally:
                server.shutdown()
                thread.join()
    print(json.dumps({"config": vars(args), "failures": failures,
                      "results": {k: summarize(v) for k, v in rows.items() if v}}))
    if any(failures.values()):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
