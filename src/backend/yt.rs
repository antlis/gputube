//! YouTube data via yt-dlp. Lists are streamed (`--flat-playlist -j`, one JSON entry per line)
//! so the UI can show them page by page. All functions block; run them off the UI thread.

use crate::backend::account::Account;
use crate::backend::store::Config;
use crate::backend::tools;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Video {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub channel_url: Option<String>,
    #[serde(default)]
    pub duration: Option<f64>,
    /// A YouTube Short (vertical, under a minute).
    #[serde(default)]
    pub short: bool,
    /// View count, when the listing has it (search and playlists do; channel tabs and feeds don't).
    #[serde(default)]
    pub views: Option<u64>,
    /// When it was watched ("Dec 5") — only on YouTube history entries.
    #[serde(default)]
    pub watched: Option<String>,
    /// A live stream that is on now (`views` then counts the people watching).
    #[serde(default)]
    pub live: bool,
}

impl Video {
    pub fn url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.id)
    }
    pub fn thumb_url(&self) -> String {
        // 720p, like the card thumbnails a 168 pt recommendation uses on a Retina screen.
        // `thumbs::fetch` falls back to mqdefault for older videos without a 720p image.
        format!("https://i.ytimg.com/vi/{}/hq720.jpg", self.id)
    }
}

/// YouTube's own search filters. yt-dlp's search has none, so these are sent as InnerTube
/// `params` and the ones yt-dlp can see are also applied to its results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SearchFilter {
    pub sort: Sort,
    pub uploaded: Uploaded,
    pub length: VideoLength,
    pub kind: Content,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Relevance,
    UploadDate,
    ViewCount,
    Rating,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Uploaded {
    #[default]
    Any,
    Hour,
    Today,
    Week,
    Month,
    Year,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VideoLength {
    #[default]
    Any,
    Under4Min,
    FourTo20Min,
    Over20Min,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Content {
    /// Videos only, Shorts left out (the default, as before these filters).
    #[default]
    Videos,
    Any,
    Shorts,
}

impl SearchFilter {
    /// Base64 protobuf for InnerTube's `/search` `params` field.
    pub(crate) fn params(self) -> String {
        let mut out = Vec::new();
        if self.sort != Sort::Relevance {
            varint_field(&mut out, 1, self.sort.param());
        }
        let mut filters = Vec::new();
        if self.uploaded != Uploaded::Any {
            varint_field(&mut filters, 1, self.uploaded.param());
        }
        if let Some(kind) = self.kind.param() {
            varint_field(&mut filters, 2, kind);
        }
        if self.length != VideoLength::Any {
            varint_field(&mut filters, 3, self.length.param());
        }
        if !filters.is_empty() {
            out.push(0x12);
            out.push(filters.len() as u8);
            out.extend(filters);
        }
        if out.is_empty() { String::new() } else { crate::backend::proxy::base64(&out) }
    }

    /// Filters yt-dlp can apply without knowing an upload date.
    pub(crate) fn matches(self, video: &Video) -> bool {
        let kind = match self.kind {
            Content::Videos => !video.short,
            Content::Any => true,
            Content::Shorts => video.short,
        };
        let length = match (self.length, video.duration) {
            (VideoLength::Any, _) => true,
            (_, None) => false,
            (VideoLength::Under4Min, Some(s)) => s < 4. * 60.,
            (VideoLength::FourTo20Min, Some(s)) => ((4. * 60.)..=(20. * 60.)).contains(&s),
            (VideoLength::Over20Min, Some(s)) => s > 20. * 60.,
        };
        kind && length
    }
}

fn varint_field(out: &mut Vec<u8>, field: u8, value: u8) {
    out.extend([field << 3, value]);
}

impl Sort {
    fn param(self) -> u8 {
        match self {
            Self::Relevance => 0,
            Self::UploadDate => 1,
            Self::ViewCount => 2,
            Self::Rating => 3,
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Relevance => "Relevance",
            Self::UploadDate => "Upload date",
            Self::ViewCount => "View count",
            Self::Rating => "Rating",
        }
    }
}

impl Uploaded {
    fn param(self) -> u8 {
        match self {
            Self::Any => 0,
            Self::Hour => 1,
            Self::Today => 2,
            Self::Week => 3,
            Self::Month => 4,
            Self::Year => 5,
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Any => "Any time",
            Self::Hour => "Last hour",
            Self::Today => "Today",
            Self::Week => "This week",
            Self::Month => "This month",
            Self::Year => "This year",
        }
    }
}

impl VideoLength {
    fn param(self) -> u8 {
        match self {
            Self::Any => 0,
            Self::Under4Min => 1,
            Self::Over20Min => 2,
            Self::FourTo20Min => 3,
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Any => "Any length",
            Self::Under4Min => "Under 4 min",
            Self::FourTo20Min => "4–20 min",
            Self::Over20Min => "Over 20 min",
        }
    }
}

impl Content {
    fn param(self) -> Option<u8> {
        match self {
            Self::Videos => Some(1),
            Self::Any => None,
            Self::Shorts => Some(9),
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Videos => "Videos",
            Self::Any => "Any",
            Self::Shorts => "Shorts only",
        }
    }
}

/// InnerTube reaction/reply commands attached to one comment.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CommentActions {
    pub like: Vec<String>,
    pub unlike: Vec<String>,
    pub dislike: Vec<String>,
    pub undislike: Vec<String>,
    /// `createReplyParams` / `createCommentParams` for a reply to this comment.
    pub reply: Option<String>,
    /// True when `reply` came from `createCommentParams` (the top-level create endpoint).
    #[serde(default)]
    pub reply_uses_create_comment: bool,
    /// Like counts YouTube sent for the liked and not-liked toolbar states.
    pub likes_if_liked: Option<u64>,
    pub likes_if_unliked: Option<u64>,
}

/// A comment on a video, or one of the replies nested under it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Comment {
    /// YouTube's comment id (stable within the video); empty for old yt-dlp fallback data.
    #[serde(default)]
    pub id: String,
    pub author: String,
    pub text: String,
    pub likes: Option<u64>,
    /// "2 years ago", as YouTube words it.
    pub age: String,
    pub pinned: bool,
    #[serde(default)]
    pub author_id: Option<String>,
    #[serde(default)]
    pub author_avatar: Option<String>,
    #[serde(default)]
    pub verified: bool,
    /// Written by the video's channel (YouTube's creator marker).
    #[serde(default)]
    pub creator: bool,
    /// Hearted by the video's channel.
    #[serde(default)]
    pub creator_heart: bool,
    #[serde(default)]
    pub liked: bool,
    #[serde(default)]
    pub disliked: bool,
    #[serde(default)]
    pub reply_count: Option<u64>,
    /// Replies loaded so far, in YouTube's order.
    #[serde(default)]
    pub replies: Vec<Comment>,
    /// Continuation token for this comment's replies (top-level comments only).
    #[serde(default)]
    pub reply_token: Option<String>,
    /// InnerTube commands for reactions, replies and local count updates.
    #[serde(default)]
    pub actions: CommentActions,
}

/// One of YouTube's comment sort choices, with the token that fetches it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommentSort {
    pub label: String,
    pub token: String,
    #[serde(default)]
    pub selected: bool,
}

/// One page of top-level comments and the metadata around them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CommentPage {
    pub comments: Vec<Comment>,
    pub next: Option<String>,
    /// YouTube's count wording, e.g. "2,464,228 Comments".
    pub total: Option<String>,
    pub sorts: Vec<CommentSort>,
    /// `createCommentParams` for the top-level comment box.
    #[serde(default)]
    pub create_params: Option<String>,
}

/// One page of replies under a top-level comment.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CommentRepliesPage {
    pub replies: Vec<Comment>,
    pub next: Option<String>,
}

/// A subscribed channel or a playlist: a title plus the URL listing its videos.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub url: String,
    /// Channel avatar / playlist cover.
    #[serde(default)]
    pub thumb: Option<String>,
    /// Channel subscriber count, when the listing has it.
    #[serde(default)]
    pub subscribers: Option<u64>,
    /// "Private", "Public" or "Unlisted", for your own playlists.
    #[serde(default)]
    pub privacy: Option<String>,
}

/// A channel's About tab: its description, links and the numbers YouTube shows there.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChannelAbout {
    pub description: String,
    pub links: Vec<ChannelLink>,
    /// Uploaded header avatar and banner images.
    pub avatar: Option<String>,
    pub banner: Option<String>,
    /// Channel handle, including the leading `@`.
    pub handle: Option<String>,
    pub subscribers: Option<u64>,
    pub videos: Option<u64>,
    pub views: Option<u64>,
    /// Display date without the leading "Joined", e.g. "Apr 7, 2017".
    pub joined: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChannelLink {
    pub title: String,
    /// External URL opened when clicked.
    pub url: String,
    /// The short link text YouTube displays.
    pub label: String,
}

/// One page of YouTube search results, split by destination type.
#[derive(Clone, Debug, Default)]
pub struct SearchBundle {
    pub channels: Vec<Group>,
    pub playlists: Vec<Group>,
    pub videos: Vec<Video>,
}

#[derive(Deserialize)]
struct Thumb {
    url: String,
}

#[derive(Deserialize)]
struct Entry {
    playlist_index: Option<usize>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    uploader: Option<String>,
    #[serde(default)]
    channel_url: Option<String>,
    #[serde(default)]
    uploader_url: Option<String>,
    #[serde(default)]
    channel_id: Option<String>,
    #[serde(default)]
    uploader_id: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    view_count: Option<u64>,
    #[serde(default)]
    concurrent_view_count: Option<u64>,
    #[serde(default)]
    is_live: Option<bool>,
    #[serde(default)]
    live_status: Option<String>,
    #[serde(default)]
    channel_follower_count: Option<u64>,
    // Channel tabs list uploads without per-entry channel info; yt-dlp adds the listing's.
    #[serde(default)]
    playlist_channel: Option<String>,
    #[serde(default)]
    playlist_channel_id: Option<String>,
    #[serde(default)]
    thumbnails: Vec<Thumb>,
}

/// Run yt-dlp on `targets`, calling `on` for each entry as soon as yt-dlp prints it.
/// No browser cookies here: signed-in YouTube player APIs return no formats, even for public videos.
/// PYCRYPTODOME_DISABLE_GMP: pycryptodome otherwise hunts for libgmp via ctypes' find_library,
/// which on NixOS shells out to the C compiler and adds ~1.7s to every yt-dlp start.
fn stream(cfg: &Config, targets: &[String], limit: usize, on: impl FnMut(Entry)) -> Result<(), String> {
    stream_with(cfg, targets, limit, true, false, on)
}

/// Lists beyond this cap are asked for without `--playlist-end`, i.e. until exhaustion.
const ALL_VIDEOS: usize = usize::MAX;

fn playlist_end_arg(limit: usize) -> Option<String> {
    (limit != ALL_VIDEOS).then(|| limit.to_string())
}

