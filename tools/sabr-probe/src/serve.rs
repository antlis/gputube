//! One loopback origin per playback. Only the two indexed tracks are addressable.
use crate::Index;
use innertube::{SegmentPiece, SegmentVod};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

// One mpv demuxer reads each track sequentially. A new range on the same
// track replaces its old reader, which may be blocked inside next_piece even
// after mpv closes the TCP socket. Audio and video have independent readers.
#[derive(Default)]
struct Reader {
    generation: u64,
    interrupt: Weak<AtomicBool>,
}

impl Reader {
    fn replace(&mut self) -> u64 {
        if let Some(interrupt) = self.interrupt.upgrade() {
            interrupt.store(true, Ordering::Relaxed);
        }
        self.interrupt = Weak::new();
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    fn register(&mut self, generation: u64, interrupt: &Arc<AtomicBool>) -> io::Result<()> {
        self.check(generation)?;
        self.interrupt = Arc::downgrade(interrupt);
        Ok(())
    }

    fn check(&self, generation: u64) -> io::Result<()> {
        if generation != self.generation {
            return Err(io::Error::from(io::ErrorKind::ConnectionAborted));
        }
        Ok(())
    }
}

pub struct Track {
    index: Index,
    first: Vec<u8>,
    itag: i32,
    video: bool,
    vod: Option<Arc<SegmentVod>>,
    failed: AtomicBool,
    reader: Mutex<Reader>,
}

impl Track {
    pub fn from_piece(
        piece: SegmentPiece,
        video: bool,
        vod: Arc<SegmentVod>,
    ) -> Result<Self, String> {
        let index = Index::parse(&piece.bytes).ok_or("no usable seek index")?;
        if index.range(0).end != piece.bytes.len() as u64 {
            return Err("first piece disagrees with index".into());
        }
        Ok(Self {
            index,
            first: piece.bytes,
            itag: piece.itag,
            video,
            vod: Some(vod),
            failed: AtomicBool::new(false),
            reader: Mutex::default(),
        })
    }

    pub fn fixture(path: &str, video: bool) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|_| "fixture read failed")?;
        let index = Index::parse(&bytes).ok_or("fixture missing index")?;
        if index.size != bytes.len() as u64 {
            return Err("fixture size disagrees with index".into());
        }
        Ok(Self {
            index,
            first: bytes,
            itag: 0,
            video,
            vod: None,
            failed: AtomicBool::new(false),
            reader: Mutex::default(),
        })
    }

    fn fetch(&self, n: usize, generation: u64) -> io::Result<Vec<u8>> {
        let expected = self.index.range(n);
        let Some(vod) = &self.vod else {
            return Ok(self.first[expected.start as usize..expected.end as usize].to_vec());
        };
        // A fresh cursor resends initialization data. Never concatenate a new
        // representation into the byte offsets advertised by the original.
        let time = self.index.entries[n].1;
        let mut cursor = vod.track(self.video, time as i64 + 1);
        self.reader
            .lock()
            .unwrap()
            .register(generation, &cursor.interrupt_handle())?;
        let piece = cursor.next_piece();
        self.reader.lock().unwrap().check(generation)?;
        let piece = piece.ok_or_else(|| io::Error::other("missing piece"))?;
        let init = self.index.entries[0].0 as usize;
        if piece.itag != self.itag
            || piece.start_ms.abs_diff(time as i64) > 2
            || piece.bytes.len() as u64 != init as u64 + expected.end - expected.start
            || !piece.bytes.starts_with(&self.first[..init])
        {
            return Err(io::Error::other("representation changed"));
        }
        Ok(piece.bytes[init..].to_vec())
    }
}

struct Body {
    generation: u64,
    track: Arc<Track>,
    remaining: Range<u64>,
    offset: u64,
    data: Vec<u8>,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining.is_empty() || buf.is_empty() {
            return Ok(0);
        }
        let start = self.remaining.start;
        let idx = &self.track.index;
        let (offset, data) = if start < idx.range(0).end {
            (0, &self.track.first)
        } else {
            if start >= self.offset + self.data.len() as u64 {
                let n = idx.entries.partition_point(|entry| entry.0 <= start) - 1;
                self.offset = idx.entries[n].0;
                self.data = self.track.fetch(n, self.generation).inspect_err(|err| {
                    if err.kind() != io::ErrorKind::ConnectionAborted {
                        self.track.failed.store(true, Ordering::Relaxed);
                    }
                })?;
            }
            (self.offset, &self.data)
        };
        let slice = &data[(start - offset) as usize..];
        let count = buf
            .len()
            .min(slice.len())
            .min((self.remaining.end - start) as usize);
        buf[..count].copy_from_slice(&slice[..count]);
        self.remaining.start += count as u64;
        Ok(count)
    }
}

fn range(header: &str, size: u64) -> Option<Range<u64>> {
    let (a, b) = header.strip_prefix("bytes=")?.split_once('-')?;
    let start = if a.is_empty() {
        size.saturating_sub(b.parse().ok()?)
    } else {
        a.parse().ok()?
    };
    let end = if a.is_empty() || b.is_empty() {
        size
    } else {
        b.parse::<u64>().ok()?.saturating_add(1).min(size)
    };
    (start < end).then_some(start..end)
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("ASCII response header")
}

