//! Inspect an anonymous VOD without exposing signed links or session material.
use innertube::{ClientConfig, NSigSolver, Quality, SegmentVod, SegmentVodOptions, Session};
use std::time::{Duration, Instant};
use tokio::time::timeout;

mod index;
mod serve;
use index::Index;

fn describe(bytes: &[u8]) -> Result<String, String> {
    let idx = Index::parse(bytes).ok_or("missing or unsupported seek index")?;
    let kind = if idx.webm { "webm" } else { "mp4" };
    Ok(format!(
        "{} segments={} total={} first={:?}",
        kind,
        idx.entries.len(),
        idx.size,
        idx.range(0)
    ))
}

#[tokio::main]
async fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let first = args.next().ok_or("expected a public VOD id")?;
    if first == "--fixture" {
        return serve::serve(
            serve::Track::fixture(&args.next().ok_or("video path")?, true)?,
            serve::Track::fixture(&args.next().ok_or("audio path")?, false)?,
        );
    }
    let serving = first == "--serve";
    let id = if serving {
        args.next().ok_or("missing id")?
    } else {
        first
    };
    let height = args
        .next()
        .map(|s| s.parse::<i32>())
        .transpose()
        .map_err(|_| "height")?
        .unwrap_or(720);
    if id == "--index" {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::io::stdin()
            .take(8 << 20)
            .read_to_end(&mut bytes)
            .map_err(|_| "read error")?;
        println!("{}", describe(&bytes)?);
        return Ok(());
    }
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
        quality: Quality::Height(height),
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
    let vod = std::sync::Arc::new(vod);
    let mut tracks = Vec::new();
    eprintln!(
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
        if serving {
            tracks.push(serve::Track::from_piece(piece, video, vod.clone())?);
            continue;
        }
        println!(
            "video={video} itag={} start_ms={} bytes={} index={} elapsed_ms={}",
            piece.itag,
            piece.start_ms,
            piece.bytes.len(),
            describe(&piece.bytes)?,
            started.elapsed().as_millis()
        );
    }
    if serving {
        let [video, audio] = tracks.try_into().map_err(|_| "missing tracks")?;
        return serve::serve(video, audio);
    }
    Ok(())
}