fn stream_with(_cfg: &Config, targets: &[String], limit: usize, flat: bool, no_playlist: bool, mut on: impl FnMut(Entry)) -> Result<(), String> {
    let mut cmd = crate::backend::prefetch::ytdlp();
    cmd.env("PYCRYPTODOME_DISABLE_GMP", "1")
        .args(["--no-update", "-j", "--no-warnings"]);
    if flat {
        cmd.arg("--flat-playlist");
    }
    if no_playlist {
        cmd.arg("--no-playlist");
    }
    if let Some(end) = playlist_end_arg(limit) {
        cmd.args(["--playlist-end", &end]);
    }
    let mut child = cmd
        .args(targets)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run yt-dlp: {e}"))?;
    let mut any = false;
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        let Ok(mut e) = serde_json::from_str::<Entry>(&line) else { continue };
        e.channel = e.channel.take().or(e.playlist_channel.take());
        e.channel_url = e
            .channel_url
            .take()
            .or_else(|| e.playlist_channel_id.take().map(|id| format!("https://www.youtube.com/channel/{id}")));
        any = true;
        on(e);
    }
    let mut err = String::new();
    let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    if ok || any { Ok(()) } else { Err(short_error(&err)) }
}

/// One page of top-level comments: InnerTube pages by continuation, so a large thread
/// doesn't refetch everything from the start. yt-dlp can only answer the first page (one JSON
/// document at the end), with no replies.
pub fn comments(cfg: &Config, video_id: &str, continuation: Option<&str>, limit: usize) -> Result<CommentPage, String> {
    let start = std::time::Instant::now();
    if let Some(page) = debug_comment_page(continuation) {
        return page;
    }
    match any_account(cfg, |a| a.comments(video_id, continuation)) {
        Ok(page) => {
            yt_timing_comments(&format!("innertube comments ({})", page.comments.len()), start);
            return Ok(page);
        }
        Err(e) if continuation.is_none() => yt_timing_comments(&format!("innertube comments failed ({e})"), start),
        Err(e) => return Err(e),
    }
    #[derive(Deserialize)]
    struct Info {
        #[serde(default)]
        comments: Option<Vec<Raw>>,
    }
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        author: Option<String>,
        #[serde(default)]
        author_id: Option<String>,
        #[serde(default)]
        author_thumbnail: Option<String>,
        #[serde(default)]
        author_is_uploader: bool,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        like_count: Option<u64>,
        #[serde(default, rename = "_time_text")]
        time_text: Option<String>,
        #[serde(default)]
        is_pinned: bool,
    }
    let out = crate::backend::prefetch::ytdlp()
        .env("PYCRYPTODOME_DISABLE_GMP", "1")
        .args(["--no-update", "--no-warnings", "--skip-download", "--write-comments", "-j", "--no-playlist"])
        .args(["--extractor-args", &format!("youtube:max_comments={limit},{limit},0,0;comment_sort=top")])
        .arg(format!("https://www.youtube.com/watch?v={video_id}"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run yt-dlp: {e}"))?;
    if !out.status.success() {
        return Err(short_error(&String::from_utf8_lossy(&out.stderr)));
    }
    let info: Info = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let comments = info.comments.unwrap_or_default().into_iter().map(|c| Comment {
        id: c.id.unwrap_or_default(),
        author: c.author.unwrap_or_default(),
        text: c.text.unwrap_or_default(),
        likes: c.like_count,
        age: c.time_text.unwrap_or_default(),
        pinned: c.is_pinned,
        author_id: c.author_id,
        author_avatar: c.author_thumbnail,
        creator: c.author_is_uploader,
        ..Default::default()
    }).collect::<Vec<_>>();
    yt_timing_comments(&format!("yt-dlp comments ({})", comments.len()), start);
    Ok(CommentPage { comments, ..Default::default() })
}

/// One page of replies under a top-level comment. yt-dlp doesn't expose reply continuations;
/// when InnerTube can't answer, the UI shows the thread's error and Retry.
pub fn comment_replies(cfg: &Config, continuation: &str) -> Result<CommentRepliesPage, String> {
    let start = std::time::Instant::now();
    if let Some(page) = debug_comment_replies(continuation) {
        return page;
    }
    let page = any_account(cfg, |a| a.comment_replies(continuation))?;
    yt_timing_comments(&format!("innertube comment replies ({})", page.replies.len()), start);
    Ok(page)
}

/// Post a top-level comment (`reply == false`) or a reply. Comment writes use the
/// WEB InnerTube session, which needs browser/cookies-file auth (not TV OAuth).
pub fn create_comment(cfg: &Config, params: &str, reply: bool, reply_uses_create_comment: bool, text: &str) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Enter a comment first".into());
    }
    let reply_via_reply_endpoint = reply && !reply_uses_create_comment;
    if let Some(result) = debug_comment_write(if reply_via_reply_endpoint { "create_comment_reply" } else { "create_comment" }, params, text, &[]) {
        return result;
    }
    if !cfg.has_cookie_auth() {
        return Err("Sign in with browser cookies to post comments on YouTube".into());
    }
    crate::backend::account::with_shared(cfg, |a| {
        if reply_via_reply_endpoint { a.post_comment_reply(params, text) } else { a.post_comment(params, text) }
    })
}

/// Like/dislike or remove a reaction using InnerTube `performCommentActionEndpoint` tokens.
pub fn react_to_comment(cfg: &Config, actions: &[String]) -> Result<(), String> {
    if actions.is_empty() {
        return Err("This comment has no reaction action".into());
    }
    if let Some(result) = debug_comment_write("perform_comment_action", "", "", actions) {
        return result;
    }
    if !cfg.has_cookie_auth() {
        return Err("Sign in with browser cookies to react to comments on YouTube".into());
    }
    crate::backend::account::with_shared(cfg, |a| a.perform_comment_action(actions))
}

#[cfg(debug_assertions)]
fn debug_comment_write(kind: &str, params: &str, text: &str, actions: &[String]) -> Option<Result<(), String>> {
    let path = std::env::var_os("GPUTUBE_COMMENTS_WRITE_FIXTURE")?;
    let line = serde_json::json!({ "kind": kind, "params": params, "text": text, "actions": actions });
    let result = std::fs::OpenOptions::new().create(true).append(true).open(path)
        .and_then(|mut f| writeln!(f, "{line}"))
        .map_err(|e| format!("comments write fixture: {e}"));
    Some(result)
}

#[cfg(not(debug_assertions))]
fn debug_comment_write(_kind: &str, _params: &str, _text: &str, _actions: &[String]) -> Option<Result<(), String>> {
    None
}

#[cfg(debug_assertions)]
fn debug_comments_fixture() -> Option<serde_json::Value> {
    let path = std::env::var_os("GPUTUBE_COMMENTS_FIXTURE")?;
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(not(debug_assertions))]
fn debug_comments_fixture() -> Option<serde_json::Value> { None }

fn debug_comment_page(continuation: Option<&str>) -> Option<Result<CommentPage, String>> {
    let fixture = debug_comments_fixture()?;
    let key = continuation.unwrap_or("");
    Some(fixture["pages"].get(key).cloned().ok_or_else(|| format!("comments fixture has no page for {key:?}")).and_then(|page| serde_json::from_value(page).map_err(|e| format!("comments fixture: {e}"))))
}

fn debug_comment_replies(continuation: &str) -> Option<Result<CommentRepliesPage, String>> {
    let fixture = debug_comments_fixture()?;
    Some(fixture["replies"].get(continuation).cloned().ok_or_else(|| format!("comments fixture has no replies for {continuation:?}")).and_then(|page| serde_json::from_value(page).map_err(|e| format!("comments fixture: {e}"))))
}

fn yt_timing_comments(note: &str, start: std::time::Instant) {
    let _ = timing(note, start);
}

/// A video's description, as its uploader wrote it; `on` gets it once (empty when there is none).
pub fn description(cfg: &Config, video_id: &str, on: &mut dyn FnMut(String)) -> Result<(), String> {
    let start = std::time::Instant::now();
    match any_account(cfg, |a| a.description(video_id)) {
        Ok(text) => {
            timing("innertube description", start);
            on(text);
            return Ok(());
        }
        Err(e) => timing(&format!("innertube description failed ({e})"), start),
    }
    #[derive(Deserialize)]
    struct Info {
        #[serde(default)]
        description: Option<String>,
    }
    let out = crate::backend::prefetch::ytdlp()
        .env("PYCRYPTODOME_DISABLE_GMP", "1")
        .args(["--no-update", "--no-warnings", "--skip-download", "-j", "--no-playlist"])
        .arg(format!("https://www.youtube.com/watch?v={video_id}"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run yt-dlp: {e}"))?;
    if !out.status.success() {
        return Err(short_error(&String::from_utf8_lossy(&out.stderr)));
    }
    let info: Info = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    on(info.description.unwrap_or_default().trim().to_string());
    Ok(())
}

pub fn short_error(stderr: &str) -> String {
    let line = stderr.lines().rev().find(|l| l.starts_with("ERROR")).unwrap_or(stderr.trim());
    let line = line.trim_start_matches("ERROR: ");
    // Drop the "[extractor] " prefix and yt-dlp's long help text after the first sentence.
    let line = line.split_once("] ").map_or(line, |(_, rest)| rest);
    line.split(". ").next().unwrap_or(line).to_string()
}

pub(super) fn resolved_video(id: &str, json: &[u8]) -> Option<Video> {
    let entry: Entry = serde_json::from_slice(json).ok()?;
    if entry.id.as_deref() != Some(id) || entry.live_status.as_deref() != Some("not_live")
        || entry.is_live == Some(true)
        || entry.title.as_deref().is_none_or(|t| t.is_empty() || t == id)
    {
        return None;
    }
    to_video(entry)
}

fn to_video(e: Entry) -> Option<Video> {
    let id = e.id?;
    // Shorts/channels/playlists also show up in feeds; keep plain 11-char video ids.
    if id.len() != 11 {
        return None;
    }
    let live = e.is_live == Some(true) || e.live_status.as_deref() == Some("is_live");
    Some(Video {
        short: e.url.as_deref().is_some_and(|u| u.contains("/shorts/")),
        title: e.title.unwrap_or_else(|| id.clone()),
        id,
        channel: e.channel.or(e.uploader),
        channel_url: e.channel_url
            .or(e.uploader_url)
            .or_else(|| e.channel_id.or(e.uploader_id).filter(|id| id.starts_with("UC")).map(|id| format!("https://www.youtube.com/channel/{id}"))),
        duration: e.duration,
        views: if live { e.concurrent_view_count } else { e.view_count },
        watched: None,
        live,
    })
}

fn videos(cfg: &Config, target: &str, limit: usize, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    let start = std::time::Instant::now();
    let r = stream(cfg, &[target.to_string()], limit, |e| to_video(e).into_iter().for_each(&mut *on));
    timing(&format!("yt-dlp {target}"), start);
    r
}

/// `GPUTUBE_TIMING=1`: log how long each list took and which way it came, on stderr.
/// The yt-dlp runs mpv starts write to the app's stderr too (`TIMING_TO`).
pub fn timing(what: &str, start: std::time::Instant) {
    if !timing_on() {
        return;
    }
    let line = format!("gputube: {what}: {} ms\n", start.elapsed().as_millis());
    let open = |path: std::ffi::OsString| std::fs::OpenOptions::new().append(true).create(true).open(path).ok();
    // A run the app can't be reached from (mpv's, if /proc says no) notes it in the cache folder.
    let fallback = || open(crate::backend::store::cache_dir().join("timing.log").into());
    let file = match std::env::var_os(TIMING_TO) {
        Some(to) => open(to).or_else(fallback),
        // A yt-dlp run whose stderr nobody reads (mpv keeps it).
        None if std::env::var_os(crate::backend::prefetch::ENV).is_some() => fallback(),
        None => None,
    };
    match file {
        Some(mut f) => drop(std::io::Write::write_all(&mut f, line.as_bytes())),
        None => eprint!("{line}"),
    }
}

pub const TIMING_TO: &str = "GPUTUBE_TIMING_TO";

pub fn timing_on() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("GPUTUBE_TIMING").is_some_and(|v| v != "0"));
    *ON
}

