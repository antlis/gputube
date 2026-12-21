//! Importing subscriptions, playlists and history into the device's local stores.
//! Reads FreeTube `.db` (line-delimited JSON), YouTube Takeout CSV/JSON/OPML, and NewPipe JSON.

use crate::backend::store::{History, LocalPlaylists, Watched};
use crate::backend::yt::{Group, Video};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const NOTHING: &str = "Nothing to import in this file.";
const UNKNOWN: &str =
    "Unrecognized file format. Supported: FreeTube .db, YouTube Takeout subscriptions.csv / watch-history.json / OPML, and NewPipe JSON.";
const MAX_IMPORT_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub(crate) struct ImportedPlaylist {
    pub title: String,
    pub videos: Vec<Video>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ParsedImport {
    pub source: String,
    pub subscriptions: Vec<Group>,
    pub playlists: Vec<ImportedPlaylist>,
    pub history: Vec<Video>,
}

impl ParsedImport {
    pub(crate) fn is_empty(&self) -> bool {
        self.subscriptions.is_empty() && self.playlists.is_empty() && self.history.is_empty()
    }
}

/// What an import adds now, and how many candidates were already present or duplicated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ImportSummary {
    pub subscriptions: usize,
    pub playlists: usize,
    pub playlist_videos: usize,
    pub history: usize,
    pub skipped: usize,
}

impl ImportSummary {
    pub(crate) fn total_new(&self) -> usize {
        self.subscriptions + self.playlists + self.playlist_videos + self.history
    }

