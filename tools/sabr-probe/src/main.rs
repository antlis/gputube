//! Inspect an anonymous VOD without exposing signed links or session material.
use innertube::{ClientConfig, NSigSolver, Quality, SegmentVod, SegmentVodOptions, Session};
use std::time::{Duration, Instant};
use tokio::time::timeout;

fn index(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        if bytes.windows(4).any(|w| w == [0x1c, 0x53, 0xbb, 0x6b]) {
            return "webm-cues-candidate";
        }
    } else if bytes.windows(4).any(|w| w == b"sidx") {
        return "mp4-sidx-candidate";
    }
    "unknown"
}

#[tokio::main]
async fn main() -> Result<(), String> {
    let id = std::env::args().nth(1).ok_or("expected a public VOD id")?;
    if id.len() != 11
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("invalid video id".into());
    }
    let started = Instant::now();
    let session = Session::new(ClientConfig::web()).map_err(|_| "session setup failed")?;
    let solver = NSigSolver::new();
    let provider = innertube::pot_provider(Default::default(), innertube::WEB_USER_AGENT);
    let options = SegmentVodOptions {
        quality: Quality::Height(720),
        max_store_bytes: 32 << 20,
        ..Default::default()
    };
    let vod = timeout(
        Duration::from_secs(30),
        SegmentVod::open(&session, &solver, provider, &id, &options),
    )
    .await
    .map_err(|_| "open timed out")?
    .map_err(|e| {
        let phase = match e {
            innertube::StreamError::Js(_) => "player script",
            innertube::StreamError::Pot(_) => "attestation",
            _ => "bootstrap",
        };
        format!(
            "{phase} failed: {:?} (HTTP {:?})",
            e.kind(),
            e.http_status()
        )
    })?;
    println!(
        "open_ms={} duration_ms={}",
        started.elapsed().as_millis(),
        vod.duration_ms()
    );
    for video in [true, false] {
        let mut track = vod.track(video, 0);
        let piece = timeout(
            Duration::from_secs(15),
            tokio::task::spawn_blocking(move || track.next_piece()),
        )
        .await
        .map_err(|_| "track timed out")?
        .map_err(|_| "track task failed")?
        .ok_or_else(|| format!("no segment: {:?}", vod.failure().map(|e| e.kind())))?;
        println!(
            "video={video} itag={} start_ms={} bytes={} index={} elapsed_ms={}",
            piece.itag,
            piece.start_ms,
            piece.bytes.len(),
            index(&piece.bytes),
            started.elapsed().as_millis()
        );
    }
    Ok(())
}