/// A list asked of YouTube's own API first (one request per page, no yt-dlp start-up), and of
/// yt-dlp when that fails or finds nothing. Once videos arrived they are kept, never fetched twice.
fn fast_first(
    what: &str,
    ask: impl FnOnce(&mut dyn FnMut(Video)) -> Result<usize, String>,
    on: &mut dyn FnMut(Video),
    fallback: impl FnOnce(&mut dyn FnMut(Video)) -> Result<(), String>,
) -> Result<(), String> {
    let start = std::time::Instant::now();
    let mut first = None;
    let mut counted = |v: Video| {
        first.get_or_insert_with(|| start.elapsed().as_millis());
        on(v)
    };
    let r = ask(&mut counted);
    match r {
        Ok(n) if n > 0 => {
            timing(&format!("innertube {what} ({n}, first shown after {} ms)", first.unwrap_or(0)), start);
            Ok(())
        }
        r => {
            if let Err(e) = r {
                timing(&format!("innertube {what} failed ({e})"), start);
                // yt-dlp would fail on the same login, only less clearly.
                if e == crate::backend::account::SIGNED_OUT {
                    return Err(e);
                }
            }
            fallback(on)
        }
    }
}

/// The InnerTube browse id of a list yt-dlp would be given `url` for: the subscriptions feed and
/// playlists. Channels and anything else stay with yt-dlp.
fn browse_id(url: &str) -> Option<String> {
    match url {
        ":ytsubs" => return Some("FEsubscriptions".into()),
        ":ytwatchlater" => return Some("VLWL".into()),
        ":ytrec" => return Some("FEwhat_to_watch".into()),
        _ => {}
    }
    let list = url.strip_prefix("https://www.youtube.com/playlist?list=")?;
    let list = list.split('&').next()?;
    (!list.is_empty() && list.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| format!("VL{list}"))
}

/// The channel page's base URL without its tab suffix (`/videos`, `/shorts`, `/streams`,
/// `/playlists` or `/about`), still a link for YouTube to resolve.
fn channel_page(url: &str) -> Option<String> {
    fn valid(path: &str) -> bool {
        match path.strip_prefix("channel/") {
            Some(id) => id.starts_with("UC") && !id.contains('/'),
            None if path.starts_with('@') => !path[1..].is_empty() && !path[1..].contains('/'),
            None => ["c/", "user/"].iter().any(|prefix| path.strip_prefix(prefix).is_some_and(|name| !name.is_empty() && !name.contains('/'))),
        }
    }
    let url = url.split(['?', '#']).next()?.trim_end_matches('/');
    let path = url.strip_prefix("https://www.youtube.com/")?;
    let path = ["/videos", "/shorts", "/streams", "/playlists", "/about"]
        .iter()
        .find_map(|suffix| path.strip_suffix(suffix).filter(|base| valid(base)))
        .unwrap_or(path);
    valid(path).then(|| format!("https://www.youtube.com/{path}"))
}

/// A channel tab's link (`…/channel/UC…/videos`, `…/@handle/shorts`, `…/c/name/streams`): the
/// channel id, or else the channel page's link for YouTube to resolve, and the tab.
fn channel_target(url: &str) -> Option<(String, crate::backend::account::ChannelTab)> {
    use crate::backend::account::ChannelTab;
    let path = url.strip_prefix("https://www.youtube.com/")?;
    let (page, tab) = path.trim_end_matches('/').rsplit_once('/')?;
    let tab = match tab {
        "videos" => ChannelTab::Videos,
        "shorts" => ChannelTab::Shorts,
        "streams" => ChannelTab::Live,
        _ => return None,
    };
    let channel = match page.strip_prefix("channel/") {
        Some(id) if id.starts_with("UC") && !id.contains('/') => id.to_string(),
        Some(_) => return None,
        None if page.starts_with('@') || page.starts_with("c/") || page.starts_with("user/") => format!("https://www.youtube.com/{page}"),
        None => return None,
    };
    Some((channel, tab))
}

/// The account a list that needs no login asks with: yours when connected (as on the site),
/// else none.
fn any_account<R>(cfg: &Config, mut f: impl FnMut(&Account) -> Result<R, String>) -> Result<R, String> {
    match cfg.has_auth() {
        true => crate::backend::account::with_shared(cfg, f),
        false => f(&Account::anonymous()),
    }
}

/// A list by its yt-dlp target, via InnerTube when it has a browse id or is a channel tab.
fn list(cfg: &Config, target: &str, limit: usize, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    if let Some((channel, tab)) = channel_target(target) {
        return fast_first(target, |on| any_account(cfg, |a| a.channel_videos(&channel, tab, limit, on)), on, |on| videos(cfg, target, limit, on));
    }
    let Some(id) = browse_id(target) else { return videos(cfg, target, limit, on) };
    if matches!(cfg.auth, crate::backend::auth::Auth::Device) {
        let start = std::time::Instant::now();
        let n = crate::backend::account::with_shared(cfg, |a| a.browse_videos(&id, limit, &mut *on))?;
        return Ok(timing(&format!("innertube {target} ({n})"), start));
    }
    fast_first(
        target,
        // Nothing at all may mean kept cookies that YouTube no longer takes as a login.
        |on| crate::backend::account::with_shared(cfg, |a| a.browse_videos(&id, limit, on).and_then(|n| if n > 0 { Ok(n) } else { Err("empty".into()) })),
        on,
        |on| videos(cfg, target, limit, on),
    )
}

fn thumb(e: &Entry) -> Option<String> {
    let url = &e.thumbnails.first()?.url;
    Some(if url.starts_with("//") { format!("https:{url}") } else { url.clone() })
}

/// Subscribed channels, in YouTube's order (the UI sorts them once complete).
pub fn subscriptions(cfg: &Config, on: &mut dyn FnMut(Group)) -> Result<(), String> {
    let start = std::time::Instant::now();
    if matches!(cfg.auth, crate::backend::auth::Auth::Device) {
        let n = crate::backend::account::with_shared(cfg, |a| a.subscribed_channels(&mut *on))?;
        return Ok(timing(&format!("innertube channels ({n})"), start));
    }
    match crate::backend::account::with_shared(cfg, |a| a.subscribed_channels(&mut *on).and_then(|n| if n > 0 { Ok(n) } else { Err("empty".into()) })) {
        Ok(n) => return Ok(timing(&format!("innertube channels ({n})"), start)),
        Err(e) => {
            timing(&format!("innertube channels failed ({e})"), start);
            if e == crate::backend::account::SIGNED_OUT {
                return Err(e);
            }
        }
    }
    stream(cfg, &["https://www.youtube.com/feed/channels".to_string()], 5000, |e| {
        let thumb = thumb(&e);
        let (Some(id), Some(url)) = (e.id, e.channel_url.or(e.url)) else { return };
        let title = e.title.map(|t| t.trim().to_string()).unwrap_or_else(|| url.clone());
        on(Group { id, title, url: format!("{url}/videos"), thumb, subscribers: e.channel_follower_count, privacy: None });
    })
}

/// Latest uploads of all subscribed channels, newest first.
pub fn feed(cfg: &Config, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    list(cfg, ":ytsubs", 150, on)
}

/// Streams that are live now across every subscribed channel. YouTube's subscriptions feed
/// doesn't include every ongoing stream, so each channel's own Live tab is asked, a few at a time.
pub fn live_subscriptions(cfg: &Config, channels: &[String], on: &mut dyn FnMut(Video)) -> Result<(), String> {
    if channels.is_empty() {
        return Ok(());
    }
    let account = match cfg.has_auth() {
        true => crate::backend::account::shared(cfg)?,
        false => Arc::new(Account::anonymous()),
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Vec<Video>)>();
    // Asking ~1000 subscribed channels one by one is latency-bound; most answer without a live
    // stream, so overlap many more requests instead of waiting on 8 at a time.
    let workers = 32.min(channels.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let account = account.clone();
            let next = &next;
            let tx = tx.clone();
            scope.spawn(move || loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(channel) = channels.get(i) else { break };
                let mut found = Vec::new();
                if account
                    .channel_videos(channel, crate::backend::account::ChannelTab::Live, 10, &mut |v| {
                        if v.live {
                            found.push(v);
                        }
                    })
                    .is_ok()
                {
                    // Within a channel, the most-watched stream first.
                    found.sort_by(|a, b| b.views.unwrap_or(0).cmp(&a.views.unwrap_or(0)));
                    if !found.is_empty() {
                        let _ = tx.send((i, found));
                    }
                }
            });
        }
        drop(tx);
        // Emit each channel's streams as soon as that channel answers: the Live list fills in
        // while slower channels are still loading instead of waiting for the last one.
        let mut seen = std::collections::HashSet::new();
        for (_i, found) in rx {
            for v in found {
                if seen.insert(v.id.clone()) {
                    on(v);
                }
            }
        }
    });
    Ok(())
}

/// The login-gated path works: one entry from the subscriptions feed. Used by the
/// Connect panel's check, so it must fail loudly when the cookies are not accepted.
/// The one yt-dlp run that passes them: `stream` leaves them out on purpose (signed-in
/// player answers carry no formats), and the feed answers "Login details are needed"
/// without a login.
pub fn auth_probe(cfg: &Config) -> Result<(), String> {
    if matches!(cfg.auth, crate::backend::auth::Auth::Device) {
        return crate::backend::account::with_shared(cfg, |a| a.me().map(drop));
    }
    let out = crate::backend::prefetch::ytdlp()
        .env("PYCRYPTODOME_DISABLE_GMP", "1")
        .args(["--no-update", "--flat-playlist", "-j", "--no-warnings", "--playlist-end", "1"])
        .args(cfg.cookie_args())
        .arg(":ytsubs")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run yt-dlp: {e}"))?;
    if out.status.success() && !out.stdout.is_empty() {
        return Ok(());
    }
    Err(short_error(&String::from_utf8_lossy(&out.stderr)))
}

/// YouTube's watch history, newest first, with the day of each entry. Asked of YouTube
/// directly: yt-dlp's `:ythistory` leaves out Shorts and some recent entries. Falls back to
/// yt-dlp when the account can't be reached that way. The returned token fetches the next page;
/// the yt-dlp fallback has none.
pub fn history(cfg: &Config, account: Option<Arc<Account>>, limit: usize, on: &mut dyn FnMut(Video)) -> Result<Option<String>, String> {
    let device = matches!(cfg.auth, crate::backend::auth::Auth::Device);
    let page = match account {
        Some(a) => a.history(limit),
        None => crate::backend::account::with_shared(cfg, |a| a.history(limit)),
    };
    match page {
        Ok(page) if !page.videos.is_empty() => {
            page.videos.into_iter().for_each(on);
            Ok(page.next)
        }
        // A TV login has no yt-dlp cookie to fall back to; an empty history is a valid answer.
        Ok(page) if device => Ok(page.next),
        Err(e) if e == crate::backend::account::SIGNED_OUT || device => Err(e),
        _ => videos(cfg, ":ythistory", limit, on).map(|_| None),
    }
}