fn respond(req: Request, track: Arc<Track>, generation: u64) -> io::Result<()> {
    let size = track.index.size;
    let kind = match (track.video, track.index.webm) {
        (true, true) => "video/webm",
        (false, true) => "audio/webm",
        (true, false) => "video/mp4",
        (false, false) => "audio/mp4",
    };
    let mut headers = vec![
        header("Accept-Ranges", "bytes"),
        header("Content-Type", kind),
        header("Cache-Control", "no-store"),
    ];
    let (status, remaining) = if let Some(h) = req.headers().iter().find(|h| h.field.equiv("Range"))
    {
        let Some(r) = range(h.value.as_str(), size) else {
            return req.respond(
                Response::empty(416)
                    .with_header(header("Content-Range", &format!("bytes */{size}"))),
            );
        };
        headers.push(header(
            "Content-Range",
            &format!("bytes {}-{}/{size}", r.start, r.end - 1),
        ));
        (206, r)
    } else {
        (200, 0..size)
    };
    let len =
        usize::try_from(remaining.end - remaining.start).map_err(|_| io::Error::other("length"))?;
    let body = Body {
        generation,
        track,
        remaining,
        data: Vec::new(),
        offset: 0,
    };
    req.respond(
        Response::new(StatusCode(status), headers, body, Some(len), None)
            .with_chunked_threshold(usize::MAX),
    )
}

pub fn serve(video: Track, audio: Track) -> Result<(), String> {
    let server = Server::http("127.0.0.1:0").map_err(|_| "loopback unavailable")?;
    let mut key = [0u8; 16];
    getrandom::fill(&mut key).map_err(|_| "randomness unavailable")?;
    let prefix = format!("/{:032x}", u128::from_be_bytes(key));
    let video = Arc::new(video);
    let audio = Arc::new(audio);
    let session = video.vod.clone();
    let closed = Arc::new(AtomicBool::new(false));
    let done = closed.clone();
    std::thread::spawn(move || {
        for line in io::stdin().lines().map_while(Result::ok) {
            if let Some(vod) = &session
                && let Some((pos, speed)) = line.split_once(' ')
                && let (Ok(ms), Ok(rate)) = (pos.parse::<i64>(), speed.parse::<f32>())
            {
                vod.set_playhead_ms(ms);
                vod.set_playback_rate(rate);
            }
        }
        done.store(true, Ordering::Relaxed);
    });
    println!("http://{}{prefix}", server.server_addr());
    io::stdout().flush().map_err(|_| "parent closed")?;
    while !closed.load(Ordering::Relaxed) {
        if video.failed.load(Ordering::Relaxed)
            || audio.failed.load(Ordering::Relaxed)
            || video
                .vod
                .as_ref()
                .is_some_and(|vod| vod.failure().is_some())
        {
            return Err("track delivery failed".into());
        }
        let Some(req) = server
            .recv_timeout(Duration::from_millis(100))
            .map_err(|_| "accept failed")?
        else {
            continue;
        };
        if !matches!(req.method(), Method::Get | Method::Head) {
            let _ = req.respond(Response::empty(405));
            continue;
        }
        let track = match req.url().strip_prefix(&prefix) {
            Some("/v") => &video,
            Some("/a") => &audio,
            _ => {
                let _ = req.respond(Response::empty(404));
                continue;
            }
        };
        if Arc::strong_count(track) > 4 {
            let _ = req.respond(Response::empty(503));
            continue;
        }
        // Register in accept order, before threads can be scheduled out of order.
        // Metadata probes and invalid requests must leave playback alone.
        let generation = if track.vod.is_some()
            && req.method() == &Method::Get
            && req
                .headers()
                .iter()
                .find(|h| h.field.equiv("Range"))
                .is_none_or(|h| range(h.value.as_str(), track.index.size).is_some())
        {
            track.reader.lock().unwrap().replace()
        } else {
            0
        };
        let track = track.clone();
        std::thread::spawn(move || {
            let _ = respond(req, track, generation);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_interrupts_an_old_cursor_without_cancelling_the_new_one() {
        let mut reader = Reader::default();
        let old = reader.replace();
        let first = Arc::new(AtomicBool::new(false));
        reader.register(old, &first).unwrap();
        let current = reader.replace();
        assert!(first.load(Ordering::Relaxed));
        let next = Arc::new(AtomicBool::new(false));
        reader.register(current, &next).unwrap();
        assert_eq!(
            reader.register(old, &first).unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        assert!(reader.check(current).is_ok());
        assert!(!next.load(Ordering::Relaxed));
        reader.replace();
        assert!(next.load(Ordering::Relaxed));
    }

    #[test]
    fn one_range_only() {
        assert_eq!(range("bytes=1-3", 5), Some(1..4));
        assert_eq!(range("bytes=1-", 5), Some(1..5));
        assert_eq!(range("bytes=-2", 5), Some(3..5));
        assert_eq!(range("bytes=0-9", 5), Some(0..5));
        for h in ["bytes=5-", "bytes=1-0", "bytes=-0", "bytes=0-1,3-4", "bad"] {
            assert_eq!(range(h, 5), None);
        }
    }
}