    pub(crate) fn describe_new(&self) -> String {
        fn part(n: usize, one: &str, many: &str) -> Option<String> {
            (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
        }
        let parts: Vec<String> = [
            part(self.subscriptions, "subscription", "subscriptions"),
            part(self.playlists, "playlist", "playlists"),
            part(self.playlist_videos, "playlist video", "playlist videos"),
            part(self.history, "history entry", "history entries"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() {
            "nothing new".into()
        } else {
            parts.join(", ")
        }
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.subscriptions += other.subscriptions;
        self.playlists += other.playlists;
        self.playlist_videos += other.playlist_videos;
        self.history += other.history;
        self.skipped += other.skipped;
    }
}

pub(crate) fn resolve_path(input: &str) -> PathBuf {
    let given = input.trim().trim_matches('"');
    if given == "~" {
        return dirs::home_dir().unwrap_or_default();
    }
    if let Some(rest) = given.strip_prefix("~/") {
        return dirs::home_dir().unwrap_or_default().join(rest);
    }
    PathBuf::from(given)
}

/// Read and parse an export file (off the UI thread when called from the app), and work out what
/// merging it into `subs`, `playlists` and `history` would add.
pub(crate) fn parse_and_preview(
    input: &str,
    subs: &[Group],
    playlists: &LocalPlaylists,
    history: &History,
) -> Result<(ParsedImport, ImportSummary), String> {
    let path = resolve_path(input);
    let parsed = parse_file(&path)?;
    let summary = preview(&parsed, subs, playlists, history);
    Ok((parsed, summary))
}

pub(crate) fn parse_file(path: &Path) -> Result<ParsedImport, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    if meta.len() > MAX_IMPORT_BYTES {
        return Err(format!("{}: file is too large (maximum 64 MB)", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_text(&String::from_utf8_lossy(&bytes))
}

pub(crate) fn parse_text(text: &str) -> Result<ParsedImport, String> {
    let text = text.trim_start_matches('\u{feff}');
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return Err(NOTHING.into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<?xml")
        || lower.starts_with("<opml")
        || ((lower.starts_with("<!--") || lower.starts_with("<!doctype")) && lower.contains("<opml"))
    {
        return parse_opml(trimmed);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            return parse_json_doc(&value);
        }
        return parse_freetube_lines(text);
    }
    let first = trimmed.lines().next().unwrap_or("").to_ascii_lowercase();
    if first.contains("channel") && (first.contains("id") || first.contains("url") || first.contains("title")) {
        return parse_takeout_csv(trimmed);
    }
    Err(UNKNOWN.into())
}

fn require_items(parsed: ParsedImport) -> Result<ParsedImport, String> {
    if parsed.is_empty() { Err(NOTHING.into()) } else { Ok(parsed) }
}

fn set_source(parsed: &mut ParsedImport, source: &str) {
    if parsed.source.is_empty() {
        parsed.source = source.to_string();
    } else if parsed.source != source {
        parsed.source = "Imported data".into();
    }
}

fn is_channel_id(id: &str) -> bool {
    id.len() == 24 && id.starts_with("UC") && id[2..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn channel_id_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    if host != "youtube.com" {
        return None;
    }
    let path = parsed.path().trim_end_matches('/');
    if let Some(rest) = path.strip_prefix("/channel/") {
        let id = rest.split('/').next()?;
        if is_channel_id(id) {
            return Some(id.to_string());
        }
    }
    parsed.query_pairs().find_map(|(key, value)| (key == "channel_id" && is_channel_id(&value)).then(|| value.into_owned()))
}

fn video_id_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    if host != "youtube.com" && host != "youtu.be" {
        return None;
    }
    if let Some(id) = parsed.query_pairs().find_map(|(key, value)| (key == "v" && is_video_id(&value)).then(|| value.into_owned())) {
        return Some(id);
    }
    let path = parsed.path().trim_matches('/');
    if host == "youtu.be" && is_video_id(path) {
        return Some(path.to_string());
    }
    for prefix in ["shorts/", "live/", "embed/", "watch/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            let id = rest.split('/').next()?;
            if is_video_id(id) {
                return Some(id.to_string());
            }
        }
    }
    None
}

fn safe_thumbnail(url: Option<&str>) -> Option<String> {
    let parsed = url::Url::parse(url?.trim()).ok()?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || !matches!(parsed.port(), None | Some(443))
    {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let allowed = ["ytimg.com", "ggpht.com", "googleusercontent.com", "youtube.com"]
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")));
    allowed.then(|| parsed.to_string())
}

fn youtube_channel_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    if host != "youtube.com" {
        return None;
    }
    if let Some(id) = canonical_id_in_url(url) {
        return Some(format!("https://www.youtube.com/channel/{id}"));
    }
    let path = parsed.path().trim_end_matches('/');
    (path.starts_with("/@") || path.starts_with("/c/") || path.starts_with("/user/"))
        .then(|| format!("https://www.youtube.com{path}"))
}

fn channel_group(id: String, name: Option<String>, thumb: Option<String>) -> Group {
    let title = name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| id.clone());
    Group {
        url: format!("https://www.youtube.com/channel/{id}/videos"),
        id,
        title,
        thumb: safe_thumbnail(thumb.as_deref()),
        subscribers: None,
        privacy: None,
    }
}

fn parse_freetube_lines(text: &str) -> Result<ParsedImport, String> {
    let mut parsed = ParsedImport::default();
    let mut recognized = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else { continue };
        if parse_object(&value, &mut parsed) {
            recognized = true;
        }
    }
    if !recognized {
        return Err(UNKNOWN.into());
    }
    require_items(parsed)
}

fn parse_json_doc(value: &Value) -> Result<ParsedImport, String> {
    if let Some(arr) = value.as_array() {
        return parse_json_array(arr);
    }
    if value.is_object() {
        let mut parsed = ParsedImport::default();
        if !parse_object(value, &mut parsed) {
            return Err(UNKNOWN.into());
        }
        return require_items(parsed);
    }
    Err(UNKNOWN.into())
}

fn parse_json_array(arr: &[Value]) -> Result<ParsedImport, String> {
    let mut parsed = ParsedImport::default();
    let takeout_history = arr.iter().any(|e| e.get("titleUrl").is_some() || e.get("subtitles").is_some());
    if takeout_history {
        for entry in arr {
            if let Some(video) = takeout_history_video(entry) {
                parsed.history.push(video);
            }
        }
        if !parsed.history.is_empty() {
            set_source(&mut parsed, "YouTube watch history");
        }
        return require_items(parsed);
    }
    if arr.iter().any(|e| {
        e.get("timeWatched").is_some() || e.get("playlistName").is_some() || e.get("videos").is_some() || e.get("subscriptions").is_some()
    }) {
        for entry in arr {
            let _ = parse_object(entry, &mut parsed);
        }
        return require_items(parsed);
    }
    for entry in arr {
        if let Some(group) = subscription_from_value(entry) {
            parsed.subscriptions.push(group);
        }
    }
    if !parsed.subscriptions.is_empty() {
        set_source(&mut parsed, "Subscriptions");
        return Ok(parsed);
    }
    let videos: Vec<Video> = arr.iter().filter_map(freetube_video).collect();
    if !videos.is_empty() {
        parsed.playlists.push(ImportedPlaylist { title: "Imported playlist".into(), videos });
        set_source(&mut parsed, "FreeTube playlists");
        return Ok(parsed);
    }
    Err(UNKNOWN.into())
}

fn parse_object(value: &Value, parsed: &mut ParsedImport) -> bool {
    if let Some(subs) = value.get("subscriptions").and_then(Value::as_array) {
        let newpipe = value.get("app_version").is_some() || subs.iter().any(|e| e.get("url").is_some());
        for entry in subs {
            if let Some(group) = subscription_from_value(entry) {
                parsed.subscriptions.push(group);
            }
        }
        set_source(parsed, if newpipe { "NewPipe subscriptions" } else { "FreeTube subscriptions" });
        return true;
    }
    if let Some(videos) = value.get("videos").and_then(Value::as_array) {
        let title = value
            .get("playlistName")
            .and_then(Value::as_str)
            .or_else(|| value.get("name").and_then(Value::as_str))
            .or_else(|| value.get("title").and_then(Value::as_str))
            .unwrap_or("Imported playlist")
            .trim()
            .to_string();
        let videos: Vec<Video> = videos.iter().filter_map(freetube_video).collect();
        if !videos.is_empty() {
            parsed.playlists.push(ImportedPlaylist { title, videos });
            set_source(parsed, "FreeTube playlists");
        }
        return true;
    }
    if value.get("timeWatched").is_some() {
        if let Some(video) = freetube_video(value) {
            parsed.history.push(video);
            set_source(parsed, "FreeTube history");
        }
        return true;
    }
    false
}

fn subscription_from_value(entry: &Value) -> Option<Group> {
    let id = entry
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| is_channel_id(id))
        .map(str::to_string)
        .or_else(|| entry.get("channelId").and_then(Value::as_str).filter(|id| is_channel_id(id)).map(str::to_string))
        .or_else(|| entry.get("url").and_then(Value::as_str).and_then(channel_id_from_url))
        .or_else(|| entry.get("channelUrl").and_then(Value::as_str).and_then(channel_id_from_url))?;
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| entry.get("title").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let thumb = entry.get("thumbnail").and_then(Value::as_str).map(str::to_string);
    Some(channel_group(id, name, thumb))
}

fn takeout_history_video(entry: &Value) -> Option<Video> {
    let url = entry.get("titleUrl").and_then(Value::as_str)?;
    let id = video_id_from_url(url)?;
    let raw_title = entry.get("title").and_then(Value::as_str).unwrap_or("Video").trim();
    let title = raw_title.strip_prefix("Watched ").unwrap_or(raw_title);
    let title = if title.is_empty() { "Video".to_string() } else { title.to_string() };
    let sub = entry.get("subtitles").and_then(Value::as_array).and_then(|a| a.first());
    let channel = sub
        .and_then(|s| s.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let channel_url = sub.and_then(|s| s.get("url")).and_then(Value::as_str).and_then(youtube_channel_url);
    Some(Video {
        id,
        title,
        channel,
        channel_url,
        duration: None,
        short: false,
        views: None,
        watched: None,
        live: false,
    })
}

fn number(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    value.as_u64().or_else(|| value.as_f64().filter(|n| *n >= 0.).map(|n| n as u64)).or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

fn freetube_video(entry: &Value) -> Option<Video> {
    let id = entry
        .get("videoId")
        .and_then(Value::as_str)
        .or_else(|| entry.get("id").and_then(Value::as_str).filter(|id| is_video_id(id)))?
        .trim()
        .to_string();
    if id.is_empty() || !is_video_id(&id) {
        return None;
    }
    let raw_title = entry.get("title").and_then(Value::as_str).unwrap_or("Video").trim();
    let title = if raw_title.is_empty() { "Video".to_string() } else { raw_title.to_string() };
    let channel = entry
        .get("author")
        .and_then(Value::as_str)
        .or_else(|| entry.get("channel").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let channel_url = entry
        .get("authorId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|author| is_channel_id(author))
        .map(|author| format!("https://www.youtube.com/channel/{author}"));
    let duration = entry.get("lengthSeconds").and_then(|v| {
        v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    });
    let views = number(entry.get("viewCount"));
    Some(Video {
        id,
        title,
        channel,
        channel_url,
        duration,
        short: false,
        views,
        watched: None,
        live: false,
    })
}

fn parse_opml(text: &str) -> Result<ParsedImport, String> {
    let mut parsed = ParsedImport::default();
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(offset) = lower[from..].find("<outline") {
        let start = from + offset;
        let Some(end_rel) = text[start..].find('>') else { break };
        let end = start + end_rel + 1;
        let tag = &text[start..end];
        if let Some(url) = xml_attr(tag, "xmlurl") {
            if let Some(id) = channel_id_from_url(&url) {
                let name = xml_attr(tag, "title").or_else(|| xml_attr(tag, "text"));
                parsed.subscriptions.push(channel_group(id, name, None));
            }
        }
        from = end;
    }
    if parsed.subscriptions.is_empty() {
        return Err(if lower.contains("<outline") { NOTHING.into() } else { UNKNOWN.into() });
    }
    set_source(&mut parsed, "YouTube subscriptions (OPML)");
    Ok(parsed)
}

fn xml_attr(tag: &str, want: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let want = want.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut from = 0;
    while let Some(offset) = lower[from..].find(&want) {
        let start = from + offset;
        let before_ok = start == 0 || bytes[start - 1].is_ascii_whitespace();
        let mut j = start + want.len();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if before_ok && j < bytes.len() && bytes[j] == b'=' {
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                let quote = bytes[j] as char;
                j += 1;
                if let Some(q) = tag[j..].find(quote) {
                    return Some(xml_unescape(&tag[j..j + q]));
                }
            }
        }
        from = start + want.len();
    }
    None
}

fn xml_unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur).trim().to_string()),
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

fn parse_takeout_csv(text: &str) -> Result<ParsedImport, String> {
    let mut lines = text.lines();
    let header: Vec<String> = split_csv(lines.next().unwrap_or_default()).into_iter().map(|h| h.to_ascii_lowercase()).collect();
    if header.is_empty() {
        return Err(NOTHING.into());
    }
    let id_col = header.iter().position(|h| h.contains("channel id") || h.contains("channelid") || h.replace(' ', "") == "channel_id");
    let url_col = header.iter().position(|h| h.contains("channel url") || h.contains("channelurl") || h.replace(' ', "") == "channel_url");
    let title_col = header.iter().position(|h| h.contains("title") || h.contains("name"));
    let mut parsed = ParsedImport::default();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cols = split_csv(line);
        let mut id = id_col.and_then(|i| cols.get(i)).map(|s| s.trim()).filter(|s| is_channel_id(s)).map(str::to_string);
        if id.is_none() {
            id = url_col.and_then(|i| cols.get(i)).and_then(|url| channel_id_from_url(url));
        }
        if id.is_none() {
            id = cols.iter().find_map(|cell| {
                let cell = cell.trim();
                if is_channel_id(cell) {
                    Some(cell.to_string())
                } else {
                    channel_id_from_url(cell)
                }
            });
        }
        let Some(id) = id else { continue };
        let title = title_col
            .and_then(|i| cols.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        parsed.subscriptions.push(channel_group(id, title, None));
    }
    if parsed.subscriptions.is_empty() {
        return Err(NOTHING.into());
    }
    set_source(&mut parsed, "YouTube subscriptions (CSV)");
    Ok(parsed)
}

fn channel_url_key(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    if host != "youtube.com" {
        return None;
    }
    let mut path = parsed.path().trim_end_matches('/').to_string();
    for suffix in ["/videos", "/shorts", "/streams"] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            path = stripped.to_string();
            break;
        }
    }
    let path = path.trim_end_matches('/');
    if let Some(id) = path.strip_prefix("/channel/") {
        let id = id.split('/').next()?;
        return Some(format!("channel:{id}"));
    }
    (path.starts_with("/@") || path.starts_with("/c/") || path.starts_with("/user/")).then(|| path.to_lowercase())
}