/// The history page after `token` (only the InnerTube path has pages).
pub fn history_more(cfg: &Config, account: Option<Arc<Account>>, token: &str, limit: usize, on: &mut dyn FnMut(Video)) -> Result<Option<String>, String> {
    let page = match account {
        Some(a) => a.history_more(token, limit),
        None => crate::backend::account::with_shared(cfg, |a| a.history_more(token, limit)),
    }?;
    page.videos.into_iter().for_each(on);
    Ok(page.next)
}

/// A page of recommendations plus YouTube's continuation, feedback tokens and filter chips.
#[derive(Clone, Debug, Default)]
pub struct RecommendationPage {
    pub next: Option<String>,
    /// More continuation tokens to follow after `next` (TV home shelves after its feed ends).
    pub more: Vec<String>,
    pub feedback: std::collections::HashMap<String, crate::backend::account::RecommendationFeedback>,
    pub chips: Vec<crate::backend::account::BrowseChip>,
}

/// The signed-in home feed's first page, with its continuation token for later scrolls. Falls
/// back to yt-dlp's `:ytrec` (which has no continuation) if InnerTube has nothing usable.
pub fn recommendations_first(cfg: &Config, limit: usize, on: &mut dyn FnMut(Video)) -> Result<RecommendationPage, String> {
    if let Some(result) = debug_recs_page(None, None, limit, on) {
        return result;
    }
    let start = std::time::Instant::now();
    let result = crate::backend::account::with_shared(cfg, |a| a.browse_page(Some("FEwhat_to_watch"), None, None, limit));
    match result {
        Ok(page) if !page.videos.is_empty() => {
            let count = page.videos.len();
            for video in page.videos {
                on(video);
            }
            timing(&format!("innertube recommendations ({count})"), start);
            Ok(RecommendationPage { next: page.next, more: page.more, feedback: page.feedback, chips: page.chips })
        }
        Err(e) if e == crate::backend::account::SIGNED_OUT => Err(e),
        other => {
            if let Err(e) = other {
                timing(&format!("innertube recommendations failed ({e})"), start);
            }
            videos(cfg, ":ytrec", limit, on).map(|_| RecommendationPage::default())
        }
    }
}

/// One later page of the signed-in home feed from the token `recommendations_first` or an
/// earlier call returned.
pub fn recommendations_more(cfg: &Config, token: &str, limit: usize, on: &mut dyn FnMut(Video)) -> Result<RecommendationPage, String> {
    if let Some(result) = debug_recs_page(None, Some(token), limit, on) {
        return result;
    }
    let start = std::time::Instant::now();
    let page = crate::backend::account::with_shared(cfg, |a| a.browse_page(None, None, Some(token), limit))?;
    let count = page.videos.len();
    for video in page.videos {
        on(video);
    }
    timing(&format!("innertube recommendations more ({count})"), start);
    Ok(RecommendationPage { next: page.next, more: page.more, feedback: page.feedback, chips: page.chips })
}

/// One page of a Recommended filter chip: browse params or the chip's continuation token.
pub fn recommendations_chip(cfg: &Config, params: Option<&str>, token: Option<&str>, limit: usize, on: &mut dyn FnMut(Video)) -> Result<RecommendationPage, String> {
    if let Some(result) = debug_recs_page(params, token, limit, on) {
        return result;
    }
    if params.is_none() && token.is_none() {
        return Err("missing recommendations filter".into());
    }
    let start = std::time::Instant::now();
    let page = crate::backend::account::with_shared(cfg, |a| a.browse_page(params.map(|_| "FEwhat_to_watch"), params, token, limit))?;
    let count = page.videos.len();
    for video in page.videos {
        on(video);
    }
    timing(&format!("innertube recommendations filter ({count})"), start);
    Ok(RecommendationPage { next: page.next, more: page.more, feedback: page.feedback, chips: page.chips })
}

/// Debug/UI-test fixture: `GPUTUBE_RECS_FIXTURE` points to a JSON map of pages keyed by
/// "all", a chip's browse params, or a continuation token, each with videos/next/chips.
#[cfg(debug_assertions)]
fn debug_recs_page(params: Option<&str>, token: Option<&str>, limit: usize, on: &mut dyn FnMut(Video)) -> Option<Result<RecommendationPage, String>> {
    let path = std::env::var_os("GPUTUBE_RECS_FIXTURE")?;
    let read = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let Some(fixture) = read else {
        return Some(Err("recommendations fixture is unreadable".into()));
    };
    let key = token.filter(|t| !t.is_empty()).or(params.filter(|p| !p.is_empty())).unwrap_or("all");
    let Some(page) = fixture["pages"].get(key) else {
        return Some(Err(format!("recommendations fixture has no page for {key:?}")));
    };
    let videos: Vec<Video> = match serde_json::from_value(page["videos"].clone()) {
        Ok(v) => v,
        Err(e) => return Some(Err(format!("recommendations fixture: {e}"))),
    };
    let chips: Vec<crate::backend::account::BrowseChip> = match serde_json::from_value(page.get("chips").cloned().unwrap_or_else(|| serde_json::json!([]))) {
        Ok(c) => c,
        Err(e) => return Some(Err(format!("recommendations fixture: {e}"))),
    };
    for video in videos.into_iter().take(limit) {
        on(video);
    }
    Some(Ok(RecommendationPage {
        next: page["next"].as_str().filter(|s| !s.is_empty()).map(String::from),
        more: page["more"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().filter(|s| !s.is_empty()).map(String::from))
            .collect(),
        feedback: std::collections::HashMap::new(),
        chips,
    }))
}

#[cfg(not(debug_assertions))]
fn debug_recs_page(_params: Option<&str>, _token: Option<&str>, _limit: usize, _on: &mut dyn FnMut(Video)) -> Option<Result<RecommendationPage, String>> {
    None
}

/// Send YouTube's own negative recommendation feedback for a token from `RecommendationPage`.
pub fn recommendation_feedback(cfg: &Config, token: &str) -> Result<(), String> {
    crate::backend::account::with_shared(cfg, |a| a.recommendation_feedback(token))
}

/// Fallback "recommendations" without login: latest uploads of the given channel.
pub fn channel_uploads(cfg: &Config, channel_url: &str, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    list(cfg, &format!("{}/videos", channel_url.trim_end_matches('/')), 40, on)
}

/// The logged-out home: a shuffled mix of random topic searches. YouTube's own home feed,
/// trending and popular pages all require a login, so anonymous sessions get this instead.
pub fn anonymous(cfg: &Config, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    const TOPICS: &[&str] = &[
        "official music video",
        "video game gameplay",
        "space science documentary",
        "cooking recipe",
        "funny moments compilation",
        "football highlights",
        "tech review",
        "nature wildlife",
        "travel vlog",
        "car review",
        "history documentary",
        "stand up comedy",
        "diy woodworking",
        "movie trailer",
        "coding tutorial",
        "art timelapse",
    ];
    topic_feed(cfg, TOPICS.to_vec(), None, on)
}

pub fn parse_topics(input: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    input.split(',').map(str::trim)
        .filter(|t| !t.is_empty() && seen.insert(t.to_lowercase()))
        .map(str::to_owned).collect()
}

pub fn topic_recommendations(cfg: &Config, topics: Vec<String>, mix: bool, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    topic_feed(cfg, topics.iter().map(String::as_str).collect(), Some(mix), on)
}

fn ranked_topics(mut rows: Vec<(usize, Video)>, mix: bool) -> Vec<Video> {
    // yt-dlp numbers results separately for each search. Stable sorting gives
    // each topic a turn at every rank, even when some searches return fewer rows.
    if mix {
        rows.sort_by_key(|(rank, _)| *rank);
    }
    let mut seen = std::collections::HashSet::new();
    rows.into_iter().map(|(_, v)| v).filter(|v| seen.insert(v.id.clone())).collect()
}

fn topic_feed(cfg: &Config, mut pool: Vec<&str>, mix: Option<bool>, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    if pool.is_empty() {
        return Ok(());
    }
    // No rand dependency: a xorshift seeded from the process's (randomized) hash state.
    let mut state = {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        let mut h = RandomState::new().build_hasher();
        h.write_u64(std::process::id() as u64);
        h.finish() | 1
    };
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    // Five distinct topics, picked by partial Fisher-Yates.
    let count = pool.len().min(5);
    for i in 0..count {
        let j = i + (next() as usize % (pool.len() - i));
        pool.swap(i, j);
    }
    let targets: Vec<String> = pool[..count].iter().map(|t| format!("ytsearch15:{t}")).collect();
    let mut rows = Vec::new();
    stream(cfg, &targets, 20, |e| {
        let rank = e.playlist_index.unwrap_or(usize::MAX);
        if let Some(v) = to_video(e) {
            rows.push((rank, v));
        }
    })?;
    let mut found = ranked_topics(rows, mix.unwrap_or(false));
    if mix.is_none() {
        // Keep the anonymous home fully shuffled.
        for i in (1..found.len()).rev() {
            found.swap(i, (next() as usize) % (i + 1));
        }
    }
    found.into_iter().for_each(on);
    Ok(())
}

/// A link to one YouTube video, with the start time the link carries.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoLink {
    pub id: String,
    pub start: Option<f64>,
}

/// What a pasted YouTube link points to.
#[derive(Clone, Debug, PartialEq)]
pub enum YtLink {
    Video(VideoLink),
    /// `url` is the channel's page without a tab, e.g. https://www.youtube.com/@mkbhd.
    Channel { url: String },
    Playlist(String),
}

/// A link split into host (without www. / m. / music.), path (no leading slash), query and fragment.
struct LinkParts<'a> {
    host: &'a str,
    path: &'a str,
    query: &'a str,
    fragment: &'a str,
}

impl LinkParts<'_> {
    fn param(&self, key: &str) -> Option<&str> {
        self.query.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| v)
    }
}

fn link_parts(text: &str) -> Option<LinkParts<'_>> {
    let text = text.trim();
    if text.contains(char::is_whitespace) {
        return None;
    }
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")).unwrap_or(text);
    let (host, path_query) = rest.split_once('/')?;
    let host = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("m."))
        .or_else(|| host.strip_prefix("music."))
        .unwrap_or(host);
    let (path_query, fragment) = path_query.split_once('#').unwrap_or((path_query, ""));
    let (path, query) = path_query.split_once('?').unwrap_or((path_query, ""));
    Some(LinkParts { host, path, query, fragment })
}

