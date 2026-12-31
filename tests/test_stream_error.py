"""Exercise the playback error property with real mpv and loopback HTTP only."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import threading
import time
import unittest


class Rejection(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_error(int(self.path[1:].split("?")[0]))

    def log_message(self, *args):
        pass


@unittest.skipUnless(shutil.which("mpv") and hasattr(socket, "AF_UNIX"), "requires mpv and Unix IPC")
class StreamError(unittest.TestCase):
    def test_failed_loads_do_not_leak_the_previous_status(self):
        server = HTTPServer(("127.0.0.1", 0), Rejection)
        self.addCleanup(server.server_close)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        script = Path(__file__).resolve().parents[1] / "src/stream_error.lua"
        with tempfile.TemporaryDirectory() as root:
            ipc = str(Path(root) / "ipc")
            player = subprocess.Popen([
                "mpv", "--no-config", "--no-ytdl", "--idle=yes", "--vo=null", "--ao=null",
                f"--script={script}", f"--input-ipc-server={ipc}",
            ], stdout=subprocess.DEVNULL)
            try:
                with socket.socket(socket.AF_UNIX) as client:
                    client.settimeout(4)
                    deadline = time.monotonic() + 4
                    while not Path(ipc).exists() and time.monotonic() < deadline:
                        time.sleep(.02)
                    client.connect(ipc)
                    with client.makefile() as replies:
                        def command(*args):
                            client.sendall((json.dumps(dict(command=args, request_id=1)) + "\n").encode())
                            while True:
                                reply = json.loads(replies.readline())
                                if reply.get("request_id") == 1:
                                    return reply.get("data")

                        for code, expected in [
                            ("403", "HTTP error 403"),
                            ("403?itag=303&example=private", "HTTP error 403 (itag 303)"),
                            ("429", "HTTP error 429"),
                            ("404", ""),
                        ]:
                            command("loadfile", f"http://127.0.0.1:{server.server_port}/{code}")
                            deadline = time.monotonic() + 4
                            while time.monotonic() < deadline:
                                got = command("get_property", "user-data/gputube/stream-error")
                                if got == expected and command("get_property", "idle-active"):
                                    break
                                time.sleep(.02)
                            else:
                                self.fail(f"HTTP {code} left mpv reporting {got!r}")
            finally:
                player.terminate()
                player.wait(timeout=4)


if __name__ == "__main__":
    unittest.main()