fn canonical_id_in_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let path = parsed.path().trim_end_matches('/');
    let id = path.strip_prefix("/channel/")?.split('/').next()?;
    is_channel_id(id).then(|| id.to_string())
}

#[derive(Default)]
struct SubscriptionIndex {
    ids: HashSet<String>,
    canonical_ids: HashSet<String>,
    url_keys: HashSet<String>,
    url_canonical_ids: HashSet<String>,
}

impl SubscriptionIndex {
    fn from_groups(groups: &[Group]) -> Self {
        let mut index = Self::default();
        for group in groups {
            index.insert(group);
        }
        index
    }

    fn insert(&mut self, group: &Group) {
        self.ids.insert(group.id.clone());
        if is_channel_id(&group.id) {
            self.canonical_ids.insert(group.id.clone());
        }
        if let Some(key) = channel_url_key(&group.url) {
            self.url_keys.insert(key);
        }
        if let Some(id) = canonical_id_in_url(&group.url) {
            self.url_canonical_ids.insert(id);
        }
    }

    fn contains(&self, group: &Group) -> bool {
        self.ids.contains(&group.id)
            || channel_url_key(&group.url).is_some_and(|key| self.url_keys.contains(&key))
            || canonical_id_in_url(&group.url).is_some_and(|id| self.canonical_ids.contains(&id))
            || (is_channel_id(&group.id) && self.url_canonical_ids.contains(&group.id))
    }
}

