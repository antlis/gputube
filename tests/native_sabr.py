"""Offline byte-range and real libmpv tests for the standalone SABR transport."""
import http.client
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlsplit

from segmented_playback import probe


def fixture(root, h264=False):
    video = root / ("video.mp4" if h264 else "video.webm")
    audio = root / "audio.mp4"
    ffmpeg = ["ffmpeg", "-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"]
    fragmented = ["-movflags", "+empty_moov+default_base_moof+global_sidx+skip_trailer",
                  "-frag_duration", "2000000"]
    if h264:
        subprocess.run(ffmpeg + ["testsrc2=size=640x360:rate=10", "-t", "90", "-c:v",
                                 "libx264", "-preset", "veryfast", "-g", "20",
                                 "-bf", "0", "-sc_threshold", "0", *fragmented, video], check=True)
    else:
        subprocess.run(ffmpeg + ["testsrc2=size=160x90:rate=10", "-t", "90", "-c:v",
                                 "libvpx-vp9", "-deadline", "realtime", "-g", "20",
                                 "-dash", "1", "-cues_to_front", "1", video], check=True)
    subprocess.run(ffmpeg + ["sine=frequency=440", "-t", "90", "-c:a", "aac",
                             *fragmented, audio], check=True)
    return video, audio


def check_ranges(base, files):
    url = urlsplit(base)
    conn = http.client.HTTPConnection(url.hostname, url.port, timeout=3)
    try:
        for track, path in zip(("v", "a"), files):
            data = path.read_bytes()
            for start in [0, len(data) // 2, 17, len(data) - 31]:
                conn.request("GET", url.path + "/" + track, headers={"Range": f"bytes={start}-{start+65535}"})
                res = conn.getresponse()
                if res.status != 206 or res.read() != data[start:start+65536]:
                    raise RuntimeError(f"range mismatch {track} at {start}")
        for path, code in [("/v", 404), (url.path + "/v", 416)]:
            conn.request("GET", path, headers={"Range": "bytes=999999999-"})
            res = conn.getresponse()
            res.read()
            if res.status != code:
                raise RuntimeError(f"expected {code}, got {res.status}")
    finally:
        conn.close()


def main():
    helper = os.getenv("GPUTUBE_SABR_HELPER", "tools/sabr-probe/target/debug/sabr-probe")
    with tempfile.TemporaryDirectory() as root:
        files = fixture(Path(root))
        with subprocess.Popen([helper, "--fixture", *files], stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True) as child:
            base = child.stdout.readline().strip()
            check_ranges(base, files)
            probe(f"edl://{base}/v;!new_stream;{base}/a", None)
            child.stdin.close()
            if child.wait(timeout=3):
                raise RuntimeError("helper failed")


if __name__ == "__main__":
    main()