fn is_id_chars(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The video a pasted YouTube link points to: `watch?v=`, `youtu.be/`, `/shorts/`, `/live/`,
/// `/embed/` (with or without the scheme), and a start time from `t=` / `start=`.
pub fn parse_video_link(text: &str) -> Option<VideoLink> {
    let p = link_parts(text)?;
    let id = match p.host {
        "youtu.be" => p.path.split('/').next(),
        "youtube.com" | "youtube-nocookie.com" => {
            let mut parts = p.path.split('/');
            match parts.next()? {
                "watch" => p.param("v"),
                "shorts" | "live" | "embed" | "v" => parts.next(),
                _ => None,
            }
        }
        _ => None,
    }?;
    if id.len() != 11 || !is_id_chars(id) {
        return None;
    }
    let start = p.param("t").or_else(|| p.param("start")).or_else(|| p.fragment.strip_prefix("t=")).and_then(parse_offset);
    Some(VideoLink { id: id.to_string(), start: start.filter(|t| *t > 0.) })
}

/// A pasted YouTube link: a video (also `watch?v=…&list=…`, which plays the video), a channel
/// (`/@handle`, `/channel/UC…`, `/c/name`, `/user/name`) or a playlist (`/playlist?list=`).
pub fn parse_link(text: &str) -> Option<YtLink> {
    if let Some(video) = parse_video_link(text) {
        return Some(YtLink::Video(video));
    }
    let p = link_parts(text)?;
    if p.host != "youtube.com" {
        return None;
    }
    let mut parts = p.path.split('/');
    let (first, second) = (parts.next()?, parts.next().unwrap_or(""));
    let channel = |path: String| Some(YtLink::Channel { url: format!("https://www.youtube.com/{path}") });
    match first {
        "playlist" => p.param("list").filter(|l| l.len() >= 2 && is_id_chars(l)).map(|l| YtLink::Playlist(l.to_string())),
        "channel" if second.len() == 24 && second.starts_with("UC") && is_id_chars(second) => channel(format!("channel/{second}")),
        "c" | "user" if !second.is_empty() => channel(format!("{first}/{second}")),
        h if h.len() > 1 && h.starts_with('@') => channel(h.to_string()),
        _ => None,
    }
}

/// "90", "90s" or "1h2m3s" in seconds.
fn parse_offset(s: &str) -> Option<f64> {
    if let Ok(n) = s.parse::<u64>() {
        return Some(n as f64);
    }
    let (mut total, mut num) = (0u64, String::new());
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let n: u64 = num.parse().ok()?;
        num.clear();
        total += n * match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
    }
    num.is_empty().then_some(total as f64)
}

fn caption_lock(key: String) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<Mutex<std::collections::HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(|| Mutex::new(Default::default()));
    let mut locks = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    locks.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
}

/// The captions of a video as a .vtt file in `dir` (the first of `langs` that exists), downloaded
/// by yt-dlp and cached there. mpv can't fetch them itself: YouTube answers its request with
/// HTTP 429 and only serves yt-dlp's browser-like one. `Ok(None)`: no captions in those languages.
pub fn subtitles(cfg: &Config, id: &str, langs: &str, auto: bool, dir: &std::path::Path) -> Result<Option<std::path::PathBuf>, String> {
    // Subtitles and a transcript prefetch for the same video can ask together: one downloads,
    // the other waits and then finds the cache.
    let lock = caption_lock(format!("{}:{id}", dir.display()));
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    let langs: Vec<&str> = langs.split(',').map(str::trim).filter(|l| !l.is_empty()).collect();
    let find = || langs.iter().map(|l| dir.join(format!("{id}.{l}.vtt"))).find(|p| p.exists());
    // The auto-generated original-language track, kept when YouTube refuses a translated one.
    let prefix = format!("{id}.");
    let original = || {
        std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix) && n.ends_with("-orig.vtt"))
        })
    };
    // Rewrites YouTube's rolling auto-captions (once: a tidied file has no word times left).
    let tidy = |file: &std::path::Path| {
        if let Some(text) = std::fs::read_to_string(file).ok().as_deref().and_then(tidy_auto_captions) {
            let _ = std::fs::write(file, text);
        }
    };
    if let Some(file) = find().or_else(|| auto.then(|| original()).flatten()) {
        tidy(&file);
        return Ok(Some(file));
    }
    let _ = std::fs::create_dir_all(dir);
    // Old caption files go: two weeks.
    let old = std::time::Duration::from_secs(14 * 24 * 3600);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let aged = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e > old);
        if aged {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let fetch = |langs: &str| {
        crate::backend::prefetch::ytdlp()
            .env("PYCRYPTODOME_DISABLE_GMP", "1")
            .args(["--no-update", "--no-warnings", "--skip-download", "--no-playlist", "--write-subs"])
            .args(auto.then_some("--write-auto-subs"))
            .args(["--sub-format", "vtt", "--sub-langs", langs])
            .arg("-o")
            .arg(dir.join("%(id)s.%(ext)s"))
            .arg(format!("https://www.youtube.com/watch?v={id}"))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run yt-dlp: {e}"))
    };
    // YouTube answers HTTP 429 when it limits caption requests, often only for a moment (a
    // video's captions can come as a handful of pieces, each limited): try again after a few
    // seconds, then longer. Translated auto-captions are refused outright, while the original
    // auto track usually downloads: ask for both at once so the original is ready when the
    // translated one is refused.
    for wait in [0, 4, 12, 30] {
        std::thread::sleep(std::time::Duration::from_secs(wait));
        let wanted = langs.join(",");
        let (out_res, orig_res): (Result<std::process::Output, String>, Option<Result<std::process::Output, String>>) = if auto {
            std::thread::scope(|scope| {
                let target = scope.spawn(|| fetch(&wanted));
                let orig = scope.spawn(|| fetch(".*-orig"));
                (target.join().unwrap(), Some(orig.join().unwrap()))
            })
        } else {
            (fetch(&wanted), None)
        };
        let out = out_res?;
        let orig_out = orig_res.transpose()?;
        if let Some(file) = find() {
            // A run that failed halfway leaves a part of the captions: don't keep that.
            if out.status.success() {
                tidy(&file);
                return Ok(Some(file));
            }
            let _ = std::fs::remove_file(&file);
        }
        if let Some(file) = auto.then(|| original()).flatten() {
            if orig_out.as_ref().is_some_and(|o| o.status.success()) {
                tidy(&file);
                return Ok(Some(file));
            }
            let _ = std::fs::remove_file(&file);
        }
        let failed = [Some(&out), orig_out.as_ref()]
            .into_iter()
            .flatten()
            .any(|o| String::from_utf8_lossy(&o.stderr).contains("429"));
        if !failed {
            return Ok(None);
        }
    }
    Err(match cfg.has_auth() {
        true => "YouTube is limiting caption requests right now (HTTP 429); press CC to try again in a minute".into(),
        false => "YouTube refused the captions (HTTP 429); signing in helps".into(),
    })
}

/// A video's captions as (start in seconds, text) lines, for the Transcript tab. The same file the
/// subtitles use (`subtitles`), so it is often there already. No lines: no captions.
pub fn transcript(cfg: &Config, id: &str, langs: &str, auto: bool, dir: &std::path::Path) -> Result<Vec<(f64, String)>, String> {
    let Some(file) = subtitles(cfg, id, langs, auto, dir)? else { return Ok(Vec::new()) };
    let vtt = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let mut last = String::new();
    let mut cues = Vec::new();
    for (start, text) in vtt_cues(&vtt) {
        // Rolling captions repeat a line in the next cue.
        if text != last {
            cues.push((start, text.clone()));
            last = text;
        }
    }
    Ok(transcript_paragraphs(cues))
}

/// Merge subtitle phrases into YouTube-like paragraphs (a few wrapped lines each): around
/// 100–160 characters, breaking at a sentence end once that long or at the cap.
fn transcript_paragraphs(cues: Vec<(f64, String)>) -> Vec<(f64, String)> {
    const MIN: usize = 100;
    const MAX: usize = 160;
    let mut out = Vec::new();
    let mut cur: Option<(f64, String)> = None;
    for (start, raw) in cues {
        let cleaned = raw.replace(">>", " ");
        let text = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        let Some((cstart, ctext)) = &mut cur else {
            cur = Some((start, text));
            continue;
        };
        let len = ctext.chars().count();
        let add = text.chars().count();
        let sentence_end = ctext.chars().last().is_some_and(|c| matches!(c, '.' | '?' | '!' | '…'));
        if len + 1 + add > MAX || (len >= MIN && sentence_end) {
            out.push((*cstart, std::mem::take(ctext)));
            *cstart = start;
        } else {
            ctext.push(' ');
        }
        ctext.push_str(&text);
    }
    if let Some((start, text)) = cur.filter(|(_, t)| !t.is_empty()) {
        out.push((start, text));
    }
    out
}

/// Each cue's start and its text on one line, without tags (`<i>`, `<c>`, word times) or entities.
fn vtt_cues(vtt: &str) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for block in vtt.replace("\r\n", "\n").split("\n\n") {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let Some(start) = lines.next().and_then(|t| t.split_once("-->")).and_then(|(from, _)| vtt_time(from)) else { continue };
        let mut text = String::new();
        for line in lines {
            let mut in_tag = false;
            for c in line.chars() {
                match c {
                    '<' => in_tag = true,
                    '>' if in_tag => in_tag = false,
                    c if !in_tag => text.push(c),
                    _ => {}
                }
            }
            text.push(' ');
        }
        let text = text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            out.push((start, text));
        }
    }
    out
}

/// Seconds of a WebVTT timestamp, "00:01:02.345" or "01:02.345".
fn vtt_time(s: &str) -> Option<f64> {
    let parts: Vec<f64> = s.trim().split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    Some(parts.iter().fold(0., |acc, p| acc * 60. + p))
}