fn normalized_title(title: &str) -> String {
    title.trim().to_lowercase()
}

fn existing_playlist_id(playlists: &LocalPlaylists, title: &str) -> Option<String> {
    let wanted = normalized_title(title);
    if wanted == "watch later" {
        if let Some(wl) = playlists.get("WL") {
            return Some(wl.id.clone());
        }
    }
    playlists.playlists.iter().find(|p| normalized_title(&p.title) == wanted).map(|p| p.id.clone())
}

pub(crate) fn merge_subscriptions(parsed: &ParsedImport, subs: &mut Vec<Group>) -> ImportSummary {
    let mut summary = ImportSummary::default();
    let mut index = SubscriptionIndex::from_groups(subs);
    for group in &parsed.subscriptions {
        if index.contains(group) {
            summary.skipped += 1;
        } else {
            subs.push(group.clone());
            index.insert(group);
            summary.subscriptions += 1;
        }
    }
    summary
}

pub(crate) fn merge_playlists(parsed: &ParsedImport, playlists: &mut LocalPlaylists) -> ImportSummary {
    let mut summary = ImportSummary::default();
    playlists.ensure_watch_later();
    for imported in &parsed.playlists {
        let title = imported.title.trim();
        let title = if title.is_empty() { "Imported playlist" } else { title };
        let id = match existing_playlist_id(playlists, title) {
            Some(id) => id,
            None => {
                let id = playlists.create(title);
                summary.playlists += 1;
                id
            }
        };
        let Some(playlist) = playlists.get_mut(&id) else { continue };
        let mut seen: HashSet<String> = playlist.videos.iter().map(|video| video.id.clone()).collect();
        if id == "WL" {
            let mut added = Vec::new();
            for video in &imported.videos {
                if seen.insert(video.id.clone()) {
                    added.push(video.clone());
                    summary.playlist_videos += 1;
                } else {
                    summary.skipped += 1;
                }
            }
            added.reverse();
            added.extend(std::mem::take(&mut playlist.videos));
            playlist.videos = added;
        } else {
            for video in &imported.videos {
                if seen.insert(video.id.clone()) {
                    playlist.videos.push(video.clone());
                    summary.playlist_videos += 1;
                } else {
                    summary.skipped += 1;
                }
            }
        }
    }
    summary
}

