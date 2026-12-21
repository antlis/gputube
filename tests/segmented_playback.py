"""Headless DASH transport probe. Requires FFmpeg with libx264 and libmpv."""

import ctypes as c
import os
import re
import subprocess
import tempfile
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer


def check(code):
    if code < 0:
        raise RuntimeError(f"libmpv returned {code}")


def probe(url, requests):
    mpv = c.CDLL(os.getenv("GPUTUBE_LIBMPV") or "libmpv.so.2")
    mpv.mpv_create.restype = c.c_void_p
    mpv.mpv_get_property_string.restype = c.c_void_p
    mpv.mpv_free.restype = None
    mpv.mpv_terminate_destroy.restype = None
    player = c.c_void_p(mpv.mpv_create())
    if not player:
        raise RuntimeError("mpv_create failed")

    def get(name):
        value = mpv.mpv_get_property_string(player, name.encode())
        if value:
            try:
                return c.string_at(value).decode()
            finally:
                mpv.mpv_free(c.c_void_p(value))

    def command(*args):
        argv = (c.c_char_p * (len(args) + 1))(*(arg.encode() for arg in args))
        check(mpv.mpv_command(player, argv))

    try:
        options = {
            "vo": "null", "ao": "null", "config": "no", "ytdl": "no",
            "idle": "yes", "cache": "no", "demuxer-readahead-secs": "1",
        }
        for key, value in options.items():
            check(mpv.mpv_set_option_string(player, key.encode(), value.encode()))
        check(mpv.mpv_initialize(player))
        for target in (0, 70, 12):
            first = len(requests or ())
            start = time.monotonic()
            if target:
                command("seek", str(target), "absolute+exact")
            else:
                command("loadfile", url)
            while True:
                position = float(get("time-pos") or -1)
                if target + 0.3 <= position < target + 2:
                    break
                if time.monotonic() - start > 10:
                    raise TimeoutError(f"target={target}, position={position}, requests={(requests or [])[first:]}")
                time.sleep(0.02)
            elapsed = time.monotonic() - start
            if not get("audio-codec") or not get("video-codec"):
                raise RuntimeError("missing audio or video decoder")
            if requests is None:
                if get("path") != url:
                    raise RuntimeError("mpv changed the input path")
                print(f"target={target}s position={position:.3f}s elapsed={elapsed:.3f}s")
                continue
            tracks = {0: [], 1: []}
            for path in requests[first:]:
                match = re.search(r"chunk-stream([01])-(\d+)\.m4s", path)
                if match:
                    tracks[int(match[1])].append(int(match[2]))
            print(f"target={target}s position={position:.3f}s elapsed={elapsed:.3f}s chunks={tracks}")
            # With 2 s chunks, an exact seek can also request the preceding keyframe.
            expected = target // 2 + 1
            for chunks in tracks.values():
                if expected not in chunks or len(set(chunks)) > 5:
                    raise RuntimeError(f"unexpected read pattern at {target}s: {chunks}")
    finally:
        mpv.mpv_terminate_destroy(player)


def main():
    with tempfile.TemporaryDirectory() as root:
        subprocess.run([
            "ffmpeg", "-nostdin", "-loglevel", "error", "-f", "lavfi", "-i",
            "testsrc2=size=320x180:rate=24", "-f", "lavfi", "-i", "sine=frequency=440",
            "-t", "90", "-c:v", "libx264", "-preset", "ultrafast", "-g", "48",
            "-sc_threshold", "0", "-c:a", "aac", "-f", "dash", "-seg_duration", "2",
            "-use_timeline", "1", "test.mpd",
        ], cwd=root, check=True)
        requests = []

        class Handler(SimpleHTTPRequestHandler):
            def __init__(self, *args):
                super().__init__(*args, directory=root)

            def log_message(self, fmt, *args):
                pass

            def do_GET(self):
                requests.append(self.path)
                super().do_GET()

        with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                probe(f"http://127.0.0.1:{server.server_port}/test.mpd", requests)
            finally:
                server.shutdown()
                worker.join()


if __name__ == "__main__":
    main()