fn vtt_stamp(t: f64) -> String {
    let ms = (t.max(0.) * 1000.).round() as u64;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// YouTube's auto-generated captions are "rolling": every cue repeats the line before it and adds
/// a new one whose words carry their own times (`<00:00:02.601><c>details </c>`), with 40 ms cues
/// in between. Shown as is, two lines scroll and the new words appear before they are spoken.
/// This rebuilds ordinary captions from the word times: short phrases of one or two lines, each
/// shown while it is spoken. None when the file has no word times (manual captions are fine).
fn tidy_auto_captions(vtt: &str) -> Option<String> {
    if !vtt.contains("<c>") {
        return None;
    }
    // (start, end, text) per word
    let mut words: Vec<(f64, f64, String)> = Vec::new();
    for block in vtt.split("\n\n") {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let Some(timing) = lines.next() else { continue };
        let Some((from, to)) = timing.split_once("-->") else { continue };
        let (Some(start), Some(end)) = (vtt_time(from), vtt_time(to.split_whitespace().next().unwrap_or(""))) else { continue };
        // The new line is the one with word times.
        let Some(line) = lines.find(|l| l.contains("<c>")) else { continue };
        let line = line.replace("<c>", "").replace("</c>", "");
        // "from <00:00:04.206>hurricanes <00:00:04.661>and": text, then (time, text) pairs.
        let mut pieces = line.split('<');
        let lead = pieces.next().unwrap_or("");
        let mut timed: Vec<(f64, String)> = lead.split_whitespace().map(|w| (start, w.to_string())).collect();
        for piece in pieces {
            let Some((stamp, text)) = piece.split_once('>') else { continue };
            let Some(at) = vtt_time(stamp) else { continue };
            timed.extend(text.split_whitespace().map(|w| (at, w.to_string())));
        }
        for i in 0..timed.len() {
            let next = timed.get(i + 1).map_or(end, |n| n.0);
            words.push((timed[i].0, next.max(timed[i].0 + 0.05), timed[i].1.clone()));
        }
    }
    if words.is_empty() {
        return None;
    }
    // Phrases: up to ~42 characters or 5 seconds, split at pauses and sentence ends.
    let mut chunks: Vec<(f64, f64, String)> = Vec::new();
    for (start, end, word) in words {
        let extend = chunks.last().is_some_and(|(c_start, c_end, text)| {
            let sentence_end = text.ends_with(['.', '?', '!']);
            !sentence_end
                && start - c_end < 0.9
                && end - c_start <= 5.
                && text.chars().count() + 1 + word.chars().count() <= 42
        });
        match chunks.last_mut() {
            Some(last) if extend => {
                last.1 = end;
                last.2.push(' ');
                last.2.push_str(&word);
            }
            _ => chunks.push((start, end, word)),
        }
    }
    let mut out = String::from("WEBVTT\nKind: captions\n\n");
    for i in 0..chunks.len() {
        let (start, end, text) = &chunks[i];
        // Gone shortly after the last word (but not too briefly), and before the next phrase starts.
        let mut end = (end + 0.3).max(start + 0.7);
        if let Some(next) = chunks.get(i + 1) {
            end = end.min(next.0);
        }
        let end = end.max(start + 0.1);
        // Two balanced lines for a long phrase.
        let text = if text.chars().count() > 26 {
            let mid = text.chars().count() / 2;
            let cut = text
                .char_indices()
                .enumerate()
                .filter(|(_, (_, c))| *c == ' ')
                .min_by_key(|(i, _)| i.abs_diff(mid))
                .map(|(_, (i, _))| i);
            cut.map_or(text.clone(), |i| format!("{}\n{}", &text[..i], &text[i + 1..]))
        } else {
            text.clone()
        };
        out.push_str(&format!("{} --> {}\n{}\n\n", vtt_stamp(*start), vtt_stamp(end), text));
    }
    Some(out)
}

/// Likes and dislikes of a video from the Return YouTube Dislike API (YouTube hides dislikes; the
/// project estimates them from its users' votes). No key; the request names the video.
pub fn votes(id: &str) -> Result<(u64, u64), String> {
    let v: serde_json::Value = crate::backend::http::agent().get(&format!("https://returnyoutubedislikeapi.com/votes?videoId={id}"))
        .timeout(std::time::Duration::from_secs(10))
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;
    match (v["likes"].as_u64(), v["dislikes"].as_u64()) {
        (Some(likes), Some(dislikes)) => Ok((likes, dislikes)),
        _ => Err("no counts for this video".into()),
    }
}

/// One video's details by id, for a pasted link.
pub fn video(_cfg: &Config, id: &str) -> Result<Video, String> {
    let mut found = None;
    // Full extraction (not --flat-playlist): a pasted link must show its real title, not the id.
    stream_with(_cfg, &[format!("https://www.youtube.com/watch?v={id}")], 1, false, true, |e| {
        if found.is_none() && e.title.as_deref().is_some_and(|t| !t.is_empty() && t != id) {
            found = to_video(e);
        }
    })?;
    found.ok_or_else(|| "video not found or its title is unavailable".to_string())
}

/// YouTube's search suggestions for `query` (the words its search box offers as you type).
pub fn suggestions(query: &str) -> Result<Vec<String>, String> {
    let v: serde_json::Value = crate::backend::http::agent()
        .get("https://suggestqueries.google.com/complete/search")
        .query("client", "firefox")
        .query("ds", "yt")
        .query("q", query)
        .timeout(std::time::Duration::from_secs(8))
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;
    Ok(parse_suggestions(&v))
}

fn parse_suggestions(v: &serde_json::Value) -> Vec<String> {
    v.get(1)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().or_else(|| s.get(0).and_then(serde_json::Value::as_str)))
        .map(str::to_string)
        .collect()
}

/// A live quick search for channels, playlists and videos (one InnerTube page, up to `limit`
/// of each). Signed in when possible, otherwise an anonymous request.
pub fn search_live(cfg: &Config, query: &str, limit: usize) -> Result<SearchBundle, String> {
    match cfg.has_auth() {
        true => crate::backend::account::with_shared(cfg, |a| a.search_mixed(query, limit)),
        false => Account::anonymous().search_mixed(query, limit),
    }
}

pub fn search(cfg: &Config, query: &str, filter: SearchFilter, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    let params = filter.params();
    // Signed in, results follow the account (as on the site); without a login they are anonymous.
    let ask = |out: &mut dyn FnMut(Video)| {
        let mut keep = |v: Video| {
            if filter.matches(&v) {
                out(v);
            }
        };
        match cfg.has_auth() {
            true => crate::backend::account::with_shared(cfg, |a| a.search_videos(query, &params, 50, &mut keep)),
            false => Account::anonymous().search_videos(query, &params, 50, &mut keep),
        }
    };
    fast_first("search", ask, on, |out| {
        videos(cfg, &format!("ytsearch50:{query}"), 50, &mut |v: Video| {
            if filter.matches(&v) {
                out(v);
            }
        })
    })
}

pub fn group_videos(cfg: &Config, url: &str, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    list(cfg, url, 150, on)
}

/// A channel tab's full list, for batch actions such as downloading a whole channel.
pub fn group_videos_all(cfg: &Config, url: &str, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    list(cfg, url, ALL_VIDEOS, on)
}

/// A channel's playlists, from its Playlists tab.
pub fn channel_playlists(cfg: &Config, url: &str, on: &mut dyn FnMut(Group)) -> Result<(), String> {
    let Some(base) = channel_page(url) else { return Err(format!("not a channel: {url}")) };
    let start = std::time::Instant::now();
    match any_account(cfg, |a| a.channel_playlists(&base, 5000, on)) {
        Ok(n) => return Ok(timing(&format!("innertube channel playlists ({n})"), start)),
        Err(e) if e == crate::backend::account::SIGNED_OUT => return Err(e),
        Err(e) => timing(&format!("innertube channel playlists failed ({e})"), start),
    }
    let mut seen = std::collections::HashSet::new();
    let mut count = 0;
    let res = stream(cfg, &[format!("{base}/playlists")], 5000, |e| {
        let Some(id) = e.id.clone().filter(|id| !id.is_empty()) else { return };
        if !seen.insert(id.clone()) {
            return;
        }
        let thumb = thumb(&e);
        let title = e.title.unwrap_or_else(|| id.clone());
        let url = format!("https://www.youtube.com/playlist?list={id}");
        count += 1;
        on(Group { id, title, url, thumb, subscribers: None, privacy: None });
    });
    match res {
        Ok(()) => Ok(timing(&format!("yt-dlp channel playlists ({count})"), start)),
        Err(_) if count > 0 => Ok(timing(&format!("yt-dlp channel playlists ({count})"), start)),
        Err(e) => Err(e),
    }
}

/// A channel's About tab: description, links, counts and join date when YouTube provides them.
pub fn channel_about(cfg: &Config, url: &str) -> Result<ChannelAbout, String> {
    let Some(base) = channel_page(url) else { return Err(format!("not a channel: {url}")) };
    let start = std::time::Instant::now();
    let info = any_account(cfg, |a| a.channel_about(&base))?;
    timing("innertube channel about", start);
    Ok(info)
}

/// Put a video in the account's YouTube history, as watching it does (yt-dlp's `--mark-watched`
/// sends the same playback ping the site does). Needs the login; no download happens.
pub fn mark_watched(cfg: &Config, id: &str) -> Result<(), String> {
    // shortcut: TV device login does not report watch time yet; playback stays anonymous.
    if matches!(cfg.auth, crate::backend::auth::Auth::Device) {
        return Ok(());
    }
    let out = crate::backend::prefetch::ytdlp()
        .env("PYCRYPTODOME_DISABLE_GMP", "1")
        .args(["--no-update", "--no-warnings", "--skip-download", "--no-playlist", "--mark-watched", "--ignore-no-formats-error"])
        .args(cfg.cookie_args())
        .arg(format!("https://www.youtube.com/watch?v={id}"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run yt-dlp: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("yt-dlp failed").to_string())
}

/// The first `n` videos of a playlist (to cast it without opening it).
pub fn playlist_head(cfg: &Config, url: &str, n: usize, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    list(cfg, url, n, on)
}

/// All of a playlist: saved videos go to its end.
pub fn playlist_videos(cfg: &Config, url: &str, on: &mut dyn FnMut(Video)) -> Result<(), String> {
    list(cfg, url, ALL_VIDEOS, on)
}

pub fn playlists(cfg: &Config, on: &mut dyn FnMut(Group)) -> Result<(), String> {
    // Through the account, like the other lists, so they all go by the same login; yt-dlp reads
    // the browser's cookies by itself and may disagree. Watch later and Liked are ours: they go
    // out only with a real answer, or a refused login would look like a list of two.
    if matches!(cfg.auth, crate::backend::auth::Auth::Device) {
        let found = crate::backend::account::with_shared(cfg, |a| a.playlists())?;
        on(Group { id: "WL".into(), title: "Watch later".into(), url: ":ytwatchlater".into(), thumb: None, subscribers: None, privacy: None });
        on(Group {
            id: "LL".into(),
            title: "Liked videos".into(),
            url: "https://www.youtube.com/playlist?list=LL".into(),
            thumb: None,
            subscribers: None, privacy: None,
        });
        found.into_iter().for_each(on);
        return Ok(());
    }
    let found = match crate::backend::account::with_shared(cfg, |a| a.playlists()) {
        Ok(found) => found,
        Err(e) if e == crate::backend::account::SIGNED_OUT => return Err(e),
        Err(_) => {
            let mut found = Vec::new();
            stream(cfg, &["https://www.youtube.com/feed/playlists".to_string()], 200, |e| {
                let thumb = thumb(&e);
                let (Some(id), Some(url)) = (e.id, e.url) else { return };
                found.push(Group { id, title: e.title.unwrap_or_else(|| "(untitled)".into()), url, thumb, subscribers: None, privacy: None });
            })?;
            found
        }
    };
    on(Group { id: "WL".into(), title: "Watch later".into(), url: ":ytwatchlater".into(), thumb: None, subscribers: None, privacy: None });
    on(Group {
        id: "LL".into(),
        title: "Liked videos".into(),
        url: "https://www.youtube.com/playlist?list=LL".into(),
        thumb: None,
        subscribers: None, privacy: None,
    });
    found.into_iter().for_each(on);
    Ok(())
}

/// 1234 → "1.2K", 265000 → "265K", 1500000 → "1.5M" (as YouTube abbreviates counts).
pub fn fmt_count(n: u64) -> String {
    let (div, unit) = match n {
        0..1_000 => return n.to_string(),
        1_000..1_000_000 => (1e3, "K"),
        1_000_000..1_000_000_000 => (1e6, "M"),
        _ => (1e9, "B"),
    };
    let v = n as f64 / div;
    if v >= 100. { format!("{v:.0}{unit}") } else { format!("{:.1}{unit}", (v * 10.).floor() / 10.).replace(".0", "") }
}

pub fn fmt_duration(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Progress from yt-dlp's progress template.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadProgress {
    pub percent: f32,
    pub detail: Option<String>,
}

fn fmt_bytes(n: f64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = n.max(0.0);
    let mut unit = 0;
    while value >= 1024. && unit + 1 < units.len() {
        value /= 1024.;
        unit += 1;
    }
    if unit == 0 { format!("{value:.0} {}", units[unit]) } else { format!("{value:.1} {}", units[unit]) }
}

/// Parse one `PROGRESS` line: percent|downloaded|total|estimate|speed|eta.
fn parse_download_progress(line: &str) -> Option<DownloadProgress> {
    let cols: Vec<&str> = line.trim().strip_prefix("PROGRESS ")?.split('|').map(str::trim).collect();
    if cols.len() < 6 {
        return None;
    }
    let num = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.);
    let downloaded = num(cols[1]);
    let total = num(cols[2]).or_else(|| num(cols[3]));
    let percent = cols[0].trim_end_matches('%').parse::<f32>().ok()
        .or_else(|| downloaded.zip(total).map(|(d, t)| (d / t * 100.) as f32))?;
    let clean = |s: &str| {
        let s = s.trim();
        (!s.is_empty() && !s.eq_ignore_ascii_case("na") && !s.eq_ignore_ascii_case("none")
            && !s.to_ascii_lowercase().starts_with("unknown") && s != "N/A").then(|| s.to_string())
    };
    let mut parts = Vec::new();
    if let Some(d) = downloaded {
        if let Some(t) = total {
            parts.push(format!("{} / {}", fmt_bytes(d), fmt_bytes(t)));
        } else {
            parts.push(fmt_bytes(d));
        }
    } else if let Some(t) = total {
        parts.push(fmt_bytes(t));
    }
    if let Some(speed) = clean(cols[4]) {
        parts.push(speed);
    }
    if let Some(eta) = clean(cols[5]) {
        parts.push(format!("ETA {eta}"));
    }
    Some(DownloadProgress { percent: percent.clamp(0., 100.), detail: (!parts.is_empty()).then(|| parts.join(" · ")) })
}