pub(crate) fn merge_history(parsed: &ParsedImport, history: &mut History) -> ImportSummary {
    let mut summary = ImportSummary::default();
    let mut seen: HashSet<String> = history.items.iter().map(|w| w.video.id.clone()).collect();
    for video in &parsed.history {
        if history.items.len() >= 1000 || !seen.insert(video.id.clone()) {
            summary.skipped += 1;
        } else {
            history.items.push(Watched { video: video.clone(), position: 0., finished: false, watched_at: 0 });
            summary.history += 1;
        }
    }
    summary
}

pub(crate) fn preview(parsed: &ParsedImport, subs: &[Group], playlists: &LocalPlaylists, history: &History) -> ImportSummary {
    let mut subs = subs.to_vec();
    let mut playlists = playlists.clone();
    let mut history = history.clone();
    let mut summary = merge_subscriptions(parsed, &mut subs);
    summary.add(merge_playlists(parsed, &mut playlists));
    summary.add(merge_history(parsed, &mut history));
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, title: &str) -> Video {
        Video {
            id: id.into(),
            title: title.into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        }
    }

    #[test]
    fn freetube_profile_and_metadata_ndjson() {
        let text = concat!(
            "{\"_id\":\"currentLocale\",\"value\":\"en-US\"}\n",
            "{\"_id\":\"allChannels\",\"name\":\"All Channels\",\"subscriptions\":[{\"id\":\"UCsBjURrPoezykLs9EqgamOA\",\"name\":\"Fireship\",\"thumbnail\":\"https://example.invalid/a.jpg\"}]}\n",
        );
        let parsed = parse_text(text).unwrap();
        assert_eq!(parsed.source, "FreeTube subscriptions");
        assert_eq!(parsed.subscriptions.len(), 1);
        assert_eq!(parsed.subscriptions[0].id, "UCsBjURrPoezykLs9EqgamOA");
        assert_eq!(parsed.subscriptions[0].title, "Fireship");
        assert_eq!(parsed.subscriptions[0].url, "https://www.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA/videos");
    }

    #[test]
    fn freetube_playlist_and_history_ndjson() {
        let text = concat!(
            "{\"_id\":\"p1\",\"playlistName\":\"Music\",\"videos\":[{\"videoId\":\"dQw4w9WgXcQ\",\"title\":\"Song\",\"author\":\"Artist\",\"authorId\":\"UC123\",\"lengthSeconds\":\"213\"}]}\n",
            "{\"_id\":\"h1\",\"videoId\":\"dQw4w9WgXcQ\",\"title\":\"Song\",\"author\":\"Artist\",\"authorId\":\"UC123\",\"timeWatched\":1700000000}\n",
        );
        let parsed = parse_text(text).unwrap();
        assert_eq!(parsed.source, "Imported data");
        assert_eq!(parsed.playlists.len(), 1);
        assert_eq!(parsed.playlists[0].title, "Music");
        assert_eq!(parsed.playlists[0].videos[0].id, "dQw4w9WgXcQ");
        assert_eq!(parsed.playlists[0].videos[0].duration, Some(213.));
        assert_eq!(parsed.history.len(), 1);
        assert_eq!(parsed.history[0].title, "Song");
    }

    #[test]
    fn newpipe_subscriptions_json() {
        let text = r#"{
            "app_version": "0.27.0",
            "app_version_int": 1000,
            "subscriptions": [
                {"service_id": 0, "url": "https://www.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA", "name": "Fireship"}
            ]
        }"#;
        let parsed = parse_json_doc(&serde_json::from_str::<Value>(text).unwrap()).unwrap();
        assert_eq!(parsed.source, "NewPipe subscriptions");
        assert_eq!(parsed.subscriptions.len(), 1);
        assert_eq!(parsed.subscriptions[0].title, "Fireship");
    }

    #[test]
    fn takeout_subscriptions_csv() {
        let text = "Channel Id,Channel Url,Channel Title\nUCsBjURrPoezykLs9EqgamOA,http://www.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA,\"Fireship, Inc\"\n";
        let parsed = parse_text(text).unwrap();
        assert_eq!(parsed.source, "YouTube subscriptions (CSV)");
        assert_eq!(parsed.subscriptions[0].title, "Fireship, Inc");
    }

    #[test]
    fn takeout_opml() {
        let text = r#"<?xml version="1.0"?><opml version="1.0"><body><outline text="YouTube Subscriptions"><outline text="Fireship &amp; Co" xmlUrl="https://www.youtube.com/feeds/videos.xml?channel_id=UCsBjURrPoezykLs9EqgamOA"/></outline></body></opml>"#;
        let parsed = parse_text(text).unwrap();
        assert_eq!(parsed.source, "YouTube subscriptions (OPML)");
        assert_eq!(parsed.subscriptions[0].id, "UCsBjURrPoezykLs9EqgamOA");
        assert_eq!(parsed.subscriptions[0].title, "Fireship & Co");
    }

    #[test]
    fn takeout_watch_history_json() {
        let text = r#"[
            {"header":"YouTube","title":"Watched Song Title","titleUrl":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","subtitles":[{"name":"Artist","url":"https://www.youtube.com/channel/UC1234567890123456789012"}],"time":"2026-01-01T00:00:00.000Z"},
            {"title":"Watched a video that has been removed from YouTube"}
        ]"#;
        let parsed = parse_text(text).unwrap();
        assert_eq!(parsed.source, "YouTube watch history");
        assert_eq!(parsed.history.len(), 1);
        assert_eq!(parsed.history[0].id, "dQw4w9WgXcQ");
        assert_eq!(parsed.history[0].title, "Song Title");
        assert_eq!(parsed.history[0].channel.as_deref(), Some("Artist"));
        assert_eq!(
            parsed.history[0].channel_url.as_deref(),
            Some("https://www.youtube.com/channel/UC1234567890123456789012")
        );
    }

    #[test]
    fn imported_urls_are_restricted_to_youtube_hosts() {
        assert_eq!(
            safe_thumbnail(Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hq.jpg")).as_deref(),
            Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hq.jpg")
        );
        assert_eq!(safe_thumbnail(Some("http://i.ytimg.com/vi/dQw4w9WgXcQ/hq.jpg")), None);
        assert_eq!(safe_thumbnail(Some("https://i.ytimg.com:8443/vi/dQw4w9WgXcQ/hq.jpg")), None);
        assert_eq!(safe_thumbnail(Some("https://user@i.ytimg.com/vi/dQw4w9WgXcQ/hq.jpg")), None);
        assert_eq!(safe_thumbnail(Some("https://example.invalid/a.jpg")), None);
        assert_eq!(
            youtube_channel_url("https://www.youtube.com/@Fireship").as_deref(),
            Some("https://www.youtube.com/@Fireship")
        );
        assert_eq!(youtube_channel_url("https://example.invalid/channel/UC123"), None);
        assert_eq!(xml_unescape("Fireship &amp;quot; Co"), "Fireship &quot; Co");
    }

    #[test]
    fn subscription_duplicates_use_ids_and_canonical_urls() {
        let existing = Group {
            id: "UCsBjURrPoezykLs9EqgamOA".into(),
            title: "Fireship".into(),
            url: "https://www.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA/videos".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let same_url = Group {
            id: "some-handle".into(),
            title: "Duplicate".into(),
            url: "https://m.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA/shorts".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let parsed = ParsedImport { subscriptions: vec![existing.clone(), same_url], ..Default::default() };
        let mut subs = Vec::new();
        let summary = merge_subscriptions(&parsed, &mut subs);
        assert_eq!(summary.subscriptions, 1);
        assert_eq!(summary.skipped, 1);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, existing.id);
    }

    #[test]
    fn merging_is_non_destructive_and_repeatable() {
        let existing_sub = Group {
            id: "UCsBjURrPoezykLs9EqgamOA".into(),
            title: "Fireship".into(),
            url: "https://www.youtube.com/channel/UCsBjURrPoezykLs9EqgamOA/videos".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let new_sub = Group {
            id: "UCabcdefghijklmnopqrstuv".into(),
            title: "New".into(),
            url: "https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv/videos".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let mut playlists = LocalPlaylists::default();
        playlists.ensure_watch_later();
        let existing_list = playlists.create("Music");
        playlists.add(&existing_list, &video("dQw4w9WgXcQ", "Old"));
        let mut history = History::default();
        history.items.push(Watched { video: video("dQw4w9WgXcQ", "Old"), position: 0., finished: false, watched_at: 0 });
        let parsed = ParsedImport {
            source: String::new(),
            subscriptions: vec![existing_sub.clone(), new_sub.clone()],
            playlists: vec![ImportedPlaylist {
                title: "Music".into(),
                videos: vec![video("dQw4w9WgXcQ", "Old"), video("aaaaaaaaaaa", "New")],
            }],
            history: vec![video("dQw4w9WgXcQ", "Old"), video("aaaaaaaaaaa", "New")],
        };
        let summary = preview(&parsed, std::slice::from_ref(&existing_sub), &playlists, &history);
        assert_eq!(summary, ImportSummary { subscriptions: 1, playlists: 0, playlist_videos: 1, history: 1, skipped: 3 });

        let mut subs = vec![existing_sub];
        let mut lists = playlists.clone();
        let mut hist = history.clone();
        let mut actual = merge_subscriptions(&parsed, &mut subs);
        actual.add(merge_playlists(&parsed, &mut lists));
        actual.add(merge_history(&parsed, &mut hist));
        assert_eq!(actual, summary);
        assert_eq!(subs.len(), 2);
        assert_eq!(lists.get(&existing_list).unwrap().videos.len(), 2);
        assert_eq!(hist.items.len(), 2);

        let again = preview(&parsed, &subs, &lists, &hist);
        assert_eq!(again.total_new(), 0);
        assert_eq!(again.skipped, 6);
    }

    #[test]
    fn unrecognized_and_empty_files_are_errors() {
        assert_eq!(parse_text("hello world").unwrap_err(), UNKNOWN);
        assert_eq!(parse_text("{\"_id\":\"allChannels\",\"subscriptions\":[]}").unwrap_err(), NOTHING);
        assert_eq!(parse_text("").unwrap_err(), NOTHING);
    }
}