/// Whether a yt-dlp download failure is worth retrying through another player client or InnerTube.
fn should_fallback_download(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    [
        "403",
        "forbidden",
        "429",
        "too many requests",
        "not a bot",
        "sign in to confirm",
        "no video formats found",
        "requested format is not available",
    ]
    .iter()
    .any(|needle| e.contains(needle))
}

/// Transport and server failures that should get a fresh attempt with bounded backoff.
fn is_transient_download_error(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    if let Some(rest) = e.split("http error ").nth(1) {
        let code: String = rest.trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
        if code.parse::<u16>().is_ok_and(|code| (500..=599).contains(&code)) {
            return true;
        }
    }
    [
        "timed out",
        "timeout",
        "connection reset",
        "connection refused",
        "connection aborted",
        "connection closed",
        "remote end closed",
        "network is unreachable",
        "failed to resolve",
        "temporary failure",
        "resolve host",
        "name resolution",
        "name or service not known",
        "nodename nor servname",
        "no such host",
        "getaddrinfo",
        "broken pipe",
        "unexpected eof",
        "ssl",
        "tls handshake",
    ]
    .iter()
    .any(|needle| e.contains(needle))
}

#[derive(Clone, Copy)]
enum DownloadSource<'a> {
    Client { name: &'a str, url: &'a str },
    Info(&'a std::path::Path),
}

/// Removes a download attempt's private temp directory once the attempt has ended.
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_yt_dlp(
    cfg: &Config,
    format: &str,
    dir: &std::path::Path,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    source: DownloadSource<'_>,
    progress: &mut impl FnMut(DownloadProgress),
) -> Result<String, String> {
    use std::sync::atomic::Ordering;
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    let mut cmd = tools::ytdlp();
    cmd.env("PYCRYPTODOME_DISABLE_GMP", "1")
        // --print implies --quiet, which would hide progress; --progress brings it back.
        .args(["--no-update", "--no-warnings", "--newline", "--progress", "--no-playlist", "-f", format])
        .args([
            "--progress-template",
            "download:PROGRESS %(progress._percent_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress._speed_str)s|%(progress._eta_str)s",
        ])
        .args(["--print", "after_move:FILE %(filepath)s"])
        .args(["-o", "%(title)s [%(id)s].%(ext)s"]);
    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let temp = dir.join(format!(
        ".gputube-tmp-{}-{}",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    if let Err(e) = std::fs::create_dir_all(&temp) {
        return Err(format!("cannot create {}: {e}", temp.display()));
    }
    let _temp = TempDir(temp.clone());
    // Each attempt gets its own temp path so fallback never resumes partial data from the
    // failed source; yt-dlp moves finished files from temp into the download folder.
    cmd.arg("-P").arg(dir)
        .arg("--paths").arg(format!("temp:{}", temp.display()));
    if let Some(proxy) = crate::backend::proxy::url() {
        cmd.args(["--proxy", &proxy]);
    }
    cmd.args(cfg.cookie_args());
    match source {
        DownloadSource::Client { name, url } => {
            // visionOS still returns direct formats when web/Android downloads hit 403 or a bot check.
            cmd.args(["--extractor-args", &format!("youtube:player_client={name}")]).arg(url);
        }
        DownloadSource::Info(path) => {
            cmd.arg("--load-info-json").arg(path);
        }
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run yt-dlp: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let child = Arc::new(Mutex::new(child));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let child = child.clone();
        let cancel = cancel.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    if let Ok(mut child) = child.lock() {
                        let _ = child.kill();
                    }
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        })
    };
    let err_thread = std::thread::spawn(move || {
        let mut err = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut err);
        err
    });
    let mut file = None;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(p) = parse_download_progress(&line) {
            progress(p);
        } else if let Some(f) = line.strip_prefix("FILE ") {
            file = Some(f.to_string());
        }
    }
    if cancel.load(Ordering::Relaxed) {
        if let Ok(mut child) = child.lock() {
            let _ = child.kill();
        }
    }
    stop.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    let status = child.lock().expect("child lock").wait();
    let err = err_thread.join().unwrap_or_default();
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    let ok = status.map(|s| s.success()).map_err(|e| e.to_string())?;
    match file {
        Some(f) if ok => Ok(f),
        _ => Err(short_error(&err)),
    }
}

/// Shape a direct InnerTube answer into the info JSON `yt-dlp --load-info-json` needs:
/// extractor fields, a real title, and downloadable formats (not just storyboards).
fn direct_download_info(video_id: &str, title: &str, format: &str) -> Option<Vec<u8>> {
    let bytes = crate::backend::stream::resolve(video_id, format)?;
    direct_info_from_answer(&bytes, video_id, title)
}

fn direct_info_from_answer(bytes: &[u8], video_id: &str, title: &str) -> Option<Vec<u8>> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let obj = value.as_object_mut()?;
    obj.entry("extractor").or_insert_with(|| serde_json::json!("Youtube"));
    obj.entry("extractor_key").or_insert_with(|| serde_json::json!("Youtube"));
    let title = if title.trim().is_empty() { video_id } else { title.trim() };
    let has_title = obj.get("title").and_then(serde_json::Value::as_str).is_some_and(|t| !t.is_empty());
    if !has_title {
        obj.insert("title".into(), serde_json::json!(title));
    }
    let formats = if let Some(requested) = obj.get("requested_formats").cloned() {
        requested
    } else {
        let mut single = serde_json::Map::new();
        for key in ["format_id", "url", "ext", "protocol", "mime_type", "width", "height", "fps", "tbr", "vcodec", "acodec", "http_headers"] {
            if let Some(v) = obj.get(key).cloned() {
                single.insert(key.to_string(), v);
            }
        }
        if single.get("url").and_then(serde_json::Value::as_str).is_none_or(str::is_empty) {
            return None;
        }
        serde_json::Value::Array(vec![serde_json::Value::Object(single)])
    };
    obj.insert("formats".into(), formats);
    serde_json::to_vec(&value).ok()
}

const DOWNLOAD_TRANSIENT_RETRIES: usize = 2;

fn wait_download_retry(cancel: &std::sync::atomic::AtomicBool, retry: usize) -> bool {
    let delay_ms = match retry {
        0 => 300,
        1 => 900,
        _ => return true,
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(delay_ms);
    while std::time::Instant::now() < deadline {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    !cancel.load(std::sync::atomic::Ordering::Relaxed)
}

/// Write fallback info to a private, exclusively created file in the per-session runtime folder.
fn write_private_download_info(info: &[u8]) -> Option<std::path::PathBuf> {
    use std::io::Write;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    for _ in 0..8 {
        let path = crate::platform::paths::runtime_dir().join(format!(
            "gputube-download-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        match crate::platform::fs::private_file().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if file.write_all(info).is_ok() {
                    return Some(path);
                }
                let _ = std::fs::remove_file(&path);
                return None;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

fn run_yt_dlp_with_retries(
    cfg: &Config,
    format: &str,
    dir: &std::path::Path,
    cancel: &Arc<std::sync::atomic::AtomicBool>,
    source: DownloadSource<'_>,
    progress: &mut impl FnMut(DownloadProgress),
) -> Result<String, String> {
    let mut last = String::new();
    for retry in 0..=DOWNLOAD_TRANSIENT_RETRIES {
        match run_yt_dlp(cfg, format, dir, cancel.clone(), source, progress) {
            Ok(file) => return Ok(file),
            Err(e) if cancel.load(std::sync::atomic::Ordering::Relaxed) => return Err(e),
            Err(e) if retry < DOWNLOAD_TRANSIENT_RETRIES && is_transient_download_error(&e) => {
                last = e;
                if !wait_download_retry(cancel, retry) {
                    return Err("Cancelled".into());
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Download a video into `dir`, reporting progress (0–100) as yt-dlp prints it.
/// `cancel` is polled by a watcher thread so an active yt-dlp process is killed promptly.
/// Returns the final file path.
pub fn download(
    cfg: &Config,
    url: &str,
    title: &str,
    format: &str,
    dir: &std::path::Path,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    mut progress: impl FnMut(DownloadProgress),
) -> Result<String, String> {
    use std::sync::atomic::Ordering;
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    // Fast path: let yt-dlp extract and download normally; retry through InnerTube and another
    // client only when YouTube bot-checks/rejects this attempt or a transient error survives retries.
    let fast = run_yt_dlp_with_retries(cfg, format, dir, &cancel, DownloadSource::Client { name: "visionos", url }, &mut progress);
    match fast {
        Ok(file) => return Ok(file),
        Err(e) if cancel.load(Ordering::Relaxed)
            || !(should_fallback_download(&e) || is_transient_download_error(&e)) => return Err(e),
        Err(_) => {}
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    // InnerTube answers with direct formats even when YouTube bot-checks yt-dlp or blocks the
    // media request. Reloading that answer in yt-dlp keeps its progress/merge/cancel machinery.
    if let Some(video_id) = parse_video_link(url).map(|l| l.id) {
        for attempt in 0..2 {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }
            let Some(info) = direct_download_info(&video_id, title, format) else {
                break;
            };
            let Some(path) = write_private_download_info(&info) else {
                break;
            };
            progress(DownloadProgress { percent: 0., detail: None });
            let result = run_yt_dlp_with_retries(cfg, format, dir, &cancel, DownloadSource::Info(&path), &mut progress);
            let _ = std::fs::remove_file(&path);
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }
            match result {
                Ok(file) => return Ok(file),
                Err(e) if attempt == 0 && (should_fallback_download(&e) || is_transient_download_error(&e)) => {
                    if !wait_download_retry(&cancel, 0) {
                        return Err("Cancelled".into());
                    }
                }
                Err(_) => break,
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    progress(DownloadProgress { percent: 0., detail: None });
    run_yt_dlp_with_retries(cfg, format, dir, &cancel, DownloadSource::Client { name: "android_producer", url }, &mut progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_metadata_requires_a_matching_finished_video() {
        let id = "jNQXAC9IVRw";
        let mut answer = serde_json::json!({"id": id, "title": "Sample", "channel": "Creator",
            "view_count": 123, "duration": 12.5, "live_status": "not_live"});
        let parse = |v: &serde_json::Value| resolved_video(id, v.to_string().as_bytes());
        let video = parse(&answer).unwrap();
        assert_eq!(video.channel.as_deref(), Some("Creator"));
        assert_eq!(video.views, Some(123));
        assert_eq!(video.duration, Some(12.5));
        assert!(resolved_video("anotherlink", answer.to_string().as_bytes()).is_none());
        answer["title"] = id.into();
        assert!(parse(&answer).is_none());
        answer["title"] = serde_json::Value::Null;
        assert!(parse(&answer).is_none());
        answer.as_object_mut().unwrap().remove("title");
        assert!(parse(&answer).is_none());
        answer["title"] = "Sample".into();
        answer["is_live"] = true.into();
        assert!(parse(&answer).is_none());
    }

    #[test]
    fn entry_channel_id_supplies_channel_url() {
        let entry: Entry = serde_json::from_value(serde_json::json!({
            "id": "jNQXAC9IVRw",
            "title": "Sample",
            "channel": "Creator",
            "channel_id": "UCabc123"
        }))
        .unwrap();
        let video = to_video(entry).unwrap();
        assert_eq!(video.channel_url.as_deref(), Some("https://www.youtube.com/channel/UCabc123"));
    }

    fn video(short: bool, duration: f64) -> Video {
        Video {
            id: "abcdefghijk".into(),
            title: "test".into(),
            channel: None,
            channel_url: None,
            duration: Some(duration),
            short,
            views: None,
            watched: None,
            live: false,
        }
    }

    #[test]
    fn topics_trim_and_deduplicate_without_losing_spelling() {
        assert_eq!(parse_topics(" Rust, ,rust, Game development, "), ["Rust", "Game development"]);
        assert!(parse_topics(" , , ").is_empty());
    }

    #[test]
    fn topic_order_and_duplicates() {
        let rows = [(1, "a"), (2, "b"), (3, "c"), (1, "d"), (2, "c")]
            .map(|(rank, id)| (rank, Video { id: id.into(), ..video(false, 60.) }));
        let ids = |mix| ranked_topics(rows.to_vec(), mix).into_iter().map(|v| v.id).collect::<Vec<_>>();
        assert_eq!(ids(true), ["a", "d", "b", "c"]);
        assert_eq!(ids(false), ["a", "b", "c", "d"]);
    }

    #[test]
    fn the_default_params_still_ask_for_videos_only() {
        assert_eq!(SearchFilter::default().params(), "EgIQAQ==");
    }

    #[test]
    fn all_video_lists_omit_the_playlist_end_cap() {
        assert_eq!(playlist_end_arg(150).as_deref(), Some("150"));
        assert_eq!(playlist_end_arg(ALL_VIDEOS), None);
    }

    #[test]
    fn parses_download_progress_template_fields() {
        let p = parse_download_progress("PROGRESS  42.5% |1048576|2097152|NA|1.5MiB/s|00:10").unwrap();
        assert_eq!(p.percent, 42.5);
        assert_eq!(p.detail.as_deref(), Some("1.0 MiB / 2.0 MiB · 1.5MiB/s · ETA 00:10"));
        let p = parse_download_progress("PROGRESS NA|1048576|NA|2097152|NA|Unknown").unwrap();
        assert_eq!(p.percent, 50.);
        assert_eq!(p.detail.as_deref(), Some("1.0 MiB / 2.0 MiB"));
        assert!(parse_download_progress("not a progress line").is_none());
    }

    #[test]
    fn only_transient_download_errors_trigger_fallback() {
        assert!(should_fallback_download("unable to download video data: HTTP Error 403: Forbidden"));
        assert!(should_fallback_download("HTTP Error 429"));
        assert!(should_fallback_download("Sign in to confirm you’re not a bot."));
        assert!(should_fallback_download("ERROR: [youtube] x: No video formats found"));
        assert!(should_fallback_download("Requested format is not available"));
        assert!(!should_fallback_download("This live event has ended"));
        assert!(!should_fallback_download("Cancelled"));
    }

    #[test]
    fn transport_and_server_errors_are_transient() {
        for err in [
            "ERROR: Unable to download webpage: timed out",
            "Connection reset by peer",
            "Failed to resolve host: Temporary failure in name resolution",
            "<urlopen error [Errno -2] Name or service not known>",
            "HTTP Error 503: Service Unavailable",
            "Server returned HTTP Error 504: Gateway Timeout",
            "tls handshake failed",
        ] {
            assert!(is_transient_download_error(err), "{err}");
        }
        for err in [
            "This live event has ended",
            "Cancelled",
            "HTTP Error 403: Forbidden",
            "HTTP Error 404: Not Found",
        ] {
            assert!(!is_transient_download_error(err), "{err}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn fallback_info_temp_file_is_private_and_exclusive() {
        use std::os::unix::fs::PermissionsExt;
        let path = write_private_download_info(b"{}").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let second = crate::platform::fs::private_file().write(true).create_new(true).open(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(mode, 0o600);
        assert!(second.is_err());
    }

    #[test]
    fn shapes_direct_answers_for_yt_dlp_load_info_json() {
        let answer = serde_json::json!({
            "id": "x",
            "title": null,
            "formats": [],
            "requested_formats": [
                {"format_id": "137", "url": "https://google/v", "ext": "mp4", "vcodec": "avc1", "acodec": "none"},
                {"format_id": "251", "url": "https://google/a", "ext": "webm", "vcodec": "none", "acodec": "opus"},
            ],
        });
        let out = direct_info_from_answer(answer.to_string().as_bytes(), "x", "A title").unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["extractor"], "Youtube");
        assert_eq!(v["extractor_key"], "Youtube");
        assert_eq!(v["title"], "A title");
        assert_eq!(v["formats"].as_array().unwrap().len(), 2);
        assert_eq!(v["formats"][0]["url"], "https://google/v");

        let audio = serde_json::json!({
            "id": "x", "title": "Audio", "url": "https://google/a", "ext": "m4a",
            "format_id": "140", "vcodec": "none", "acodec": "mp4a.40.2", "formats": [],
        });
        let out = direct_info_from_answer(audio.to_string().as_bytes(), "x", "ignored").unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["formats"].as_array().unwrap().len(), 1);
        assert_eq!(v["formats"][0]["format_id"], "140");
        assert_eq!(v["formats"][0]["url"], "https://google/a");
        assert!(direct_info_from_answer(br#"{"formats":[]}"#, "x", "t").is_none());
    }

    #[test]
    fn filters_and_sort_build_innertube_params() {
        let filter = SearchFilter { sort: Sort::UploadDate, uploaded: Uploaded::Week, length: VideoLength::FourTo20Min, kind: Content::Videos };
        assert_eq!(filter.params(), "CAESBggDEAEYAw==");
        assert_eq!(SearchFilter { kind: Content::Shorts, ..Default::default() }.params(), "EgIQCQ==");
        assert_eq!(SearchFilter { kind: Content::Any, ..Default::default() }.params(), "");
    }

    #[test]
    fn parses_search_suggestions() {
        let v = serde_json::json!(["gpui", ["gpui", "gpui rust"], [], {}]);
        assert_eq!(parse_suggestions(&v), vec!["gpui".to_string(), "gpui rust".to_string()]);
    }

    #[test]
    fn transcript_paragraphs_are_wrapped_multiline_chunks() {
        let cues = vec![
            (0., ">> Ну, это типа вот есть текст".into()),
            (2., "какой-нибудь. >> Ну, вот по сути оно как в".into()),
            (4., "виде числа представляется.".into()),
            (6., ">> Одного числа.".into()),
            (8., "Тяжёлый вопрос. Философский, я бы".into()),
            (10., "сказал.".into()),
        ];
        let rows = transcript_paragraphs(cues);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, 0.);
        assert_eq!(rows[0].1, "Ну, это типа вот есть текст какой-нибудь. Ну, вот по сути оно как в виде числа представляется. Одного числа.");
        assert_eq!(rows[1], (8., "Тяжёлый вопрос. Философский, я бы сказал.".into()));
    }

    #[test]
    fn tidy_auto_captions_counts_characters_not_bytes() {
        let vtt = "WEBVTT\n\n00:00:00.000 --> 00:00:02.000 align:start\n \nПривет,<00:00:00.200><c> это</c><00:00:00.500><c> длинная</c><00:00:00.900><c> фраза</c><00:00:01.400><c> на</c><00:00:01.700><c> русском.</c>\n";
        let tidied = tidy_auto_captions(vtt).unwrap();
        assert_eq!(vtt_cues(&tidied), vec![(0., "Привет, это длинная фраза на русском.".into())]);
    }

    #[test]
    fn yt_dlp_results_get_the_filters_too() {
        let short = video(true, 30.);
        assert!(!SearchFilter::default().matches(&short));
        assert!(SearchFilter { kind: Content::Shorts, ..Default::default() }.matches(&short));
        let five_min = video(false, 5. * 60.);
        assert!(!SearchFilter { length: VideoLength::Under4Min, ..Default::default() }.matches(&five_min));
        assert!(SearchFilter { length: VideoLength::FourTo20Min, ..Default::default() }.matches(&five_min));
    }

    #[test]
    fn old_comment_json_loads_with_new_fields_defaulted() {
        let c: Comment = serde_json::from_value(serde_json::json!({
            "author": "Alice", "text": "Old shape", "likes": 3, "age": "1 day ago", "pinned": false
        })).unwrap();
        assert_eq!(c.author, "Alice");
        assert_eq!(c.likes, Some(3));
        assert_eq!(c.id, "");
        assert!(c.replies.is_empty());
        assert!(c.reply_token.is_none());
        assert!(!c.creator_heart);
    }

    #[test]
    fn channel_page_links_normalize_tab_suffixes() {
        assert_eq!(
            channel_page("https://www.youtube.com/@Fireship/playlists").as_deref(),
            Some("https://www.youtube.com/@Fireship")
        );
        assert_eq!(
            channel_page("https://www.youtube.com/c/streams").as_deref(),
            Some("https://www.youtube.com/c/streams")
        );
        assert_eq!(
            channel_page("https://www.youtube.com/c/streams/playlists").as_deref(),
            Some("https://www.youtube.com/c/streams")
        );
        assert_eq!(
            channel_page("https://www.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA").as_deref(),
            Some("https://www.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA")
        );
        assert!(channel_page("https://www.youtube.com/playlist?list=PLabc").is_none());
    }
}
