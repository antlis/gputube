//! Actions on the logged-in YouTube account (subscribe, like, save to playlist), done through
//! YouTube's internal "InnerTube" API the way yt-dlp authenticates its own requests: browser
//! cookies plus a SAPISIDHASH Authorization header. Cookies stay in memory only.

use crate::backend::auth::Auth;
use crate::backend::oauth;
use crate::backend::store::Config;
use crate::backend::yt::{ChannelAbout, ChannelLink, Comment, CommentActions, CommentPage, CommentRepliesPage, CommentSort, Group, SearchBundle, Video};
use serde_json::{Value, json};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const ORIGIN: &str = "https://www.youtube.com";
const CLIENT_VERSION: &str = "2.20260708.00.00";
/// The browser's Playlists channel-tab params.
const CHANNEL_PLAYLISTS_PARAMS: &str = "EglwbGF5bGlzdHPyBgoKCEIGCgIQaCIA";
/// The browser's About panel params (the page's header links to `…/about`).
const CHANNEL_ABOUT_PARAMS: &str = "EgVhYm91dA==";

#[derive(Clone)]
pub struct Account {
    cookie_header: String,
    sapisid: String,
    /// Made from cookies kept from an earlier export (`kept`), which YouTube may have rotated since.
    pub from_kept: bool,
    /// Uses the TV device login's bearer token instead of browser cookies.
    tv: bool,
}

/// The account the list fetches use (see `yt.rs`), so each doesn't export the browser's cookies
/// again: the last one the app loaded, else a fresh load. Forgotten when the login changes.
static SHARED: Mutex<Option<Arc<Account>>> = Mutex::new(None);
static LOADING: Mutex<()> = Mutex::new(());
/// Held while the browser's cookies are read again (`refresh`, `refresh_kept`).
static REFRESHING: Mutex<()> = Mutex::new(());

pub fn remember(account: &Arc<Account>) {
    *SHARED.lock().unwrap() = Some(account.clone());
}

pub fn forget() {
    *SHARED.lock().unwrap() = None;
    let _ = std::fs::remove_file(kept_path());
}

pub fn shared(cfg: &Config) -> Result<Arc<Account>, String> {
    // Lists asked for together (feed and recommendations at start) wait for one cookie export
    // instead of each running their own.
    let _one = LOADING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = SHARED.lock().unwrap().clone() {
        return Ok(a);
    }
    let a = Arc::new(Account::load(cfg)?);
    remember(&a);
    Ok(a)
}

/// `f` with the shared account; once more with cookies read from the browser now when kept ones
/// were refused (`f` must not have delivered anything when it fails).
pub fn with_shared<R>(cfg: &Config, mut f: impl FnMut(&Account) -> Result<R, String>) -> Result<R, String> {
    let a = shared(cfg)?;
    match f(&a) {
        // Kept cookies, or ones read at start that YouTube has rotated since (a long-running app):
        // read the browser's again, which is what restarting the app did.
        Err(e) if a.from_kept || (e == SIGNED_OUT && !a.tv) => {
            crate::backend::yt::timing(&format!("cookies refused ({e})"), std::time::Instant::now());
            f(&*refresh(cfg, &a)?)
        }
        r => r,
    }
}

/// The account with cookies read from the browser now, because `stale` was refused; for the
/// lists too. Lists refused together wait for one read.
pub fn refresh(cfg: &Config, stale: &Arc<Account>) -> Result<Arc<Account>, String> {
    let _one = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = SHARED.lock().unwrap().clone().filter(|a| !Arc::ptr_eq(a, stale)) {
        return Ok(a);
    }
    let a = Arc::new(Account::load_fresh(cfg)?);
    remember(&a);
    Ok(a)
}

/// At start: read the browser's cookies again in the background when kept ones are in use. A
/// browser that is running rotates them, and YouTube soon stops taking the old ones; lists start
/// with the kept ones meanwhile, and one they turn out refused for waits for this read.
pub fn refresh_kept(cfg: &Config) {
    let Auth::Browser(browser) = &cfg.auth else { return };
    if kept(browser).is_none() {
        return;
    }
    let _one = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
    // A refused list may have read them first.
    if SHARED.lock().unwrap().as_ref().is_some_and(|a| !a.from_kept) {
        return;
    }
    if let Ok(a) = Account::load_fresh(cfg) {
        remember(&Arc::new(a));
    }
}

/// How often a running app reads the browser's cookies again. A browser that is open rotates
/// them, and YouTube soon stops taking the copy made before; reading again is how the app keeps up
/// (it costs a yt-dlp run, a couple of seconds). A refused request reads again at once anyway.
const REREAD: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// For the life of the app: `refresh_kept` once, then read the browser's cookies again every
/// `REREAD`. Does nothing for a cookies file (it doesn't rotate) or while logged out.
pub fn keep_fresh() -> ! {
    refresh_kept(&Config::load());
    loop {
        std::thread::sleep(REREAD);
        let cfg = Config::load();
        if !matches!(cfg.auth, Auth::Browser(_)) {
            continue;
        }
        let _one = REFRESHING.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(a) = Account::load_fresh(&cfg) {
            remember(&Arc::new(a));
        }
    }
}

/// Drop the kept cookies: a run with them was refused, so the next one reads the browser.
pub fn forget_kept() {
    let _ = std::fs::remove_file(kept_path());
}

/// Reading the browser's cookies takes seconds (yt-dlp, the keyring), so the last export is kept
/// for the next start: in the session's private runtime folder (gone at logout), readable only by
/// the user, for at most `KEEP`, and only for the same browser. A login change deletes it.
const KEEP: std::time::Duration = std::time::Duration::from_secs(12 * 3600);

fn kept_path() -> std::path::PathBuf {
    match crate::platform::paths::session_dir() {
        Some(dir) => dir.join("gputube-cookies.txt"),
        None => dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("gputube").join("cookies.txt"),
    }
}

fn kept(browser: &str) -> Option<String> {
    let path = kept_path();
    let age = std::fs::metadata(&path).ok()?.modified().ok()?.elapsed().ok()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let (first, rest) = text.split_once('\n')?;
    (age < KEEP && first == format!("# browser: {browser}")).then(|| rest.to_string())
}

fn keep(browser: &str, text: &str) {
    let path = kept_path();
    let tmp = path.with_extension("tmp");
    if write_private(&tmp, &format!("# browser: {browser}\n{text}")).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// A copy of the kept cookies for one yt-dlp run, so it skips reading the browser (yt-dlp writes
/// its jar back to the file it is given, so each run gets its own). The caller deletes it.
pub fn kept_copy(browser: &str) -> Option<std::path::PathBuf> {
    let text = kept(browser)?;
    Account::from_cookies(&text).ok()?;
    let path = kept_path().with_file_name(format!("gputube-cookies-run-{}.txt", std::process::id()));
    write_private(&path, &text).ok()?;
    Some(path)
}

/// Write a new file only the user can read.
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::remove_file(path);
    crate::platform::fs::private_file().write(true).create_new(true).open(path)?.write_all(text.as_bytes())
}

/// One request's worth of the watch history, and where the next request should continue.
pub struct HistoryPage {
    pub videos: Vec<Video>,
    /// YouTube's continuation token for the page after `videos`; None at the end.
    pub next: Option<String>,
}

/// One page of a YouTube browse list and the continuation for the next scroll.
pub struct BrowsePage {
    pub videos: Vec<Video>,
    pub next: Option<String>,
    /// More continuation tokens to follow after `next` (TV home shelves after its feed ends).
    pub more: Vec<String>,
    /// Feedback tokens for recommendation actions, keyed by video id.
    pub feedback: std::collections::HashMap<String, RecommendationFeedback>,
    /// Server-provided filter chips (e.g. the signed-in home feed), in YouTube's order.
    pub chips: Vec<BrowseChip>,
}

/// One filter chip YouTube offers for a feed: its label, selected state and the params or
/// continuation token that fetches that chip's feed.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BrowseChip {
    pub label: String,
    #[serde(default)]
    pub params: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub selected: bool,
    /// A TV home shelf used as a chip: its already-loaded videos and its own continuation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shelf: Option<BrowseShelf>,
}

/// The videos of one TV home shelf and the token for its next page.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BrowseShelf {
    pub videos: Vec<Video>,
    #[serde(default)]
    pub next: Option<String>,
}

impl BrowseChip {
    /// YouTube's "All" chip restores the unfiltered feed.
    pub fn is_all(&self) -> bool {
        self.label.eq_ignore_ascii_case("all")
    }
}

/// Tokens YouTube returned for a recommended video's negative feedback actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecommendationFeedback {
    pub not_interested: Option<String>,
    pub block_channel: Option<String>,
}

impl RecommendationFeedback {
    pub fn merge(&mut self, other: Self) {
        self.not_interested = self.not_interested.take().or(other.not_interested);
        self.block_channel = self.block_channel.take().or(other.block_channel);
    }
}

/// The signed-in account as far as YouTube's guide endpoint shows it: handle like
/// "@username", and the avatar the guide draws next to it.
#[derive(Clone, Debug, Default)]
pub struct Me {
    pub name: Option<String>,
    pub handle: Option<String>,
    pub avatar: Option<String>,
}

/// What the account thinks of one video.
#[derive(Clone, Debug, Default)]
pub struct VideoStatus {
    pub channel_id: Option<String>,
    /// The channel's name, as the watch page shows it.
    pub channel: Option<String>,
    pub subscribed: bool,
    pub liked: bool,
    pub disliked: bool,
    /// The channel's avatar URL.
    pub avatar: Option<String>,
    /// As YouTube words them: "8.5K views", "1 year ago", "814 subscribers".
    pub views: Option<String>,
    pub date: Option<String>,
    pub subscribers: Option<String>,
}

/// A playlist the account can add a video to, as YouTube's Save menu lists it.
#[derive(Clone, Debug)]
pub struct SaveOption {
    pub id: String,
    pub title: String,
    /// The video is already in it.
    pub contains: bool,
}

/// What a failed account call says when YouTube no longer accepts the login (see `signed_out`).
pub const SIGNED_OUT: &str = "YouTube no longer accepts this account's sign-in. Sign in again in Settings → Account.";

/// Whether YouTube answered as to a signed-out visitor (its responses say so in `loggedOut`).
fn signed_out(response: &Value) -> bool {
    response["responseContext"]["mainAppWebResponseContext"]["loggedOut"].as_bool() == Some(true)
}

/// Whether "signed out" is an error for this request: your lists and account actions need the
/// login, public pages (a video, a channel, search) answer the same with or without it.
fn needs_login(endpoint: &str, body: &Value) -> bool {
    match endpoint {
        "next" | "search" | "player" | "navigation/resolve_url" => false,
        "browse" => matches!(body["browseId"].as_str(), Some("FEhistory" | "FEsubscriptions" | "FEchannels" | "FEplaylist_aggregation" | "VLWL" | "VLLL")),
        _ => true,
    }
}

impl Account {
    /// Read the YouTube cookies: from a cookies file, or from the browser (see `load_fresh`),
    /// using the ones kept from the last export when there are.
    pub fn load(cfg: &Config) -> Result<Self, String> {
        if let Auth::Browser(browser) = &cfg.auth {
            if let Some(Ok(a)) = kept(browser).map(|text| Self::from_cookies(&text)) {
                return Ok(Self { from_kept: true, ..a });
            }
        }
        Self::load_fresh(cfg)
    }

    /// Read the YouTube cookies: from a cookies file, or exported from the browser via yt-dlp
    /// into a private runtime file that is deleted right after reading (and kept, see `KEEP`).
    pub fn load_fresh(cfg: &Config) -> Result<Self, String> {
        if matches!(cfg.auth, Auth::Device) {
            return Self::tv();
        }
        let text = match &cfg.auth {
            Auth::CookiesFile(f) => std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?,
            Auth::Browser(browser) => {
                let start = std::time::Instant::now();
                let (text, spec) = export_browser_cookies(browser)?;
                crate::backend::yt::timing(&format!("cookies from {spec}"), start);
                // yt-dlp sometimes needs a keyring suffix ("brave+gnomekeyring") to read
                // Chromium's encrypted cookies. Remember the spec that worked so every
                // later call agrees — but only when auth.json (not config.toml) is the
                // login's source; hand-edited values stay hand-edited.
                // Skipped when auth.json changed meanwhile (log out, another browser): a
                // slow export must not write a stale login back.
                if &spec != browser && cfg.cookies_file.is_none() && cfg.cookies_from_browser.is_none() && Auth::load() == cfg.auth {
                    Auth::Browser(spec).save();
                }
                text
            }
            Auth::Device | Auth::None => return Err("not logged in".into()),
        };
        let account = Self::from_cookies(&text)?;
        // Only a login is kept: anything else would stand in for the browser's for hours.
        if let Auth::Browser(browser) = &cfg.auth {
            keep(browser, &text);
        }
        Ok(account)
    }

    /// No login: what YouTube answers anyone (search, public playlists).
    pub fn anonymous() -> Self {
        Self { cookie_header: String::new(), sapisid: String::new(), from_kept: false, tv: false }
    }

    /// The TV device login's account (tokens live in oauth.json).
    fn tv() -> Result<Self, String> {
        if oauth::signed_in() {
            Ok(Self { cookie_header: String::new(), sapisid: String::new(), from_kept: false, tv: true })
        } else {
            Err("not logged in".into())
        }
    }

    /// Parse a Netscape cookies.txt; needs at least one YouTube login cookie.
    /// Also used to validate a cookies.txt before importing it.
    pub fn from_cookies(text: &str) -> Result<Self, String> {
        let cookies: Vec<(String, String)> = text
            .lines()
            .map(|l| l.strip_prefix("#HttpOnly_").unwrap_or(l))
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f.len() == 7 && f[0].ends_with("youtube.com")).then(|| (f[5].to_string(), f[6].to_string()))
            })
            .collect();
        let get = |name: &str| cookies.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        // YouTube itself falls back to __Secure-3PAPISID when SAPISID is missing.
        let sapisid = get("SAPISID").or_else(|| get("__Secure-3PAPISID")).ok_or("no YouTube login cookies")?;
        let cookie_header = cookies.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; ");
        Ok(Self { cookie_header, sapisid, from_kept: false, tv: false })
    }

    /// Who is signed in: the guide endpoint's entry for your own channel. A missing handle
    /// is not an error — only a failed request is (expired cookies answer 401/403).
    pub fn me(&self) -> Result<Me, String> {
        if self.tv {
            let info = oauth::fetch_me()?;
            return Ok(Me { name: Some(info.name), handle: info.handle, avatar: info.avatar });
        }
        let guide = self.post("guide", json!({}))?;
        let (mut handle, mut avatar) = (None, None);
        walk(&guide, &mut |key, v| match key {
            "channelHandleRenderer" if handle.is_none() => {
                handle = v.get("channelHandleText").and_then(renderer_text);
                avatar = v["avatar"]["thumbnails"].as_array().and_then(|t| t.last()).and_then(|t| t["url"].as_str()).map(String::from);
            }
            "accountName" if handle.is_none() => handle = renderer_text(v),
            _ => {}
        });
        Ok(Me { name: None, handle, avatar })
    }

    /// Account-level request: the TV client when signed in with Google, else the cookie client.
    fn account_post(&self, endpoint: &str, body: Value) -> Result<Value, String> {
        if self.tv { oauth::tv_call(endpoint, body) } else { self.post(endpoint, body) }
    }

    fn post(&self, endpoint: &str, mut body: Value) -> Result<Value, String> {
        body["context"] = json!({ "client": { "clientName": "WEB", "clientVersion": CLIENT_VERSION, "hl": "en" } });
        let account_only = needs_login(endpoint, &body);
        let mut req = crate::backend::http::agent()
            .post(&format!("{ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false"))
            .set("Origin", ORIGIN)
            .set("X-Origin", ORIGIN)
            .set("X-YouTube-Client-Name", "1");
        if !self.sapisid.is_empty() {
            let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
            let hash = sha1_smol::Sha1::from(format!("{ts} {} {ORIGIN}", self.sapisid)).digest().to_string();
            req = req
                .set("Cookie", &self.cookie_header)
                .set("Authorization", &format!("SAPISIDHASH {ts}_{hash}"))
                .set("X-Goog-AuthUser", "0");
        }
        let resp = req
            .set("X-YouTube-Client-Version", CLIENT_VERSION)
            .send_json(body)
            .map_err(|e| match e {
                // An account call YouTube answers with 401 is not logged in: the login is no longer accepted.
                ureq::Error::Status(401, _) if !self.sapisid.is_empty() => SIGNED_OUT.to_string(),
                ureq::Error::Status(code, _) => format!("YouTube refused ({code})"),
                e => e.to_string(),
            })?;
        let json: Value = resp.into_json().map_err(|e| e.to_string())?;
        // A login YouTube no longer accepts still gets answers, as a signed-out visitor: an empty
        // history, no subscriptions. Taken for what it is, so those don't replace the real lists.
        if !self.sapisid.is_empty() && account_only && signed_out(&json) {
            return Err(SIGNED_OUT.to_string());
        }
        Ok(json)
    }

    /// Like and subscription state for a video (read-only).
    pub fn status(&self, video_id: &str) -> Result<VideoStatus, String> {
        let next = if self.tv {
            Arc::new(self.account_post("next", json!({ "videoId": video_id }))?)
        } else {
            self.watch_page(video_id)?
        };
        // The first subscribe button / like state is the watched video's; related videos come later.
        let (mut sub, mut like, mut owner, mut primary) = (None, None, None, None);
        walk(&next, &mut |key, v| match key {
            "subscribeButtonRenderer" if sub.is_none() => sub = Some(v.clone()),
            "videoOwnerRenderer" if owner.is_none() => owner = Some(v.clone()),
            "videoPrimaryInfoRenderer" if primary.is_none() => primary = Some(v.clone()),
            "likeStatus" if like.is_none() => like = v.as_str().map(String::from),
            _ => {}
        });
        let sub = sub.unwrap_or_default();
        let owner_id = owner.as_ref().and_then(|o| o["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()).filter(|id| id.starts_with("UC"));
        Ok(VideoStatus {
            channel_id: sub["channelId"].as_str().or(owner_id).map(String::from),
            channel: owner.as_ref().and_then(|o| full_text(&o["title"])),
            subscribed: sub["subscribed"].as_bool().unwrap_or(false),
            liked: like.as_deref() == Some("LIKE"),
            disliked: like.as_deref() == Some("DISLIKE"),
            views: {
                let count = |key: &str| text(&primary, &["viewCount", "videoViewCountRenderer", key, "simpleText"]);
                // Newer videos lack the short form, or give it without the word "views".
                count("shortViewCount")
                    .or_else(|| count("extraShortViewCount").map(|n| format!("{n} views")))
                    .or_else(|| count("viewCount"))
            },
            date: text(&primary, &["relativeDateText", "simpleText"]),
            subscribers: text(&owner, &["subscriberCountText", "simpleText"]),
            avatar: owner.and_then(|o| o["thumbnail"]["thumbnails"][0]["url"].as_str().map(String::from)),
        })
    }

    /// The video's upload date, as the watch page words it ("Dec 6, 2026").
    pub fn published(&self, video_id: &str) -> Result<String, String> {
        let next = self.watch_page(video_id)?;
        primary_date(&next).ok_or_else(|| "no upload date".to_string())
    }

    /// The watch history's first page, newest first, each entry with its day ("Dec 5") in
    /// `watched`. Shorts are in it too (`short`). A video watched on several
    /// days is listed once, at its latest.
    pub fn history(&self, limit: usize) -> Result<HistoryPage, String> {
        let resp = self.account_post("browse", json!({ "browseId": "FEhistory" }))?;
        self.history_pages(resp, limit)
    }

    /// The history page after one already read, continuing from its `next` token.
    pub fn history_more(&self, token: &str, limit: usize) -> Result<HistoryPage, String> {
        let resp = self.account_post("browse", json!({ "continuation": token }))?;
        self.history_pages(resp, limit)
    }

    fn history_pages(&self, resp: Value, limit: usize) -> Result<HistoryPage, String> {
        read_history_pages(resp, limit, |token| self.account_post("browse", json!({ "continuation": token })))
    }

    /// Your playlists (the "Playlists" page of the library), without Watch later and Liked videos,
    /// which YouTube lists elsewhere. Follows the continuation pages.
    pub fn playlists(&self) -> Result<Vec<crate::backend::yt::Group>, String> {
        let mut out = Vec::new();
        let mut resp = self.account_post("browse", json!({ "browseId": "FEplaylist_aggregation" }))?;
        for _ in 0..8 {
            walk(&resp, &mut |key, v| {
                if key == "tileRenderer" {
                    if let Some(g) = tv_playlist_group(v) {
                        if g.id != "WL" && g.id != "LL" {
                            out.push(g);
                        }
                    }
                    return;
                }
                if key != "lockupViewModel" || v["contentType"] != "LOCKUP_CONTENT_TYPE_PLAYLIST" {
                    return;
                }
                let (Some(id), Some(title)) = (v["contentId"].as_str(), v["metadata"]["lockupMetadataViewModel"]["title"]["content"].as_str()) else { return };
                // Your own playlists start their first row with who can see them; saved ones with the channel.
                let privacy = v["metadata"]["lockupMetadataViewModel"]["metadata"]["contentMetadataViewModel"]["metadataRows"][0]["metadataParts"][0]["text"]["content"]
                    .as_str()
                    .filter(|t| matches!(*t, "Private" | "Public" | "Unlisted"))
                    .map(String::from);
                let thumb = v["contentImage"]["collectionThumbnailViewModel"]["primaryThumbnail"]["thumbnailViewModel"]["image"]["sources"][0]["url"].as_str();
                out.push(crate::backend::yt::Group {
                    id: id.into(),
                    title: title.into(),
                    url: format!("https://www.youtube.com/playlist?list={id}"),
                    thumb: thumb.map(String::from),
                    subscribers: None,
                    privacy,
                });
            });
            let mut token = None;
            walk(&resp, &mut |key, v| {
                if key == "continuationCommand" && token.is_none() {
                    token = v["token"].as_str().map(String::from);
                }
            });
            match token {
                Some(token) => resp = self.account_post("browse", json!({ "continuation": token }))?,
                None => break,
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|g| seen.insert(g.id.clone()));
        Ok(out)
    }

    /// The videos of a browse page ("FEsubscriptions", "FEwhat_to_watch", "VL<playlist id>"),
    /// handed to `on` page by page as they arrive, until `limit`. The number delivered.
    pub fn browse_videos(&self, browse_id: &str, limit: usize, on: &mut dyn FnMut(Video)) -> Result<usize, String> {
        let first = self.account_post("browse", json!({ "browseId": browse_id }))?;
        self.paged(self.tv, "browse", first, limit, collect_videos, |v| &v.id, on)
    }

    /// One browse/list page (first request, a chip's browse params, or a continuation token),
    /// with the token for the next page. At most one page beyond `limit` is delivered so a
    /// caller can append without counting the same page twice. Bounded if YouTube keeps
    /// returning empty continuations.
    pub fn browse_page(&self, browse_id: Option<&str>, params: Option<&str>, continuation: Option<&str>, limit: usize) -> Result<BrowsePage, String> {
        let mut body = browse_body(browse_id, params, continuation)?;
        let mut resp = self.account_post("browse", body.clone())?;
        let mut videos = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut tokens = std::collections::HashSet::new();
        let mut feedback = std::collections::HashMap::new();
        let mut chips = Vec::new();
        let mut shelves = Vec::new();
        let mut pending = std::collections::VecDeque::new();
        let shelf_feed = browse_id.is_some() && params.is_none() && continuation.is_none();
        if let Some(token) = continuation {
            tokens.insert(token.to_string());
        }
        for _ in 0..50 {
            collect_browse_page(&resp, &mut seen, &mut videos);
            collect_recommendation_feedback(&resp, &mut feedback);
            if chips.is_empty() {
                chips = browse_chips(&resp);
            }
            if shelf_feed {
                merge_shelves(&mut shelves, tv_shelves(&resp));
            }
            if tv_home_page(&resp) {
                for token in tv_shelf_tokens(&resp) {
                    if tokens.insert(token.clone()) {
                        pending.push_back(token);
                    }
                }
            }
            let mut next = continuation_token(&resp).filter(|token| !token.is_empty() && tokens.insert(token.clone()));
            if next.is_none() {
                next = pending.pop_front();
            }
            if videos.len() >= limit || next.is_none() {
                let mut chips = chips;
                if chips.is_empty() && shelf_feed && !shelves.is_empty() {
                    chips.push(BrowseChip { label: "All".into(), selected: true, ..Default::default() });
                    chips.extend(shelves);
                }
                return Ok(BrowsePage { videos, next, feedback, chips, more: pending.into_iter().collect() });
            }
            body = json!({ "continuation": next.expect("checked above") });
            resp = self.account_post("browse", body.clone())?;
        }
        let mut chips = chips;
        if chips.is_empty() && shelf_feed && !shelves.is_empty() {
            chips.push(BrowseChip { label: "All".into(), selected: true, ..Default::default() });
            chips.extend(shelves);
        }
        Ok(BrowsePage { videos, next: None, feedback, chips, more: pending.into_iter().collect() })
    }

    /// Record YouTube's negative feedback for a recommended video using its feedback token.
    pub fn recommendation_feedback(&self, token: &str) -> Result<(), String> {
        if token.is_empty() {
            return Ok(());
        }
        let response = self.account_post("feedback", json!({ "feedbackTokens": [token] }))?;
        if let Some(error) = response.get("error").filter(|error| !error.is_null()) {
            return Err(format!("YouTube refused recommendation feedback: {error}"));
        }
        Ok(())
    }

    /// Search results, page by page, until `limit`. `params` is the base64 protobuf of the UI's filters.
    pub fn search_videos(&self, query: &str, params: &str, limit: usize, on: &mut dyn FnMut(Video)) -> Result<usize, String> {
        let mut body = json!({ "query": query });
        if !params.is_empty() {
            body["params"] = json!(params);
        }
        let first = self.post("search", body)?;
        self.paged(false, "search", first, limit, collect_videos, |v| &v.id, on)
    }

    /// The first page of search results, split into channels, videos and playlists. Used by
    /// quick jump so it can offer live destinations without affecting the Search tab.
    pub fn search_mixed(&self, query: &str, limit: usize) -> Result<SearchBundle, String> {
        let page = self.post("search", json!({ "query": query }))?;
        Ok(collect_search_mixed(&page, limit))
    }

    /// A video's watch page data (`next`): its like and subscribe state, the way to its comments.
    /// The last one is kept, so the comments of the playing video don't ask for it again.
    fn watch_page(&self, video_id: &str) -> Result<Arc<Value>, String> {
        static LAST: Mutex<Option<(String, Arc<Value>)>> = Mutex::new(None);
        if let Some((_, page)) = LAST.lock().unwrap().clone().filter(|(id, _)| id == video_id) {
            return Ok(page);
        }
        let page = Arc::new(self.post("next", json!({ "videoId": video_id }))?);
        *LAST.lock().unwrap() = Some((video_id.to_string(), page.clone()));
        Ok(page)
    }

    /// A video's description as its uploader wrote it (the plain text, links as they were typed,
    /// which the watch page shows rewritten). Empty when there is none.
    pub fn description(&self, video_id: &str) -> Result<String, String> {
        let player = self.post("player", json!({ "videoId": video_id, "contentCheckOk": true, "racyCheckOk": true }))?;
        let details = &player["videoDetails"];
        if details["videoId"].as_str() != Some(video_id) {
            return Err("no video details".into());
        }
        Ok(details["shortDescription"].as_str().unwrap_or("").trim().to_string())
    }

    /// One page of top-level comments, in YouTube's selected order. `continuation` is either a
    /// page token or a sort token from the header; without one the comments section's first
    /// continuation comes from the watch page.
    pub fn comments(&self, video_id: &str, continuation: Option<&str>) -> Result<CommentPage, String> {
        let token = match continuation {
            Some(token) => token.to_string(),
            None => {
                let page = self.watch_page(video_id)?;
                // The comments section is a continuation of the watch page; turned off comments have none.
                let mut token = None;
                walk(&page, &mut |key, v| {
                    if key == "itemSectionRenderer" && v["sectionIdentifier"].as_str() == Some("comment-item-section") {
                        walk(v, &mut |key, v| {
                            if key == "continuationCommand" && token.is_none() {
                                token = v["token"].as_str().filter(|t| !t.is_empty()).map(String::from);
                            }
                        });
                    }
                });
                token.ok_or("no comments")?
            }
        };
        let page = self.post("next", json!({ "continuation": token }))?;
        let parsed = parse_comment_page(&page);
        if continuation.is_none() && comment_page_is_unrecognized_empty(&parsed) {
            return Err("empty comments page".into());
        }
        Ok(parsed)
    }

    /// One page of replies under a comment, continuing from the thread's reply token.
    pub fn comment_replies(&self, continuation: &str) -> Result<CommentRepliesPage, String> {
        let page = self.post("next", json!({ "continuation": continuation }))?;
        Ok(parse_comment_replies_page(&page))
    }

    /// The WEB session is required for YouTube's comment write endpoints.
    fn require_comment_session(&self) -> Result<(), String> {
        if self.tv || self.sapisid.is_empty() {
            Err("Sign in with browser cookies to post or react to comments on YouTube".into())
        } else {
            Ok(())
        }
    }

    /// Create a comment using `createCommentParams` (the top-level box, or a legacy reply box).
    pub fn post_comment(&self, params: &str, text: &str) -> Result<(), String> {
        self.require_comment_session()?;
        let text = text.trim();
        if text.is_empty() {
            return Err("Enter a comment first".into());
        }
        let response = self.account_post("comment/create_comment", json!({ "createCommentParams": params, "commentText": text }))?;
        if response.get("error").is_some_and(|e| !e.is_null()) {
            return Err("YouTube refused the comment".into());
        }
        Ok(())
    }

    /// Reply using a modern reply box's `createReplyParams`. A non-idempotent write is
    /// never retried through the top-level `createCommentParams` endpoint.
    pub fn post_comment_reply(&self, params: &str, text: &str) -> Result<(), String> {
        self.require_comment_session()?;
        let text = text.trim();
        if text.is_empty() {
            return Err("Enter a comment first".into());
        }
        let response = self.account_post("comment/create_comment_reply", json!({ "createReplyParams": params, "commentText": text }))?;
        if response.get("error").is_some_and(|e| !e.is_null()) {
            return Err("YouTube refused the reply".into());
        }
        Ok(())
    }

    /// Run a comment's `performCommentActionEndpoint` commands (like/unlike/dislike/undislike).
    pub fn perform_comment_action(&self, actions: &[String]) -> Result<(), String> {
        self.require_comment_session()?;
        if actions.is_empty() {
            return Err("This comment has no reaction action".into());
        }
        let response = self.account_post("comment/perform_comment_action", json!({ "actions": actions }))?;
        if response.get("error").is_some_and(|e| !e.is_null()) {
            return Err("YouTube refused the reaction".into());
        }
        Ok(())
    }

    /// A channel id (UC…) for a channel page's link of any kind (@handle, /c/, /user/).
    fn channel_id(&self, channel: &str) -> Result<String, String> {
        if channel.starts_with("UC") {
            return Ok(channel.to_string());
        }
        if let Some(id) = channel.strip_prefix("https://www.youtube.com/channel/").filter(|id| id.starts_with("UC") && !id.contains('/')) {
            return Ok(id.to_string());
        }
        let resp = self.post("navigation/resolve_url", json!({ "url": channel }))?;
        resp["endpoint"]["browseEndpoint"]["browseId"].as_str().filter(|id| id.starts_with("UC")).ok_or_else(|| "not a channel".into()).map(String::from)
    }

    /// One tab of a channel, page by page, until `limit`. `channel`: a channel id (UC…), or a
    /// channel page's link of any kind (@handle, /c/, /user/), which YouTube resolves first.
    pub fn channel_videos(&self, channel: &str, tab: ChannelTab, limit: usize, on: &mut dyn FnMut(Video)) -> Result<usize, String> {
        let id = self.channel_id(channel)?;
        let first = self.post("browse", json!({ "browseId": id, "params": tab.params() }))?;
        // Parameters YouTube no longer knows get the channel's Home tab instead: a mix of
        // shelves, not this list. Only the tab asked for is taken.
        let mut selected = None;
        walk(&first, &mut |key, v| {
            if key == "tabRenderer" && v["selected"].as_bool() == Some(true) {
                selected = selected.take().or_else(|| v["title"].as_str().map(String::from));
            }
        });
        if selected.as_deref() != Some(tab.title()) {
            return Err(format!("YouTube answered with the {} tab", selected.as_deref().unwrap_or("wrong")));
        }
        // The rows of a channel's own tab don't name the channel.
        let name = first["metadata"]["channelMetadataRenderer"]["title"].as_str().map(String::from);
        let url = format!("https://www.youtube.com/channel/{id}");
        let mut named = |mut v: Video| {
            v.channel = name.clone().or(v.channel);
            v.channel_url = Some(url.clone());
            on(v)
        };
        self.paged(false, "browse", first, limit, collect_videos, |v| &v.id, &mut named)
    }

    /// The playlists listed on a channel's Playlists tab, page by page. A channel without a
    /// Playlists tab is simply empty rather than an error.
    pub fn channel_playlists(&self, channel: &str, limit: usize, on: &mut dyn FnMut(Group)) -> Result<usize, String> {
        let id = self.channel_id(channel)?;
        let first = self.post("browse", json!({ "browseId": id, "params": CHANNEL_PLAYLISTS_PARAMS }))?;
        let (mut has_tab, mut selected) = (false, None);
        walk(&first, &mut |key, v| {
            if key == "tabRenderer" {
                let title = v["title"].as_str().map(String::from).or_else(|| node_text(&v["title"]));
                if title.as_deref() == Some("Playlists") {
                    has_tab = true;
                    if v["selected"].as_bool() == Some(true) {
                        selected = title;
                    }
                }
            }
        });
        if !has_tab {
            return Ok(0);
        }
        if selected.as_deref() != Some("Playlists") {
            return Err(format!("YouTube answered with the {} tab", selected.as_deref().unwrap_or("wrong")));
        }
        self.paged(false, "browse", first, limit, collect_channel_playlists, |g| &g.id, on)
    }

    /// The channel's About tab details. YouTube sends a continuation token under the header's
    /// description panel; the follow-up page carries `aboutChannelViewModel`.
    pub fn channel_about(&self, channel: &str) -> Result<crate::backend::yt::ChannelAbout, String> {
        let id = self.channel_id(channel)?;
        let first = self.post("browse", json!({ "browseId": id, "params": CHANNEL_ABOUT_PARAMS }))?;
        let header = parse_channel_header(&first);
        if let Some(info) = find_about(&first) {
            return Ok(merge_channel_about(header, info));
        }
        let token = about_continuation(&first).ok_or("YouTube returned no channel details")?;
        let more = self.post("browse", json!({ "continuation": token }))?;
        let info = find_about(&more).ok_or_else(|| "YouTube returned no channel details".to_string())?;
        Ok(merge_channel_about(header, info))
    }

    /// The channels the account is subscribed to (YouTube's own list of them), page by page.
    pub fn subscribed_channels(&self, on: &mut dyn FnMut(Group)) -> Result<usize, String> {
        if self.tv {
            let resp = self.account_post("browse", json!({ "browseId": "FEsubscriptions" }))?;
            let mut seen = std::collections::HashSet::new();
            for g in tv_subscribed_channels(&resp) {
                if seen.insert(g.id.clone()) {
                    on(g);
                }
            }
            return Ok(seen.len());
        }
        let first = self.post("browse", json!({ "browseId": "FEchannels" }))?;
        // The page itself is a random slice of the list, cut short (YouTube's "A-Z" order).
        // The sort chip's other order asks for the list afresh and answers with all of it.
        match sort_token(&first) {
            Some(token) => {
                let all = self.post("browse", json!({ "continuation": token }))?;
                self.paged(false, "browse", all, 5000, collect_channels, |g| &g.id, on)
            }
            None => self.paged(false, "browse", first, 5000, collect_channels, |g| &g.id, on),
        }
    }

    /// Follow a list's continuation pages. Stops at `limit`, at the end, at a page that adds
    /// nothing new, at a repeated token, or at the page safety cap; a failed later page keeps
    /// what arrived.
    fn paged<T>(
        &self,
        tv: bool,
        endpoint: &str,
        mut resp: Value,
        limit: usize,
        collect: impl Fn(&Value) -> Vec<T>,
        key: impl Fn(&T) -> &String,
        on: &mut dyn FnMut(T),
    ) -> Result<usize, String> {
        const MAX_PAGES: usize = 1000;
        let mut seen = std::collections::HashSet::new();
        let mut tokens = std::collections::HashSet::new();
        let mut pages = 1;
        loop {
            let before = seen.len();
            for v in collect(&resp) {
                if seen.len() < limit && seen.insert(key(&v).clone()) {
                    on(v);
                }
            }
            if seen.len() >= limit || seen.len() == before {
                break;
            }
            let Some(token) = next_page_token(&resp, &mut tokens, pages, MAX_PAGES) else { break };
            let page = if tv {
                self.account_post(endpoint, json!({ "continuation": token }))
            } else {
                self.post(endpoint, json!({ "continuation": token }))
            };
            match page {
                Ok(next) => {
                    resp = next;
                    pages += 1;
                }
                Err(_) if !seen.is_empty() => break,
                Err(e) => return Err(e),
            }
        }
        Ok(seen.len())
    }

    pub fn subscribe(&self, channel_id: &str, on: bool) -> Result<(), String> {
        let ep = if on { "subscription/subscribe" } else { "subscription/unsubscribe" };
        self.account_post(ep, json!({ "channelIds": [channel_id] })).map(drop)
    }

    pub fn like(&self, video_id: &str, on: bool) -> Result<(), String> {
        let ep = if on { "like/like" } else { "like/removelike" };
        self.account_post(ep, json!({ "target": { "videoId": video_id } })).map(drop)
    }

    pub fn dislike(&self, video_id: &str, on: bool) -> Result<(), String> {
        let ep = if on { "like/dislike" } else { "like/removelike" };
        self.account_post(ep, json!({ "target": { "videoId": video_id } })).map(drop)
    }

    /// The playlists the video can be saved to (only your own, Watch later left out) and which
    /// already hold it: what YouTube's own Save menu shows. Read-only.
    pub fn save_options(&self, video_id: &str) -> Result<Vec<SaveOption>, String> {
        let resp = self.account_post("playlist/get_add_to_playlist", json!({ "videoIds": [video_id], "excludeWatchLater": true }))?;
        let mut out = Vec::new();
        walk(&resp, &mut |key, v| {
            if key == "playlistAddToOptionRenderer" {
                if let (Some(id), Some(title)) = (v["playlistId"].as_str(), renderer_text(&v["title"])) {
                    // "ALL" when the (one) video is in it.
                    out.push(SaveOption { id: id.into(), title, contains: v["containsSelectedVideos"].as_str() == Some("ALL") });
                }
            }
        });
        Ok(out)
    }

    pub fn save_to_playlist(&self, playlist_id: &str, video_id: &str) -> Result<(), String> {
        let body = json!({
            "playlistId": playlist_id,
            "actions": [{ "action": "ACTION_ADD_VIDEO", "addedVideoId": video_id }],
        });
        // YouTube answers 200 either way; the status says whether it really happened.
        let resp = self.account_post("browse/edit_playlist", body)?;
        match resp["status"].as_str() {
            Some("STATUS_SUCCEEDED") => Ok(()),
            _ => Err(format!("YouTube didn't add it ({})", refusal(&resp))),
        }
    }

    /// One `edit_playlist` action on a playlist of yours; `what` names it in the error.
    fn edit_playlist(&self, playlist_id: &str, action: Value, what: &str) -> Result<(), String> {
        let resp = self.account_post("browse/edit_playlist", json!({ "playlistId": playlist_id, "actions": [action] }))?;
        match resp["status"].as_str() {
            Some("STATUS_SUCCEEDED") => Ok(()),
            _ => Err(format!("YouTube didn't {what} ({})", refusal(&resp))),
        }
    }

    /// Rename one of your playlists.
    pub fn rename_playlist(&self, playlist_id: &str, title: &str) -> Result<(), String> {
        self.edit_playlist(playlist_id, json!({ "action": "ACTION_SET_PLAYLIST_NAME", "playlistName": title }), "rename it")
    }

    /// Set a playlist's description (empty clears it).
    pub fn set_playlist_description(&self, playlist_id: &str, text: &str) -> Result<(), String> {
        self.edit_playlist(playlist_id, json!({ "action": "ACTION_SET_PLAYLIST_DESCRIPTION", "playlistDescription": text }), "set the description")
    }

    /// Make a playlist "PUBLIC", "UNLISTED" or "PRIVATE".
    pub fn set_playlist_privacy(&self, playlist_id: &str, privacy: &str) -> Result<(), String> {
        self.edit_playlist(playlist_id, json!({ "action": "ACTION_SET_PLAYLIST_PRIVACY", "playlistPrivacy": privacy }), "change the privacy")
    }

    /// Make a new, private playlist holding `video_ids`; its id.
    pub fn create_playlist(&self, title: &str, video_ids: &[String]) -> Result<String, String> {
        let resp = self.account_post("playlist/create", json!({ "title": title, "privacyStatus": "PRIVATE", "videoIds": video_ids }))?;
        resp["playlistId"].as_str().map(String::from).ok_or_else(|| format!("YouTube didn't create it ({})", refusal(&resp)))
    }

    /// Delete one of your playlists for good.
    pub fn delete_playlist(&self, playlist_id: &str) -> Result<(), String> {
        let resp = self.account_post("playlist/delete", json!({ "playlistId": playlist_id }))?;
        // Delete answers with a command (reload the page, show "Playlist deleted"), not a status.
        if resp["command"].is_object() || resp["status"].as_str() == Some("STATUS_SUCCEEDED") {
            Ok(())
        } else {
            Err(format!("YouTube didn't delete it ({})", refusal(&resp)))
        }
    }

    /// The id of one entry of `playlist_id` holding `video_id` (the first, when it is in there
    /// several times): what removing exactly one copy needs. Follows the playlist's pages.
    fn playlist_entry(&self, playlist_id: &str, video_id: &str) -> Result<Option<String>, String> {
        let mut body = json!({ "browseId": format!("VL{playlist_id}") });
        // Pages hold 100 entries; a playlist is at most 5000 long.
        for _ in 0..60 {
            let resp = self.account_post("browse", body)?;
            let mut found = None;
            let mut next = None;
            walk(&resp, &mut |key, v| match key {
                "playlistVideoRenderer" if found.is_none() && v["videoId"].as_str() == Some(video_id) => {
                    found = v["setVideoId"].as_str().map(String::from);
                }
                "continuationCommand" if next.is_none() => next = v["token"].as_str().map(String::from),
                _ => {}
            });
            if found.is_some() {
                return Ok(found);
            }
            let Some(token) = next else { return Ok(None) };
            body = json!({ "continuation": token });
        }
        Ok(None)
    }

    /// Remove one copy of `video_id` from `playlist_id`. (`ACTION_REMOVE_VIDEO_BY_VIDEO_ID` would
    /// remove every copy of it.)
    pub fn remove_from_playlist(&self, playlist_id: &str, video_id: &str) -> Result<(), String> {
        if self.tv {
            let body = json!({
                "playlistId": playlist_id,
                "actions": [{ "action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID", "removedVideoId": video_id }],
            });
            let resp = self.account_post("browse/edit_playlist", body)?;
            return match resp["status"].as_str() {
                Some("STATUS_SUCCEEDED") => Ok(()),
                _ => Err(format!("YouTube didn't remove it ({})", refusal(&resp))),
            };
        }
        let Some(entry) = self.playlist_entry(playlist_id, video_id)? else {
            return Err("It is not in that playlist (any more)".into());
        };
        let body = json!({
            "playlistId": playlist_id,
            "actions": [{ "action": "ACTION_REMOVE_VIDEO", "setVideoId": entry }],
        });
        let resp = self.account_post("browse/edit_playlist", body)?;
        match resp["status"].as_str() {
            Some("STATUS_SUCCEEDED") => Ok(()),
            _ => Err(format!("YouTube didn't remove it ({})", refusal(&resp))),
        }
    }

    /// Remove every entry of `playlist_id` whose video is in `ids`, reading the playlist once.
    /// How many entries went.
    pub fn remove_videos(&self, playlist_id: &str, ids: &std::collections::HashSet<String>) -> Result<usize, String> {
        if self.tv {
            let all: Vec<String> = ids.iter().cloned().collect();
            for chunk in all.chunks(50) {
                let actions: Vec<_> = chunk.iter().map(|id| json!({ "action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID", "removedVideoId": id })).collect();
                let resp = self.account_post("browse/edit_playlist", json!({ "playlistId": playlist_id, "actions": actions }))?;
                if resp["status"].as_str() != Some("STATUS_SUCCEEDED") {
                    return Err(format!("YouTube didn't remove them ({})", refusal(&resp)));
                }
            }
            return Ok(all.len());
        }
        let mut entries = Vec::new();
        let mut body = json!({ "browseId": format!("VL{playlist_id}") });
        for _ in 0..60 {
            let resp = self.account_post("browse", body)?;
            let mut next = None;
            walk(&resp, &mut |key, v| match key {
                "playlistVideoRenderer" if v["videoId"].as_str().is_some_and(|id| ids.contains(id)) => {
                    entries.extend(v["setVideoId"].as_str().map(String::from));
                }
                "continuationCommand" if next.is_none() => next = v["token"].as_str().map(String::from),
                _ => {}
            });
            let Some(token) = next else { break };
            body = json!({ "continuation": token });
        }
        for chunk in entries.chunks(50) {
            let actions: Vec<_> = chunk.iter().map(|e| json!({ "action": "ACTION_REMOVE_VIDEO", "setVideoId": e })).collect();
            let resp = self.account_post("browse/edit_playlist", json!({ "playlistId": playlist_id, "actions": actions }))?;
            if resp["status"].as_str() != Some("STATUS_SUCCEEDED") {
                return Err(format!("YouTube didn't remove them ({})", refusal(&resp)));
            }
        }
        Ok(entries.len())
    }
}

/// The next continuation token, or None at the end, after a repeated token, or at the page cap.
fn next_page_token(
    page: &Value,
    tokens: &mut std::collections::HashSet<String>,
    pages: usize,
    max_pages: usize,
) -> Option<String> {
    if pages >= max_pages {
        return None;
    }
    let token = continuation_token(page)?;
    tokens.insert(token.clone()).then_some(token)
}

/// A string at `path` inside the JSON, if there.
fn text(v: &Option<Value>, path: &[&str]) -> Option<String> {
    path.iter().try_fold(v.as_ref()?, |v, k| v.get(k))?.as_str().map(String::from)
}

/// Text of a renderer node whose wording is either a SimpleText or runs.
fn renderer_text(v: &Value) -> Option<String> {
    v.get("simpleText").and_then(Value::as_str).map(String::from).or_else(|| v["runs"][0]["text"].as_str().map(String::from))
}

/// Keep complete pages in newest-first order. The continuation skips the entire
/// last page, even when it takes us past the requested number of unique videos.
fn read_history_pages(mut response: Value, limit: usize, mut fetch: impl FnMut(&str) -> Result<Value, String>) -> Result<HistoryPage, String> {
    let mut videos = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut tokens = std::collections::HashSet::new();
    let mut day = String::new();
    loop {
        // Only deduplicate incoming entries. Earlier pages are already in `seen`.
        let mut page = Vec::new();
        collect_history(&response, &mut day, &mut page);
        videos.extend(page.into_iter().filter(|v| seen.insert(v.id.clone())));
        let next = continuation_token(&response).filter(|token| !token.is_empty() && tokens.insert(token.clone()));
        let Some(token) = next.as_deref() else { return Ok(HistoryPage { videos, next: None }) };
        if videos.len() >= limit || tokens.len() >= 200 {
            return Ok(HistoryPage { videos, next });
        }
        response = fetch(token)?;
    }
}

/// The videos of a history page in order, each tagged with its section's actual date. A page
/// continues the previous one's last day when its first section has no header.
fn collect_history(v: &Value, day: &mut String, out: &mut Vec<Video>) {
    match v {
        Value::Object(m) => match m.get("itemSectionRenderer") {
            Some(section) => {
                if let Some(title) = section["header"]["itemSectionHeaderRenderer"].get("title").and_then(renderer_text) {
                    *day = watched_day(&title);
                }
                walk(section, &mut |key, v| match key {
                    "lockupViewModel" => out.extend(history_video(v, day)),
                    "shortsLockupViewModel" => out.extend(history_short(v, day)),
                    "tileRenderer" => out.extend(tile_video(v, day)),
                    _ => {}
                });
            }
            None => {
                if let Some(tile) = m.get("tileRenderer") {
                    out.extend(tile_video(tile, day));
                    return;
                }
                if let Some(lockup) = m.get("lockupViewModel") {
                    out.extend(history_video(lockup, day));
                    return;
                }
                if let Some(short) = m.get("shortsLockupViewModel") {
                    out.extend(history_short(short, day));
                    return;
                }
                if let Some(title) = m.get("itemSectionHeaderRenderer").and_then(|h| h.get("title").and_then(renderer_text)) {
                    *day = watched_day(&title);
                }
                m.values().for_each(|v| collect_history(v, day, out));
            }
        },
        Value::Array(a) => a.iter().for_each(|v| collect_history(v, day, out)),
        _ => {}
    }
}

/// YouTube groups history under "Today", "Yesterday" and weekday names for the last week; older
/// groups are already dates ("Nov 30"). Turn the relative ones into the date they stand for.
pub(crate) fn watched_day(label: &str) -> String {
    let label = label.trim();
    let relative = label.eq_ignore_ascii_case("today") || label.eq_ignore_ascii_case("yesterday") || weekday_index(label).is_some();
    if relative { watched_day_at(label, local_today()) } else { label.to_string() }
}

fn watched_day_at(label: &str, today: (i32, u32, u32)) -> String {
    let label = label.trim();
    let days = days_from_civil(today.0, today.1, today.2);
    if label.eq_ignore_ascii_case("today") {
        return fmt_day(today);
    }
    if label.eq_ignore_ascii_case("yesterday") {
        return fmt_day(civil_from_days(days - 1));
    }
    if let Some(weekday) = weekday_index(label) {
        let today_weekday = (days + 4).rem_euclid(7);
        let mut back = (today_weekday - weekday).rem_euclid(7);
        if back == 0 {
            back = 7;
        }
        return fmt_day(civil_from_days(days - back));
    }
    label.to_string()
}

/// A local history timestamp as a local date and time ("Today, 14:32", "Dec 20, 14:32").
pub(crate) fn watched_at_label(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let (y, m, d, hh, mm) = local_parts(secs as i64);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (ty, tm, td, _, _) = local_parts(now);
    let days = days_from_civil(y, m, d);
    let today = days_from_civil(ty, tm, td);
    let time = format!("{hh:02}:{mm:02}");
    match today - days {
        0 => format!("Today, {time}"),
        1 => format!("Yesterday, {time}"),
        _ if y == ty => format!("{}, {time}", fmt_day((y, m, d))),
        _ => format!("{} {y}, {time}", fmt_day((y, m, d))),
    }
}

#[cfg(unix)]
fn local_parts(secs: i64) -> (i32, u32, u32, u32, u32) {
    unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32)
    }
}

#[cfg(not(unix))]
fn local_parts(secs: i64) -> (i32, u32, u32, u32, u32) {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400) as u32;
    (y, m, d, rem / 3600, (rem % 3600) / 60)
}

/// Sunday = 0, ... Saturday = 6; full names and their three-letter forms.
fn weekday_index(label: &str) -> Option<i64> {
    const DAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
    let lower = label.trim().to_ascii_lowercase();
    DAYS.iter().position(|d| lower == *d || (lower.len() == 3 && d.starts_with(lower.as_str()))).map(|i| i as i64)
}

fn fmt_day((_, month, day): (i32, u32, u32)) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {}", MONTHS[(month - 1) as usize], day)
}

/// Days since 1970-01-01 (Howard Hinnant's civil-from-days algorithm).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((if m <= 2 { y + 1 } else { y }) as i32, m as u32, d as u32)
}

#[cfg(unix)]
fn local_today() -> (i32, u32, u32) {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32)
    }
}

#[cfg(windows)]
fn local_today() -> (i32, u32, u32) {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

#[cfg(not(any(unix, windows)))]
fn local_today() -> (i32, u32, u32) {
    civil_from_days(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400) as i64)
}

fn history_video(v: &Value, day: &str) -> Option<Video> {
    if v["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO" {
        return None;
    }
    let id = v["contentId"].as_str().filter(|id| id.len() == 11)?.to_string();
    let meta = &v["metadata"]["lockupMetadataViewModel"];
    let parts = &meta["metadata"]["contentMetadataViewModel"]["metadataRows"][0]["metadataParts"];
    let (mut channel_id, mut duration) = (None, None);
    let (mut channel, mut views) = (None, None);
    for part in parts.as_array().into_iter().flatten() {
        let Some(text) = part["text"]["content"].as_str() else { continue };
        let lower = text.to_ascii_lowercase();
        if views.is_none() && (lower.ends_with(" views") || lower.ends_with(" view") || lower.ends_with(" watching")) {
            views = parse_views(text);
        } else if channel.is_none() {
            channel = Some(text.to_string());
        }
    }
    walk(meta, &mut |key, v| {
        if key == "browseEndpoint" && channel_id.is_none() {
            channel_id = v["browseId"].as_str().map(String::from);
        }
    });
    let mut live = false;
    walk(v, &mut |key, v| {
        if key == "thumbnailBadgeViewModel" {
            let text = v["text"].as_str().unwrap_or_default();
            live |= text.eq_ignore_ascii_case("live") || v["badgeStyle"].as_str().is_some_and(|s| s.contains("LIVE"));
            if duration.is_none() {
                duration = parse_duration(text);
            }
        }
    });
    Some(Video {
        title: meta["title"]["content"].as_str().unwrap_or(&id).to_string(),
        channel,
        channel_url: channel_id.map(|c| format!("https://www.youtube.com/channel/{c}")),
        duration,
        short: false,
        views,
        watched: Some(day.to_string()).filter(|d| !d.is_empty()),
        live,
        id,
    })
}

/// The videos of a list page, in order, in whichever of YouTube's shapes it uses: the newer
/// `lockupViewModel` (as History has), `videoRenderer` and its grid/compact forms (search,
/// feeds), `playlistVideoRenderer` (playlists), and Shorts.
fn collect_videos(page: &Value) -> Vec<Video> {
    let mut out = Vec::new();
    walk(page, &mut |key, v| match key {
        "lockupViewModel" => out.extend(history_video(v, "")),
        "shortsLockupViewModel" => out.extend(history_short(v, "")),
        "tileRenderer" => out.extend(tile_video(v, "")),
        "videoRenderer" | "gridVideoRenderer" | "compactVideoRenderer" | "playlistVideoRenderer" => out.extend(renderer_video(v)),
        _ => {}
    });
    out
}

/// Append a browse page's videos in order, dropping ids already delivered by an earlier page.
fn collect_browse_page(page: &Value, seen: &mut std::collections::HashSet<String>, out: &mut Vec<Video>) {
    for video in collect_videos(page) {
        if seen.insert(video.id.clone()) {
            out.push(video);
        }
    }
}

/// Pull recommendation feedback tokens out of the menus YouTube attached to each video.
fn collect_recommendation_feedback(page: &Value, out: &mut std::collections::HashMap<String, RecommendationFeedback>) {
    walk(page, &mut |key, node| {
        let id = match key {
            "videoRenderer" | "gridVideoRenderer" | "compactVideoRenderer" | "playlistVideoRenderer" => node["videoId"].as_str(),
            "lockupViewModel" => node["contentId"].as_str(),
            _ => None,
        };
        let Some(id) = id.filter(|id| id.len() == 11) else { return };
        let mut found = RecommendationFeedback::default();
        walk(node, &mut |_, item| {
            let token = item["serviceEndpoint"]["feedbackEndpoint"]["feedbackToken"].as_str()
                .or_else(|| item["navigationEndpoint"]["feedbackEndpoint"]["feedbackToken"].as_str())
                .or_else(|| item["feedbackEndpoint"]["feedbackToken"].as_str());
            let Some(token) = token.filter(|token| !token.is_empty()) else { return };
            let label = node_text(&item["text"]).unwrap_or_default().to_ascii_lowercase();
            if label.contains("not interested") && found.not_interested.is_none() {
                found.not_interested = Some(token.to_string());
            } else if (label.contains("don't recommend") || label.contains("dont recommend") || label.contains("hide channel"))
                && found.block_channel.is_none()
            {
                found.block_channel = Some(token.to_string());
            }
        });
        if found.not_interested.is_none() && found.block_channel.is_none() {
            return;
        }
        match out.get_mut(id) {
            Some(existing) => existing.merge(found),
            None => {
                out.insert(id.to_string(), found);
            }
        }
    });
}

/// A `videoRenderer`-like node; None without an id and a title (or for an unplayable playlist
/// entry, "[Deleted video]").
fn renderer_video(v: &Value) -> Option<Video> {
    let id = v["videoId"].as_str().filter(|id| id.len() == 11)?.to_string();
    if v["isPlayable"] == false {
        return None;
    }
    let title = full_text(&v["title"])?;
    let byline = ["ownerText", "longBylineText", "shortBylineText"].iter().map(|k| &v[*k]).find(|b| b["runs"].is_array());
    let channel = byline.and_then(|b| b["runs"][0]["text"].as_str()).map(String::from);
    let channel_id = byline.and_then(|b| b["runs"][0]["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str());
    let live = v["badges"].as_array().is_some_and(|b| b.iter().any(|b| b["metadataBadgeRenderer"]["style"] == "BADGE_STYLE_TYPE_LIVE_NOW"))
        || v["thumbnailOverlays"].as_array().is_some_and(|o| o.iter().any(|o| o["thumbnailOverlayTimeStatusRenderer"]["style"] == "LIVE"));
    let duration = v.get("lengthText").and_then(renderer_text).and_then(|t| parse_duration(&t)).or_else(|| v["lengthSeconds"].as_str()?.parse().ok());
    let views = v.get("viewCountText").and_then(full_text).or_else(|| v["videoInfo"]["runs"][0]["text"].as_str().map(String::from));
    Some(Video {
        title,
        channel,
        channel_url: channel_id.map(|c| format!("https://www.youtube.com/channel/{c}")),
        duration,
        short: v["navigationEndpoint"]["reelWatchEndpoint"].is_object(),
        views: views.as_deref().and_then(parse_views),
        watched: None,
        live,
        id,
    })
}

/// All of a text node: a SimpleText, or its runs joined.
fn full_text(v: &Value) -> Option<String> {
    if let Some(s) = v["simpleText"].as_str() {
        return Some(s.to_string());
    }
    let text: String = v["runs"].as_array()?.iter().filter_map(|r| r["text"].as_str()).collect();
    (!text.is_empty()).then_some(text)
}

fn history_short(v: &Value, day: &str) -> Option<Video> {
    let id = v["onTap"]["innertubeCommand"]["reelWatchEndpoint"]["videoId"].as_str()?.to_string();
    let meta = &v["overlayMetadata"];
    Some(Video {
        title: meta["primaryText"]["content"].as_str().unwrap_or(&id).to_string(),
        channel: None,
        channel_url: None,
        duration: None,
        short: true,
        views: meta["secondaryText"]["content"].as_str().and_then(parse_views),
        watched: Some(day.to_string()).filter(|d| !d.is_empty()),
        live: false,
        id,
    })
}

/// Text in the newer renderer shapes: a plain string, content, SimpleText, or runs.
fn node_text(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return (!s.is_empty()).then(|| s.to_string());
    }
    if let Some(s) = v.get("content").and_then(node_text) {
        return Some(s);
    }
    full_text(v)
}

fn tile_parts(meta: &Value) -> (Vec<String>, Option<String>) {
    let mut parts = Vec::new();
    let mut channel_id = None;
    for line in meta["lines"].as_array().into_iter().flatten() {
        for item in line.pointer("/lineRenderer/items").and_then(Value::as_array).into_iter().flatten() {
            let r = item.get("lineItemRenderer").unwrap_or(item);
            if channel_id.is_none() {
                let mut id = None;
                walk(r, &mut |key, v| {
                    if key == "browseEndpoint" && id.is_none() {
                        id = v["browseId"].as_str().filter(|x| x.starts_with("UC")).map(String::from);
                    }
                });
                channel_id = id;
            }
            let tx = r.get("text").and_then(node_text).unwrap_or_default();
            let tx = tx.trim().trim_matches('•').trim();
            if !tx.is_empty() {
                parts.push(tx.to_string());
            }
        }
    }
    (parts, channel_id)
}

/// A TV feed/history/playlist tile (`tileRenderer`).
fn tile_video(t: &Value, day: &str) -> Option<Video> {
    let ctype = t["contentType"].as_str().unwrap_or("");
    if !ctype.is_empty() && ctype != "TILE_CONTENT_TYPE_VIDEO" {
        return None;
    }
    // Sponsored tiles use a 16-character ad content id; the playable video id is in the
    // tile's click command instead.
    let id = t["contentId"].as_str().filter(|id| id.len() == 11).map(String::from).or_else(|| {
        let mut found = None;
        walk(&t["onSelectCommand"], &mut |key, v| {
            if found.is_none() && key == "watchEndpoint" {
                found = v["videoId"].as_str().filter(|id| id.len() == 11).map(String::from);
            }
        });
        found
    })?;
    let meta = t.pointer("/metadata/tileMetadataRenderer")?;
    let title = meta.get("title").and_then(node_text).unwrap_or_else(|| id.clone());
    let (parts, mut channel_id) = tile_parts(meta);
    if channel_id.is_none() {
        walk(t, &mut |key, v| {
            if key == "browseEndpoint" && channel_id.is_none() {
                channel_id = v["browseId"].as_str().filter(|x| x.starts_with("UC")).map(String::from);
            }
        });
    }
    // TV history lists Shorts as ordinary video tiles whose click opens the Shorts player.
    let short = t["onSelectCommand"].get("reelWatchEndpoint").is_some();
    let mut live = false;
    let mut duration = None;
    walk(t, &mut |key, v| {
        if key == "thumbnailOverlayTimeStatusRenderer" {
            let tx = v.get("text").and_then(node_text).unwrap_or_default();
            live |= v["style"].as_str() == Some("LIVE") || tx.eq_ignore_ascii_case("live");
            if duration.is_none() {
                duration = parse_duration(&tx);
            }
        }
    });
    let published = parts.iter().find(|p| {
        let p = p.to_ascii_lowercase();
        p.contains("ago") || p.contains("streamed")
    });
    let views = parts
        .iter()
        .find(|p| {
            let p = p.to_ascii_lowercase();
            p.contains("view") || p.contains("watching")
        })
        .or_else(|| parts.iter().find(|p| Some(*p) != published && p.chars().next().is_some_and(|c| c.is_ascii_digit())));
    let channel = parts.iter().find(|p| Some(*p) != views && Some(*p) != published).cloned();
    Some(Video {
        id,
        title,
        channel,
        channel_url: channel_id.map(|c| format!("https://www.youtube.com/channel/{c}")),
        duration,
        short,
        views: views.and_then(|v| parse_views(v)),
        watched: Some(day.to_string()).filter(|d| !d.is_empty()),
        live,
    })
}

/// A TV playlist tile (`FEplaylist_aggregation`).
fn tv_playlist_group(t: &Value) -> Option<Group> {
    if t["contentType"].as_str() != Some("TILE_CONTENT_TYPE_PLAYLIST") {
        return None;
    }
    let id = t["contentId"].as_str()?;
    let meta = t.pointer("/metadata/tileMetadataRenderer");
    let title = meta.and_then(|m| m.get("title")).and_then(node_text).unwrap_or_else(|| id.to_string());
    let parts = meta.map(|m| tile_parts(m).0).unwrap_or_default();
    let privacy = parts.iter().find(|p| matches!(p.as_str(), "Private" | "Public" | "Unlisted")).cloned();
    let thumb = t
        .pointer("/header/tileHeaderRenderer/thumbnail/thumbnails")
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|x| x.get("url"))
        .and_then(Value::as_str)
        .map(|u| if u.starts_with("//") { format!("https:{u}") } else { u.to_string() });
    Some(Group { id: id.into(), title, url: format!("https://www.youtube.com/playlist?list={id}"), thumb, subscribers: None, privacy })
}

/// The channel tabs of the TV subscriptions page (`FEsubscriptions`).
fn tv_subscribed_channels(page: &Value) -> Vec<Group> {
    let mut out = Vec::new();
    walk(page, &mut |key, t| {
        if key != "tabRenderer" {
            return;
        }
        let mut ep = None;
        walk(t, &mut |key, v| {
            if key == "browseEndpoint" && ep.is_none() {
                ep = Some(v.clone());
            }
        });
        let Some(ep) = ep else { return };
        let id = ep
            .get("browseId")
            .and_then(Value::as_str)
            .filter(|b| b.starts_with("UC"))
            .map(String::from)
            .or_else(|| ep.get("params").and_then(Value::as_str).and_then(channel_id_from_params));
        let Some(id) = id else { return };
        if out.iter().any(|g: &Group| g.id == id) {
            return;
        }
        let title = t.get("title").and_then(node_text).unwrap_or_default();
        let thumb = t
            .pointer("/thumbnail/thumbnails")
            .and_then(Value::as_array)
            .and_then(|a| a.last())
            .and_then(|x| x.get("url"))
            .and_then(Value::as_str)
            .map(|u| if u.starts_with("//") { format!("https:{u}") } else { u.to_string() });
        out.push(Group { id: id.clone(), title, url: format!("https://www.youtube.com/channel/{id}/videos"), thumb, subscribers: None, privacy: None });
    });
    out
}

/// Pulls a "UC…" channel id out of the base64 protobuf browse params TV uses in its tabs.
fn channel_id_from_params(params: &str) -> Option<String> {
    let p = params.replace("%3D", "=").replace("%3d", "=");
    let bytes = decode_base64(p.trim_end_matches('='))?;
    let s = String::from_utf8_lossy(&bytes);
    let i = s.find("UC")?;
    let id: String = s[i..].chars().take(24).collect();
    (id.len() == 24 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(id)
}

fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// "38:32" or "1:24:57" in seconds; None for "LIVE" and the like.
fn parse_duration(s: &str) -> Option<f64> {
    s.trim().split(':').try_fold(0u64, |acc, p| Some(acc * 60 + p.parse::<u64>().ok()?)).map(|n| n as f64)
}

/// "17K views", "1.2M views", "218 views", "1,234 watching" as a number.
fn parse_views(s: &str) -> Option<u64> {
    let s = s.trim();
    parse_count(["views", "view", "watching", "subscribers", "subscriber"].iter().find_map(|w| s.strip_suffix(w))?)
}

/// "1,234", "1.2K", "3M" as a number.
fn parse_count(n: &str) -> Option<u64> {
    let n = n.trim();
    let (num, mult) = match n.chars().last()? {
        'K' | 'k' => (&n[..n.len() - 1], 1e3),
        'M' | 'm' => (&n[..n.len() - 1], 1e6),
        'B' | 'b' => (&n[..n.len() - 1], 1e9),
        _ => (n, 1.),
    };
    num.replace(',', "").parse::<f64>().ok().map(|x| (x * mult) as u64)
}

/// A tab of a channel's page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChannelTab {
    Videos,
    Shorts,
    Live,
}

impl ChannelTab {
    /// The browse parameters that open the tab, as the page's own tab links carry them.
    fn params(self) -> &'static str {
        match self {
            ChannelTab::Videos => "EgZ2aWRlb3PyBgQKAjoA",
            ChannelTab::Shorts => "EgZzaG9ydHPyBgUKA5oBAA%3D%3D",
            ChannelTab::Live => "EgdzdHJlYW1z8gYECgJ6AA%3D%3D",
        }
    }

    /// Its title on the page (requests ask for English).
    fn title(self) -> &'static str {
        match self {
            ChannelTab::Videos => "Videos",
            ChannelTab::Shorts => "Shorts",
            ChannelTab::Live => "Live",
        }
    }
}

fn absolute_url(url: &str) -> String {
    if url.starts_with("//") { format!("https:{url}") } else { url.to_string() }
}

fn parse_optional_count(text: Option<&str>) -> Option<u64> {
    let text = text?.trim();
    if text.is_empty() { None } else { parse_count(text) }
}

fn comment_likes(toolbar: &Value, liked: bool) -> Option<u64> {
    let pick = |key: &str| toolbar[key].as_str().map(str::trim).filter(|s| !s.is_empty()).and_then(parse_count);
    let count = if liked {
        pick("likeCountLiked").or_else(|| pick("likeCountNotliked"))
    } else {
        pick("likeCountNotliked").or_else(|| pick("likeCountLiked"))
    };
    let empty = |key: &str| toolbar.get(key).is_none_or(|v| v.as_str().is_some_and(|s| s.trim().is_empty()));
    let present = toolbar.get("likeCountLiked").is_some() || toolbar.get("likeCountNotliked").is_some();
    if count.is_none() && present && empty("likeCountLiked") && empty("likeCountNotliked") { Some(0) } else { count }
}

#[derive(Default)]
struct CommentPayloads {
    entities: std::collections::HashMap<String, Value>,
    toolbar_states: std::collections::HashMap<String, Value>,
    toolbar_surfaces: std::collections::HashMap<String, Value>,
}

fn collect_comment_payloads(page: &Value) -> CommentPayloads {
    let mut out = CommentPayloads::default();
    // Current pages put the key on the mutation (`entityKey`); older fixtures put it
    // inside the payload, so accept both without overwriting the first match.
    if let Some(mutations) = page.pointer("/frameworkUpdates/entityBatchUpdate/mutations").and_then(Value::as_array) {
        for mutation in mutations {
            let entity = mutation.get("entityKey").and_then(Value::as_str);
            let insert = |map: &mut std::collections::HashMap<String, Value>, payload: &Value| {
                if let Some(key) = payload["key"].as_str().or(entity) {
                    map.entry(key.to_string()).or_insert_with(|| payload.clone());
                }
            };
            if let Some(v) = mutation.pointer("/payload/commentEntityPayload") {
                insert(&mut out.entities, v);
            } else if let Some(v) = mutation.pointer("/payload/engagementToolbarStateEntityPayload") {
                insert(&mut out.toolbar_states, v);
            } else if let Some(v) = mutation.pointer("/payload/engagementToolbarSurfaceEntityPayload") {
                insert(&mut out.toolbar_surfaces, v);
            }
        }
    }
    walk(page, &mut |key, v| match key {
        "commentEntityPayload" => {
            if let Some(k) = v["key"].as_str().or_else(|| v["properties"]["commentId"].as_str()) {
                out.entities.entry(k.to_string()).or_insert_with(|| v.clone());
            }
        }
        "engagementToolbarStateEntityPayload" => {
            if let Some(k) = v["key"].as_str() {
                out.toolbar_states.entry(k.to_string()).or_insert_with(|| v.clone());
            }
        }
        "engagementToolbarSurfaceEntityPayload" => {
            if let Some(k) = v["key"].as_str() {
                out.toolbar_surfaces.entry(k.to_string()).or_insert_with(|| v.clone());
            }
        }
        _ => {}
    });
    out
}

fn find_json_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|value| find_json_key(value, key))),
        Value::Array(items) => items.iter().find_map(|value| find_json_key(value, key)),
        _ => None,
    }
}

fn comment_action_tokens(node: Option<&Value>) -> Vec<String> {
    let Some(node) = node else { return Vec::new() };
    let Some(endpoint) = find_json_key(node, "performCommentActionEndpoint") else { return Vec::new() };
    if let Some(actions) = endpoint.get("actions").and_then(Value::as_array) {
        return actions.iter().filter_map(Value::as_str).map(str::to_string).collect();
    }
    endpoint.get("action").and_then(Value::as_str).map(str::to_string).into_iter().collect()
}

fn reply_params_for(node: Option<&Value>) -> Option<(String, bool)> {
    let node = node?;
    find_json_key(node, "createCommentReplyEndpoint")
        .and_then(|e| e.get("createReplyParams"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| (s.to_string(), false))
        .or_else(|| {
            find_json_key(node, "createCommentEndpoint")
                .and_then(|e| e.get("createCommentParams"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| (s.to_string(), true))
        })
}

fn create_comment_params_for(node: &Value) -> Option<String> {
    find_json_key(node, "createCommentEndpoint")
        .and_then(|e| e.get("createCommentParams"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

fn surface_comment_actions(vm: &Value, payloads: &CommentPayloads, toolbar: &Value) -> CommentActions {
    let surface = vm.get("toolbarSurfaceKey").and_then(Value::as_str).and_then(|key| payloads.toolbar_surfaces.get(key));
    let reply = surface.and_then(|s| s.get("replyCommand")).and_then(|command| reply_params_for(Some(command)));
    CommentActions {
        like: comment_action_tokens(surface.and_then(|s| s.get("likeCommand"))),
        unlike: comment_action_tokens(surface.and_then(|s| s.get("unlikeCommand"))),
        dislike: comment_action_tokens(surface.and_then(|s| s.get("dislikeCommand"))),
        undislike: comment_action_tokens(surface.and_then(|s| s.get("undislikeCommand"))),
        reply: reply.as_ref().map(|(params, _)| params.clone()),
        reply_uses_create_comment: reply.as_ref().is_some_and(|(_, uses_comment)| *uses_comment),
        likes_if_liked: toolbar["likeCountLiked"].as_str().and_then(|s| parse_optional_count(Some(s))),
        likes_if_unliked: toolbar["likeCountNotliked"].as_str().and_then(|s| parse_optional_count(Some(s))),
    }
}

fn legacy_comment_actions(r: &Value) -> CommentActions {
    let Some(buttons) = find_json_key(r, "commentActionButtonsRenderer") else { return CommentActions::default() };
    let toggle = |key: &str| {
        let Some(button) = buttons.get(key).and_then(|b| b.get("toggleButtonRenderer").or_else(|| b.get("buttonRenderer"))) else {
            return (Vec::new(), Vec::new());
        };
        (
            comment_action_tokens(button.get("defaultServiceEndpoint")),
            comment_action_tokens(button.get("toggledServiceEndpoint")),
        )
    };
    let (like, unlike) = toggle("likeButton");
    let (dislike, undislike) = toggle("dislikeButton");
    let reply = buttons.get("replyButton").and_then(|button| reply_params_for(Some(button)));
    CommentActions {
        like,
        unlike,
        dislike,
        undislike,
        reply: reply.as_ref().map(|(params, _)| params.clone()),
        reply_uses_create_comment: reply.as_ref().is_some_and(|(_, uses_comment)| *uses_comment),
        ..Default::default()
    }
}

fn payload_comment(p: &Value, state: Option<&Value>, pinned: bool) -> Option<Comment> {
    let props = &p["properties"];
    let id = props["commentId"].as_str()?.to_string();
    let author = &p["author"];
    let toolbar = &p["toolbar"];
    let like_state = state.and_then(|s| s["likeState"].as_str());
    let liked = like_state == Some("TOOLBAR_LIKE_STATE_LIKED");
    let disliked = like_state == Some("TOOLBAR_LIKE_STATE_DISLIKED");
    let creator_heart = state.and_then(|s| s["heartState"].as_str()) == Some("TOOLBAR_HEART_STATE_HEARTED");
    let text = props["content"]["content"].as_str().map(String::from)
        .or_else(|| node_text(&props["content"]))
        .unwrap_or_default();
    Some(Comment {
        id,
        author: author["displayName"].as_str().unwrap_or("").to_string(),
        text,
        likes: comment_likes(toolbar, liked),
        age: props["publishedTime"].as_str().unwrap_or("").to_string(),
        pinned: pinned || !props["pinnedText"].is_null(),
        author_id: author["channelId"].as_str().filter(|s| !s.is_empty()).map(String::from),
        author_avatar: author["avatarThumbnailUrl"].as_str().filter(|s| !s.is_empty()).map(absolute_url),
        verified: author["isVerified"].as_bool().unwrap_or(false),
        creator: author["isCreator"].as_bool().unwrap_or(false),
        creator_heart,
        liked,
        disliked,
        reply_count: parse_optional_count(toolbar["replyCount"].as_str()),
        replies: Vec::new(),
        reply_token: None,
        actions: CommentActions::default(),
    })
}

fn legacy_comment(r: &Value) -> Option<Comment> {
    let id = r["commentId"].as_str()?.to_string();
    let likes = node_text(&r["voteCount"]).and_then(|n| parse_count(&n))
        .or_else(|| r["voteCount"].as_u64());
    let vote = r["voteStatus"].as_str();
    Some(Comment {
        id,
        author: full_text(&r["authorText"]).unwrap_or_default(),
        text: full_text(&r["contentText"]).unwrap_or_default(),
        likes,
        age: full_text(&r["publishedTimeText"]).unwrap_or_default(),
        pinned: !r["pinnedCommentBadge"].is_null(),
        author_id: r["authorEndpoint"]["browseEndpoint"]["browseId"].as_str().filter(|s| !s.is_empty()).map(String::from),
        author_avatar: r["authorThumbnail"]["thumbnails"].as_array().and_then(|t| t.last())
            .and_then(|t| t["url"].as_str()).map(absolute_url),
        verified: false,
        creator: r["authorIsChannelOwner"].as_bool().unwrap_or(false),
        creator_heart: r["isHearted"].as_bool().unwrap_or(false),
        liked: r["isLiked"].as_bool().unwrap_or(false) || vote == Some("LIKE"),
        disliked: r["isDisliked"].as_bool().unwrap_or(false) || vote == Some("DISLIKE"),
        reply_count: r["replyCount"].as_u64().or_else(|| parse_optional_count(full_text(&r["replyCount"]).as_deref())),
        replies: Vec::new(),
        reply_token: None,
        actions: legacy_comment_actions(r),
    })
}

fn comment_from_item(item: &Value, payloads: &CommentPayloads, pinned: bool) -> Option<Comment> {
    if let Some(r) = item.get("comment").and_then(|c| c.get("commentRenderer")) {
        return legacy_comment(r);
    }
    if let Some(r) = item.get("commentRenderer") {
        return legacy_comment(r);
    }
    let view = item.get("commentViewModel")
        .or_else(|| item.get("comment").and_then(|comment| comment.get("commentViewModel")))?;
    let view = view.get("commentViewModel").unwrap_or(view);
    let key = view["commentKey"].as_str()?;
    let p = payloads.entities.get(key)?;
    let state = view["toolbarStateKey"].as_str().and_then(|k| payloads.toolbar_states.get(k));
    let mut comment = payload_comment(p, state, pinned || !view["pinnedText"].is_null())?;
    comment.actions = surface_comment_actions(view, payloads, &p["toolbar"]);
    Some(comment)
}

fn continuation_command_token(v: &Value) -> Option<String> {
    let mut token = None;
    walk(v, &mut |key, value| {
        if key == "continuationCommand" && token.is_none() {
            token = value["token"].as_str().filter(|t| !t.is_empty()).map(String::from);
        }
    });
    token
}

fn continuation_of_item(item: &Value) -> Option<String> {
    item.get("continuationItemRenderer").and_then(continuation_command_token)
}

fn replies_renderer(thread: &Value) -> Option<&Value> {
    thread.get("replies").and_then(|r| r.get("commentRepliesRenderer"))
        .or_else(|| thread.get("commentRepliesRenderer"))
}

fn comment_replies_from_renderer(cr: &Value, payloads: &CommentPayloads) -> (Vec<Comment>, Option<String>) {
    let mut replies = Vec::new();
    let mut next = None;
    for item in cr["contents"].as_array().into_iter().flatten() {
        if let Some(c) = comment_from_item(item, payloads, false) {
            if !replies.iter().any(|old: &Comment| old.id == c.id) {
                replies.push(c);
            }
        }
        if next.is_none() {
            next = continuation_of_item(item);
        }
    }
    (replies, next)
}

fn comment_from_thread(thread: &Value, payloads: &CommentPayloads) -> Option<Comment> {
    let mut comment = comment_from_item(thread, payloads, false)?;
    if let Some(cr) = replies_renderer(thread) {
        let (replies, next) = comment_replies_from_renderer(cr, payloads);
        comment.replies = replies;
        if comment.reply_token.is_none() {
            comment.reply_token = next;
        }
        if comment.reply_count.is_none() {
            comment.reply_count = parse_optional_count(full_text(&cr["viewReplies"]["buttonRenderer"]["text"]).as_deref());
        }
    }
    Some(comment)
}

fn comment_page_items(page: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    for list in ["onResponseReceivedEndpoints", "onResponseReceivedActions"] {
        if let Some(endpoints) = page[list].as_array() {
            for ep in endpoints {
                for key in ["reloadContinuationItemsCommand", "appendContinuationItemsAction"] {
                    if let Some(items) = ep.get(key).and_then(|c| c.get("continuationItems")).and_then(Value::as_array) {
                        out.extend(items.iter());
                    }
                }
            }
        }
    }
    out
}

/// A first comments page with neither comments nor header/continuation data is a shape we
/// didn't recognize, so `yt::comments` can still try the next account or yt-dlp. A real
/// empty comments tab (header with create params, count or sorts) stays an empty page.
fn comment_page_is_unrecognized_empty(page: &CommentPage) -> bool {
    page.comments.is_empty() && page.next.is_none() && page.total.is_none()
        && page.sorts.is_empty() && page.create_params.is_none()
}

fn comment_header(page: &Value) -> (Option<String>, Vec<CommentSort>, Option<String>) {
    let mut total = None;
    let mut sorts = Vec::new();
    let mut create_params = None;
    walk(page, &mut |key, v| {
        if key != "commentsHeaderRenderer" {
            return;
        }
        if total.is_none() {
            total = node_text(&v["countText"]).filter(|s| s.chars().any(|c| c.is_ascii_digit()))
                .or_else(|| node_text(&v["commentsCount"]).filter(|s| s.chars().any(|c| c.is_ascii_digit())).map(|s| format!("{s} Comments")));
        }
        if create_params.is_none() {
            create_params = create_comment_params_for(v);
        }
        if sorts.is_empty() {
            for item in v["sortMenu"]["sortFilterSubMenuRenderer"]["subMenuItems"].as_array().into_iter().flatten() {
                let (Some(label), Some(token)) = (item["title"].as_str(), item["serviceEndpoint"]["continuationCommand"]["token"].as_str()) else { continue };
                if !token.is_empty() {
                    sorts.push(CommentSort { label: label.to_string(), token: token.to_string(), selected: item["selected"].as_bool().unwrap_or(false) });
                }
            }
        }
    });
    (total, sorts, create_params)
}

fn parse_comment_page(page: &Value) -> CommentPage {
    let payloads = collect_comment_payloads(page);
    let mut comments = Vec::new();
    let mut next = None;
    let items = comment_page_items(page);
    for item in &items {
        if let Some(thread) = item.get("commentThreadRenderer") {
            if let Some(comment) = comment_from_thread(thread, &payloads) {
                if !comments.iter().any(|old: &Comment| old.id == comment.id) {
                    comments.push(comment);
                }
            }
        } else if let Some(comment) = comment_from_item(item, &payloads, false) {
            if !comments.iter().any(|old: &Comment| old.id == comment.id) {
                comments.push(comment);
            }
        } else if next.is_none() {
            next = continuation_of_item(item);
        }
    }
    if comments.is_empty() {
        walk(page, &mut |key, thread| {
            if key == "commentThreadRenderer" {
                if let Some(comment) = comment_from_thread(thread, &payloads) {
                    if !comments.iter().any(|old: &Comment| old.id == comment.id) {
                        comments.push(comment);
                    }
                }
            }
        });
    }
    let (total, sorts, create_params) = comment_header(page);
    CommentPage { comments, next, total, sorts, create_params }
}

fn parse_comment_replies_page(page: &Value) -> CommentRepliesPage {
    let payloads = collect_comment_payloads(page);
    let mut replies = Vec::new();
    let mut next = None;
    for item in comment_page_items(page) {
        if let Some(reply) = comment_from_item(item, &payloads, false) {
            if !replies.iter().any(|old: &Comment| old.id == reply.id) {
                replies.push(reply);
            }
        } else if next.is_none() {
            next = continuation_of_item(item);
        }
    }
    CommentRepliesPage { replies, next }
}

/// The channels listed on a page (`channelRenderer`s, as on the subscriptions page, and the
/// `gridChannelRenderer`s of its other layouts).
fn channel_group(c: &Value) -> Option<Group> {
    let id = c["channelId"].as_str().filter(|id| id.starts_with("UC"))?;
    let title = full_text(&c["title"]).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())?;
    let thumb = c["thumbnail"]["thumbnails"].as_array().and_then(|t| t.last()).and_then(|t| t["url"].as_str()).map(|u| match u.starts_with("//") {
        true => format!("https:{u}"),
        false => u.to_string(),
    });
    // Since handles, the subscriber count sits where the video count was (and the handle
    // where the subscriber count was): take whichever says "subscribers".
    let subscribers = [&c["subscriberCountText"], &c["videoCountText"]].into_iter().filter_map(full_text).find_map(|t| parse_views(&t));
    Some(Group { id: id.to_string(), title, url: format!("https://www.youtube.com/channel/{id}/videos"), thumb, subscribers, privacy: None })
}

fn collect_channels(page: &Value) -> Vec<Group> {
    let mut out = Vec::new();
    walk(page, &mut |key, c| {
        if matches!(key, "channelRenderer" | "gridChannelRenderer") {
            if let Some(group) = channel_group(c) {
                out.push(group);
            }
        }
    });
    out
}

fn search_playlist_renderer(p: &Value) -> Option<Group> {
    let id = p["playlistId"].as_str()?;
    let title = full_text(&p["title"])?;
    let thumb = p["thumbnailRenderer"]["playlistVideoThumbnailRenderer"]["thumbnail"]["thumbnails"]
        .as_array()
        .or_else(|| p["thumbnailRenderer"]["playlistCustomThumbnailRenderer"]["thumbnail"]["thumbnails"].as_array())
        .or_else(|| p["thumbnails"].as_array())
        .and_then(|t| t.last())
        .and_then(|t| {
            let url = t["url"].as_str()?;
            Some(if url.starts_with("//") { format!("https:{url}") } else { url.to_string() })
        });
    Some(Group { id: id.to_string(), title, url: format!("https://www.youtube.com/playlist?list={id}"), thumb, subscribers: None, privacy: None })
}

fn search_playlist_lockup(v: &Value) -> Option<Group> {
    if !matches!(v["contentType"].as_str(), Some("LOCKUP_CONTENT_TYPE_PLAYLIST" | "LOCKUP_CONTENT_TYPE_COURSE")) {
        return None;
    }
    let id = v["contentId"].as_str()?;
    let title = v["metadata"]["lockupMetadataViewModel"]["title"]["content"].as_str()?.to_string();
    let thumb = v["contentImage"]["collectionThumbnailViewModel"]["primaryThumbnail"]["thumbnailViewModel"]["image"]["sources"]
        .as_array()
        .and_then(|s| s.first())
        .and_then(|s| s["url"].as_str())
        .map(String::from);
    Some(Group { id: id.to_string(), title, url: format!("https://www.youtube.com/playlist?list={id}"), thumb, subscribers: None, privacy: None })
}

/// Playlists on a channel's Playlists tab: newer lockup cards plus older renderers.
fn collect_channel_playlists(page: &Value) -> Vec<Group> {
    let mut out = Vec::new();
    walk(page, &mut |key, v| match key {
        "lockupViewModel" => {
            if let Some(group) = channel_playlist_lockup(v) {
                out.push(group);
            }
        }
        "playlistRenderer" | "gridPlaylistRenderer" => {
            if let Some(group) = search_playlist_renderer(v) {
                out.push(group);
            }
        }
        _ => {}
    });
    out
}

fn channel_playlist_lockup(v: &Value) -> Option<Group> {
    if !matches!(
        v["contentType"].as_str(),
        Some("LOCKUP_CONTENT_TYPE_PLAYLIST" | "LOCKUP_CONTENT_TYPE_SHOW" | "LOCKUP_CONTENT_TYPE_COURSE")
    ) {
        return None;
    }
    let id = v["contentId"].as_str().filter(|id| !id.is_empty())?;
    let title = node_text(&v["metadata"]["lockupMetadataViewModel"]["title"]).unwrap_or_else(|| id.to_string());
    let thumb = v["contentImage"]["collectionThumbnailViewModel"]["primaryThumbnail"]["thumbnailViewModel"]["image"]["sources"]
        .as_array()
        .and_then(|s| s.first())
        .and_then(|s| s["url"].as_str())
        .map(|u| if u.starts_with("//") { format!("https:{u}") } else { u.to_string() });
    Some(Group { id: id.to_string(), title, url: format!("https://www.youtube.com/playlist?list={id}"), thumb, subscribers: None, privacy: None })
}

/// The continuation token in the channel header's description panel, fetched to fill About.
fn about_continuation(page: &Value) -> Option<String> {
    let panel = &page["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"]["description"]["descriptionPreviewViewModel"]
        ["rendererContext"]["commandContext"]["onTap"]["innertubeCommand"]["showEngagementPanelEndpoint"];
    let mut token = None;
    walk(panel, &mut |key, v| {
        if key == "continuationCommand" && token.is_none() {
            token = v["token"].as_str().map(String::from);
        }
    });
    token
}

fn find_about(page: &Value) -> Option<ChannelAbout> {
    let mut found = None;
    walk(page, &mut |key, v| {
        if key == "aboutChannelViewModel" && found.is_none() {
            found = Some(parse_channel_about(v));
        }
    });
    found
}

/// The identity shown in the channel page's header (not part of the About continuation).
fn parse_channel_header(page: &Value) -> ChannelAbout {
    let vm = &page["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"];
    if vm.is_null() {
        return ChannelAbout::default();
    }
    let avatar = image_source(
        &vm["image"]["decoratedAvatarViewModel"]["avatar"]["avatarViewModel"]["image"]["sources"],
        120,
    );
    let banner = image_source(
        &vm["banner"]["imageBannerViewModel"]["image"]["sources"],
        800,
    );
    let (mut handle, mut subscribers, mut videos) = (None, None, None);
    for row in vm["metadata"]["contentMetadataViewModel"]["metadataRows"].as_array().into_iter().flatten() {
        for part in row["metadataParts"].as_array().into_iter().flatten() {
            let Some(text) = part["text"]["content"].as_str() else { continue };
            if handle.is_none() && text.starts_with('@') {
                handle = Some(text.to_string());
            } else if subscribers.is_none() && text.ends_with("subscribers") {
                subscribers = metric_count(Some(text));
            } else if videos.is_none() && text.ends_with("videos") {
                videos = metric_count(Some(text));
            }
        }
    }
    ChannelAbout {
        avatar,
        banner,
        handle,
        subscribers,
        videos,
        ..ChannelAbout::default()
    }
}

/// The About continuation carries the full bio and exact counts; the header supplies identity
/// when the continuation leaves those fields out.
fn merge_channel_about(header: ChannelAbout, mut about: ChannelAbout) -> ChannelAbout {
    if about.avatar.is_none() {
        about.avatar = header.avatar;
    }
    if about.banner.is_none() {
        about.banner = header.banner;
    }
    if about.handle.is_none() {
        about.handle = header.handle;
    }
    if about.description.is_empty() {
        about.description = header.description;
    }
    about.subscribers = about.subscribers.or(header.subscribers);
    about.videos = about.videos.or(header.videos);
    about.views = about.views.or(header.views);
    about.joined = about.joined.or(header.joined);
    about
}

/// The smallest header image source wide enough for its slot (or the largest available).
fn image_source(sources: &Value, min_width: u64) -> Option<String> {
    let list = sources.as_array()?;
    let url = |s: &Value| s["url"].as_str().filter(|u| !u.is_empty()).map(String::from);
    list.iter()
        .find(|s| s["width"].as_u64().is_some_and(|w| w >= min_width))
        .and_then(url)
        .or_else(|| list.iter().rev().find_map(url))
}

fn parse_channel_about(v: &Value) -> ChannelAbout {
    let joined = node_text(&v["joinedDateText"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| s.strip_prefix("Joined ").unwrap_or(&s).to_string());
    let links = v["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|link| {
            let vm = link.get("channelExternalLinkViewModel").unwrap_or(link);
            let title = node_text(&vm["title"]).unwrap_or_default();
            let label = node_text(&vm["link"]["content"]).unwrap_or_default();
            let raw = vm["link"]["commandRuns"].as_array().and_then(|runs| {
                runs.iter().find_map(|run| {
                    let command = &run["onTap"]["innertubeCommand"];
                    command["urlEndpoint"]["url"]
                        .as_str()
                        .or_else(|| command["commandMetadata"]["webCommandMetadata"]["url"].as_str())
                })
            }).or_else(|| vm["link"]["urlEndpoint"]["url"].as_str())?;
            let url = external_link_url(raw);
            if url.is_empty() {
                return None;
            }
            let title = if title.is_empty() {
                if label.is_empty() { url.clone() } else { label.clone() }
            } else {
                title
            };
            Some(ChannelLink { title, url, label })
        })
        .collect();
    ChannelAbout {
        description: v["description"].as_str().unwrap_or_default().to_string(),
        links,
        subscribers: metric_count(v["subscriberCountText"].as_str()),
        videos: metric_count(v["videoCountText"].as_str()),
        views: v["viewCountText"].as_str().and_then(parse_views),
        joined,
        ..ChannelAbout::default()
    }
}

/// "4.36M subscribers", "881 videos" or "848,827,723 views" as a number.
fn metric_count(text: Option<&str>) -> Option<u64> {
    let text = text?.trim();
    for suffix in [" subscribers", " subscriber", " videos", " video", " views", " view"] {
        if let Some(rest) = text.strip_suffix(suffix) {
            return parse_count(rest);
        }
    }
    None
}

/// Unwrap YouTube's `/redirect?q=…` link wrapper to the address the link actually opens.
fn external_link_url(raw: &str) -> String {
    let Ok(url) = url::Url::parse(raw) else { return raw.to_string() };
    if matches!(url.host_str(), Some("youtube.com" | "www.youtube.com" | "m.youtube.com")) && url.path() == "/redirect" {
        if let Some(target) = url.query_pairs().find_map(|(k, v)| (k == "q").then(|| v.into_owned())) {
            return target;
        }
    }
    raw.to_string()
}

fn collect_search_mixed(page: &Value, limit: usize) -> SearchBundle {
    let mut out = SearchBundle::default();
    let mut seen_channels = std::collections::HashSet::new();
    let mut seen_videos = std::collections::HashSet::new();
    let mut seen_playlists = std::collections::HashSet::new();
    walk(page, &mut |key, v| match key {
        "videoRenderer" | "gridVideoRenderer" | "compactVideoRenderer" => {
            if let Some(video) = renderer_video(v)
                && out.videos.len() < limit
                && seen_videos.insert(video.id.clone())
            {
                out.videos.push(video);
            }
        }
        "channelRenderer" | "gridChannelRenderer" => {
            if let Some(group) = channel_group(v)
                && out.channels.len() < limit
                && seen_channels.insert(group.id.clone())
            {
                out.channels.push(group);
            }
        }
        "playlistRenderer" => {
            if let Some(group) = search_playlist_renderer(v)
                && out.playlists.len() < limit
                && seen_playlists.insert(group.id.clone())
            {
                out.playlists.push(group);
            }
        }
        "lockupViewModel" => {
            if let Some(video) = history_video(v, "")
                && out.videos.len() < limit
                && seen_videos.insert(video.id.clone())
            {
                out.videos.push(video);
            }
            if let Some(group) = search_playlist_lockup(v)
                && out.playlists.len() < limit
                && seen_playlists.insert(group.id.clone())
            {
                out.playlists.push(group);
            }
        }
        _ => {}
    });
    out
}

/// Call `f` for every key/value pair in a JSON tree.
/// What YouTube said when it did not do an edit: its status, and its message if it gave one.
fn refusal(resp: &Value) -> String {
    let status = resp["status"].as_str().unwrap_or("no status");
    let mut message = None;
    walk(resp, &mut |key, v| {
        if message.is_none() && matches!(key, "errorMessage" | "message") {
            message = renderer_text(v).or_else(|| v.as_str().map(String::from));
        }
    });
    match message {
        Some(m) => format!("{status}: {m}"),
        None => status.to_string(),
    }
}

/// A watch page's upload date ("Dec 6, 2026"); live streams may say "Streamed live on …".
fn primary_date(page: &Value) -> Option<String> {
    let mut date = None;
    walk(page, &mut |key, v| {
        if key == "videoPrimaryInfoRenderer" && date.is_none() {
            date = v.get("dateText").and_then(renderer_text);
        }
    });
    date.filter(|d| !d.is_empty())
}

fn walk(v: &Value, f: &mut impl FnMut(&str, &Value)) {
    match v {
        Value::Object(m) => m.iter().for_each(|(k, v)| {
            f(k, v);
            walk(v, f)
        }),
        Value::Array(a) => a.iter().for_each(|v| walk(v, f)),
        _ => {}
    }
}

/// The body of a browse request: a page id with optional filter params, or a continuation.
fn browse_body(browse_id: Option<&str>, params: Option<&str>, continuation: Option<&str>) -> Result<Value, String> {
    match (browse_id, continuation) {
        (Some(id), None) => {
            let mut body = json!({ "browseId": id });
            if let Some(params) = params.filter(|p| !p.is_empty()) {
                body["params"] = json!(params);
            }
            Ok(body)
        }
        (None, Some(token)) => Ok(json!({ "continuation": token })),
        _ => Err("missing browse page".into()),
    }
}

/// Filter chips from a feed's chip bar, in YouTube's order. Anything without an action is
/// dropped unless it is YouTube's "All" chip or the chip marked selected.
fn browse_chips(page: &Value) -> Vec<BrowseChip> {
    let mut chips = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let container = |key: &str| matches!(key, "feedFilterChipBarRenderer" | "chipCloudRenderer" | "chipBarViewModel");
    let collect = |node: &Value, chips: &mut Vec<BrowseChip>, seen: &mut std::collections::HashSet<(String, Option<String>, Option<String>)>| {
        walk(node, &mut |key, chip| {
            if !matches!(key, "chipCloudChipRenderer" | "chipViewModel") {
                return;
            }
            if let Some(chip) = parse_browse_chip(chip)
                && seen.insert((chip.label.clone(), chip.params.clone(), chip.token.clone()))
            {
                chips.push(chip);
            }
        });
    };
    let mut found_container = false;
    walk(page, &mut |key, node| {
        if container(key) {
            found_container = true;
            collect(node, &mut chips, &mut seen);
        }
    });
    if !found_container {
        walk(page, &mut |key, node| {
            if key == "chipCloudChipRenderer"
                && let Some(chip) = parse_browse_chip(node)
                && seen.insert((chip.label.clone(), chip.params.clone(), chip.token.clone()))
            {
                chips.push(chip);
            }
        });
    }
    chips
}

fn parse_browse_chip(node: &Value) -> Option<BrowseChip> {
    let label = node_text(&node["text"])
        .or_else(|| node["accessibilityData"]["accessibilityData"]["label"].as_str().map(String::from))?
        .trim()
        .to_string();
    if label.is_empty() {
        return None;
    }
    let selected = node["isSelected"].as_bool().unwrap_or(false)
        || node["style"]["styleType"].as_str().is_some_and(|style| style.eq_ignore_ascii_case("STYLE_TYPE_SELECTED"));
    let mut params = None;
    let mut token = None;
    walk(node, &mut |key, value| match key {
        "browseEndpoint" if params.is_none() => {
            params = value["params"].as_str().filter(|p| !p.is_empty()).map(String::from);
        }
        "continuationCommand" if token.is_none() => {
            token = value["token"].as_str().filter(|t| !t.is_empty()).map(String::from);
        }
        _ => {}
    });
    if params.is_none() && token.is_none() && !label.eq_ignore_ascii_case("all") && !selected {
        return None;
    }
    Some(BrowseChip { label, params, token, selected, shelf: None })
}

/// Web lists use a command, while TV grids put the next page in their continuations.
fn continuation_token(page: &Value) -> Option<String> {
    // TV home has a feed-level continuation, plus one per shelf. The shelf tokens are only
    // followed once the feed's own continuation is exhausted; they are never a substitute for
    // an empty feed continuation here.
    if let Some(feed) = tv_home_section_list(page) {
        return feed.get("continuations").and_then(continuation_list_token);
    }
    let mut command = None;
    let mut next = None;
    walk(page, &mut |key, v| match key {
        "continuationCommand" if command.is_none() => command = v["token"].as_str().filter(|s| !s.is_empty()).map(String::from),
        "nextContinuationData" if next.is_none() => next = v["continuation"].as_str().filter(|s| !s.is_empty()).map(String::from),
        _ => {}
    });
    command.or(next)
}

fn tv_home_section_list(page: &Value) -> Option<&Value> {
    page.pointer("/contents/tvBrowseRenderer/content/tvSurfaceContentRenderer/content/sectionListRenderer")
        .or_else(|| page.pointer("/continuationContents/sectionListContinuation"))
}

fn tv_home_page(page: &Value) -> bool {
    tv_home_section_list(page).is_some()
}

/// Continuation tokens of the TV home shelves in page order.
fn tv_shelf_tokens(page: &Value) -> Vec<String> {
    let mut tokens = Vec::new();
    let Some(sections) = tv_home_section_list(page).and_then(|s| s.get("contents")).and_then(Value::as_array) else {
        return tokens;
    };
    for section in sections {
        let Some(shelf) = section.get("shelfRenderer") else { continue };
        if collect_videos(shelf).is_empty() {
            continue;
        }
        if let Some(token) = shelf
            .pointer("/content/horizontalListRenderer/continuations")
            .and_then(continuation_list_token)
            && !tokens.contains(&token)
        {
            tokens.push(token);
        }
    }
    tokens
}

fn continuation_list_token(list: &Value) -> Option<String> {
    list.as_array()?.iter().find_map(|entry| {
        entry
            .pointer("/nextContinuationData/continuation")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(String::from)
    })
}

/// Named TV home shelves ("Recommended", "Recently uploaded", ...) as chips, in order.
fn tv_shelves(page: &Value) -> Vec<BrowseChip> {
    let mut shelves: Vec<BrowseChip> = Vec::new();
    walk(page, &mut |key, node| {
        if key != "shelfRenderer" {
            return;
        }
        let label = node
            .pointer("/headerRenderer/shelfHeaderRenderer/avatarLockup/avatarLockupRenderer/title")
            .or_else(|| node.pointer("/headerRenderer/shelfHeaderRenderer/title"))
            .and_then(node_text)
            .map(|label| label.trim().to_string())
            .filter(|label| !label.is_empty());
        let Some(label) = label else { return };
        let videos = collect_videos(node);
        if videos.is_empty() {
            return;
        }
        let next = node.pointer("/content/horizontalListRenderer/continuations").and_then(continuation_list_token);
        merge_shelves(&mut shelves, vec![BrowseChip { label, shelf: Some(BrowseShelf { videos, next }), ..Default::default() }]);
    });
    shelves
}

fn merge_shelves(shelves: &mut Vec<BrowseChip>, incoming: Vec<BrowseChip>) {
    for chip in incoming {
        let Some(new_shelf) = chip.shelf.clone() else { continue };
        if let Some(existing) = shelves.iter_mut().find(|c| c.label.eq_ignore_ascii_case(&chip.label)) {
            if let Some(shelf) = &mut existing.shelf {
                for video in new_shelf.videos {
                    if !shelf.videos.iter().any(|v| v.id == video.id) {
                        shelf.videos.push(video);
                    }
                }
                shelf.next = new_shelf.next.or(shelf.next.take());
            }
        } else {
            shelves.push(chip);
        }
    }
}

/// The subscription page's sort chip: the token of the first order other than the one shown.
/// The shown order ("A-Z") is answered with a cut-short slice of the list; another order asks
/// YouTube for the list afresh and returns every channel in one answer.
fn sort_token(page: &Value) -> Option<String> {
    let mut options: Vec<(bool, Option<String>)> = Vec::new();
    walk(page, &mut |key, bar| {
        if key != "chipBarViewModel" {
            return;
        }
        walk(bar, &mut |key, v| {
            if key != "listItemViewModel" {
                return;
            }
            let token = v["rendererContext"]["commandContext"]["onTap"]["innertubeCommand"]["commandExecutorCommand"]["commands"]
                .as_array()
                .and_then(|commands| commands.iter().find_map(|c| c["continuationCommand"]["token"].as_str()))
                .map(String::from);
            options.push((v["isSelected"].as_bool().unwrap_or(false), token));
        });
    });
    options
        .iter()
        .find(|(selected, token)| !selected && token.is_some())
        .or_else(|| options.first())
        .and_then(|(_, token)| token.clone())
}

/// What a failed cookie export says to do. A Chromium browser holds its cookie database open,
/// which Windows refuses to share (yt-dlp: "Could not copy ... cookie database"), and app-bound
/// encryption can fail to decrypt at all: neither is fixed by trying again as-is.
fn cookie_error(spec: &str, detail: &str) -> String {
    let browser = spec.split(['+', ':']).next().unwrap_or(spec);
    let d = detail.to_lowercase();
    if ["could not copy", "database is locked", "being used by another process"].iter().any(|p| d.contains(p)) {
        format!("{browser} is still running: close it, then press Try again (a running browser keeps its cookie database locked on Windows).")
    } else if ["failed to decrypt", "cannot decrypt", "could not be decrypted"].iter().any(|p| d.contains(p)) {
        format!("{browser}'s cookies can't be decrypted (App-Bound Encryption): export them with a cookies.txt browser extension and import the file in Settings → Connect → Advanced, or sign in with Firefox.")
    } else {
        let detail = if detail.is_empty() { String::new() } else { format!(" ({detail})") };
        format!("couldn't read {browser}'s cookies: is the browser installed, and has it been opened once?{detail}")
    }
}

fn export_browser_cookies(browser: &str) -> Result<(String, String), String> {
    let dir = crate::platform::paths::runtime_dir();
    // Exports can overlap (the Connect check next to a status fetch), so each call gets
    // its own file — a shared path would let one run delete or truncate another's jar.
    static N: AtomicU64 = AtomicU64::new(0);
    let file = dir.join(format!(
        "gputube-cookies-{}-{}.txt",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    // yt-dlp saves its cookie jar on exit, even after a failed request. A file URL fails at
    // once, before anything goes over the network (a YouTube one cost a round trip, seconds).
    let run = |spec: &str| -> Result<(String, bool), String> {
        let out = crate::backend::prefetch::ytdlp()
            .env("PYCRYPTODOME_DISABLE_GMP", "1")
            .args(["--no-update", "--no-warnings", "--simulate"])
            .args(["--cookies-from-browser", spec, "--cookies"])
            .arg(&file)
            .args(["--", "file:///nonexistent"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run yt-dlp ({e}) — install it and put it on PATH, then try again"))?;
        let report = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        // Chromium keeps its cookie keys in the system keyring; yt-dlp's automatic
        // backend can miss them and export only the plain cookies.
        let locked = ["could not be decrypted", "cannot decrypt", "no key found"].iter().any(|p| report.contains(p));
        let text = std::fs::read_to_string(&file).map_err(|_| {
            let detail = report.lines().rev().filter(|l| !l.contains("file://")).find_map(|l| l.strip_prefix("ERROR: ")).unwrap_or("").trim();
            cookie_error(spec, detail)
        });
        let _ = std::fs::remove_file(&file);
        let text = text?;
        Ok((text, locked))
    };
    let (text, locked) = run(&Auth::resolved_spec(browser))?;
    // Chromium keeps its cookie keys in the system keyring; yt-dlp's automatic backend
    // can miss them and export only the plain cookies. Keyrings are a Linux desktop thing.
    if locked && cfg!(unix) && !browser.contains(['+', ':']) {
        let retried = format!("{browser}+gnomekeyring");
        // The retry can fail (no keyring running); the plain cookies may still be enough.
        // The profile path stays out of the remembered spec: it is resolved on every run.
        return match run(&Auth::resolved_spec(&retried)) {
            Ok((text, _)) => Ok((text, retried)),
            Err(_) => Ok((text, browser.to_string())),
        };
    }
    Ok((text, browser.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_days_become_actual_dates() {
        let monday = (2026, 12, 7);
        assert_eq!(watched_day_at("Today", monday), "Dec 7");
        assert_eq!(watched_day_at("Yesterday", monday), "Dec 6");
        assert_eq!(watched_day_at("Saturday", monday), "Dec 5");
        assert_eq!(watched_day_at("Tuesday", monday), "Dec 1");
        // The same weekday means the one a week before.
        assert_eq!(watched_day_at("Monday", monday), "Nov 30");
        // Older groups are already dates and stay as they are.
        assert_eq!(watched_day_at("Nov 30", monday), "Nov 30");
        assert_eq!(watched_day_at("", monday), "");
        // Across New Year.
        assert_eq!(watched_day_at("Yesterday", (2027, 1, 1)), "Dec 31");
    }

    #[test]
    fn a_locked_or_undecryptable_browser_cookie_database_says_what_to_do() {
        // A running Chromium browser on Windows refuses to share its cookie database.
        assert!(cookie_error("brave", "Could not copy Brave cookie database: [Errno 13] Permission denied").contains("close it"));
        // App-bound encryption: yt-dlp's own keyring retry is Linux-only, so offer the file import.
        assert!(cookie_error("brave+gnomekeyring", "ERROR: Failed to decrypt with DPAPI").contains("cookies.txt"));
        // Anything else keeps the old wording, with yt-dlp's line when it has one.
        assert!(cookie_error("firefox", "").contains("has it been opened once"));
        assert!(cookie_error("firefox", "no profile found").ends_with("(no profile found)"));
    }

    #[test]
    fn the_watch_page_has_the_upload_date() {
        let simple = json!({ "contents": { "videoPrimaryInfoRenderer": { "dateText": { "simpleText": "Dec 6, 2026" } } } });
        assert_eq!(primary_date(&simple).as_deref(), Some("Dec 6, 2026"));
        let runs = json!({ "videoPrimaryInfoRenderer": { "dateText": { "runs": [{ "text": "Streamed live on Dec 6, 2026" }] } } });
        assert_eq!(primary_date(&runs).as_deref(), Some("Streamed live on Dec 6, 2026"));
        assert_eq!(primary_date(&json!({})), None);
    }

    #[test]
    fn a_signed_out_answer_is_recognised() {
        let out = json!({ "responseContext": { "mainAppWebResponseContext": { "loggedOut": true } } });
        let ok = json!({ "responseContext": { "mainAppWebResponseContext": { "loggedOut": false } } });
        assert!(signed_out(&out));
        assert!(!signed_out(&ok));
        // No flag: not taken for signed out.
        assert!(!signed_out(&json!({})));
    }

    #[test]
    fn only_account_requests_need_the_login() {
        let browse = |id: &str| json!({ "browseId": id });
        for id in ["FEhistory", "FEsubscriptions", "FEchannels", "FEplaylist_aggregation", "VLWL", "VLLL"] {
            assert!(needs_login("browse", &browse(id)), "{id}");
        }
        // Public: a channel, a public playlist, a continuation, a video, search.
        assert!(!needs_login("browse", &browse("UCX6OQ3DkcsbYNE6H8uQQuVA")));
        assert!(!needs_login("browse", &browse("VLPLvh-SiyllblfZdT-ZNKOB5eAGz3OIIg5Y")));
        assert!(!needs_login("browse", &json!({ "continuation": "token" })));
        for ep in ["next", "search", "player", "navigation/resolve_url"] {
            assert!(!needs_login(ep, &json!({})), "{ep}");
        }
        assert!(needs_login("like/like", &json!({})));
        assert!(needs_login("playlist/get_add_to_playlist", &json!({})));
    }

    #[test]
    fn home_filter_chips_keep_server_labels_order_and_actions() {
        let page = json!({
            "contents": { "richGridRenderer": { "header": { "feedFilterChipBarRenderer": { "contents": [
                { "chipCloudChipRenderer": { "text": { "simpleText": "All" }, "isSelected": true, "navigationEndpoint": {} } },
                { "chipCloudChipRenderer": { "text": { "runs": [{ "text": "From this series" }] }, "navigationEndpoint": { "browseEndpoint": { "browseId": "FEwhat_to_watch", "params": "series" } } } },
                { "chipCloudChipRenderer": { "text": { "simpleText": "Related" }, "navigationEndpoint": { "continuationCommand": { "token": "related" } } } },
                { "chipCloudChipRenderer": { "style": { "styleType": "STYLE_TYPE_SELECTED" }, "text": { "simpleText": "For you" } } },
                { "chipCloudChipRenderer": { "text": { "simpleText": "Dead" } } }
            ] } } } }
        });
        let chips = browse_chips(&page);
        assert_eq!(chips.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["All", "From this series", "Related", "For you"]);
        assert!(chips[0].is_all() && chips[0].selected && chips[0].params.is_none() && chips[0].token.is_none());
        assert_eq!(chips[1].params.as_deref(), Some("series"));
        assert!(chips[1].token.is_none() && !chips[1].selected);
        assert_eq!(chips[2].token.as_deref(), Some("related"));
        assert!(chips[2].params.is_none());
        assert!(chips[3].selected && chips[3].params.is_none() && chips[3].token.is_none());
        assert!(browse_chips(&json!({ "contents": [] })).is_empty());
    }

    #[test]
    fn tv_home_shelves_become_server_filter_chips() {
        let tile = |id: &str| json!({ "tileRenderer": {
            "contentType": "TILE_CONTENT_TYPE_VIDEO",
            "contentId": id,
            "metadata": { "tileMetadataRenderer": { "title": { "simpleText": format!("Video {id}") } } }
        } });
        let shelf = |title: &str, id: &str, next: &str| json!({ "shelfRenderer": {
            "headerRenderer": { "shelfHeaderRenderer": { "avatarLockup": { "avatarLockupRenderer": {
                "title": { "runs": [{ "text": title }] }
            } } } },
            "content": { "horizontalListRenderer": {
                "items": [tile(id)],
                "continuations": [{ "nextContinuationData": { "continuation": next } }]
            } }
        } });
        let page = json!({ "contents": { "tvBrowseRenderer": { "content": { "tvSurfaceContentRenderer": { "content": { "sectionListRenderer": {
            "contents": [shelf("Recommended", "aaaaaaaaaaa", "rec-next"), shelf("Recently uploaded", "bbbbbbbbbbb", "up-next")],
            "continuations": [{ "nextContinuationData": { "continuation": "home-next" } }]
        } } } } } } });
        // The feed continuation is followed before a shelf's own continuation.
        assert_eq!(continuation_token(&page).as_deref(), Some("home-next"));
        let shelves = tv_shelves(&page);
        assert_eq!(shelves.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Recommended", "Recently uploaded"]);
        assert!(shelves[0].params.is_none() && shelves[0].token.is_none());
        let first = shelves[0].shelf.as_ref().unwrap();
        assert_eq!(first.videos[0].id, "aaaaaaaaaaa");
        assert_eq!(first.next.as_deref(), Some("rec-next"));
        // A later home page adds to the same named shelf without dropping its continuation.
        let mut merged = shelves;
        merge_shelves(&mut merged, tv_shelves(&json!({ "shelfRenderer": {
            "headerRenderer": { "shelfHeaderRenderer": { "title": { "simpleText": "Recommended" } } },
            "content": { "horizontalListRenderer": { "items": [tile("ccccccccccc")] } }
        } })));
        assert_eq!(merged.len(), 2);
        let first = merged[0].shelf.as_ref().unwrap();
        assert_eq!(first.videos.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["aaaaaaaaaaa", "ccccccccccc"]);
        assert_eq!(first.next.as_deref(), Some("rec-next"));
    }

    #[test]
    fn tv_feed_continuation_does_not_fall_back_to_a_shelf_token() {
        let page = json!({ "continuationContents": { "sectionListContinuation": {
            "contents": [{ "shelfRenderer": { "content": { "horizontalListRenderer": {
                "items": [{ "tileRenderer": {
                    "contentType": "TILE_CONTENT_TYPE_VIDEO",
                    "contentId": "aaaaaaaaaaa",
                    "metadata": { "tileMetadataRenderer": { "title": { "simpleText": "One" } } }
                } }],
                "continuations": [{ "nextContinuationData": { "continuation": "shelf-next" } }]
            } } } }],
            "continuations": []
        } } });
        assert!(tv_home_page(&page));
        assert_eq!(continuation_token(&page), None, "an empty feed continuation must not borrow a shelf token");
        assert_eq!(tv_shelf_tokens(&page), ["shelf-next"]);
        let live = json!({ "continuationContents": { "sectionListContinuation": {
            "contents": [],
            "continuations": [{ "nextContinuationData": { "continuation": "feed-next" } }]
        } } });
        assert_eq!(continuation_token(&live).as_deref(), Some("feed-next"));
        assert!(tv_shelf_tokens(&live).is_empty());
    }

    #[test]
    fn home_filter_chips_support_chip_view_model_and_chip_bar() {
        let page = json!({ "header": { "chipBarViewModel": { "chips": [
            { "chipViewModel": { "text": "All", "isSelected": true } },
            { "chipViewModel": { "text": { "content": "Gaming" }, "tapCommand": { "innertubeCommand": { "browseEndpoint": { "params": "gaming" } } } } },
            { "chipViewModel": { "text": "No action" } }
        ] } } });
        let chips = browse_chips(&page);
        assert_eq!(chips.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["All", "Gaming"]);
        assert_eq!(chips[1].params.as_deref(), Some("gaming"));
        // A bare chip cloud without the expected container is still recognised.
        let bare = json!({ "contents": [{ "chipCloudRenderer": { "chips": [
            { "chipCloudChipRenderer": { "text": { "simpleText": "All" }, "isSelected": true } },
            { "chipCloudChipRenderer": { "text": { "simpleText": "Live" }, "navigationEndpoint": { "browseEndpoint": { "params": "live" } } } }
        ] } }] });
        assert_eq!(browse_chips(&bare).iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["All", "Live"]);
    }

    #[test]
    fn browse_request_bodies_carry_chip_params_or_continuation() {
        assert_eq!(browse_body(Some("FEwhat_to_watch"), None, None).unwrap(), json!({ "browseId": "FEwhat_to_watch" }));
        assert_eq!(browse_body(Some("FEwhat_to_watch"), Some("p"), None).unwrap(), json!({ "browseId": "FEwhat_to_watch", "params": "p" }));
        assert_eq!(browse_body(None, None, Some("t")).unwrap(), json!({ "continuation": "t" }));
        assert!(browse_body(None, None, None).is_err());
    }

    #[test]
    fn the_more_token_comes_before_filter_chips() {
        let page = json!({
            "contents": { "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "more" } } } },
            "header": { "chips": [{ "chipViewModel": { "continuationCommand": { "token": "chip" } } }] }
        });
        assert_eq!(continuation_token(&page).as_deref(), Some("more"));
    }

    #[test]
    fn pagination_stops_on_repeated_tokens_and_the_page_cap() {
        let page = |token: &str| json!({
            "contents": { "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": token } } } }
        });
        let mut tokens = std::collections::HashSet::new();
        assert_eq!(next_page_token(&page("next"), &mut tokens, 1, 100).as_deref(), Some("next"));
        assert_eq!(next_page_token(&page("next"), &mut tokens, 2, 100), None);
        assert_eq!(next_page_token(&page("other"), &mut tokens, 2, 100).as_deref(), Some("other"));
        let mut fresh = std::collections::HashSet::new();
        assert_eq!(next_page_token(&page("next"), &mut fresh, 100, 100), None);
    }

    #[test]
    fn the_sort_chip_offers_an_order_with_every_channel() {
        let option = |token: &str, selected: bool| {
            json!({
                "listItemViewModel": {
                    "isSelected": selected,
                    "rendererContext": { "commandContext": { "onTap": { "innertubeCommand": { "commandExecutorCommand": { "commands": [
                        { "entityUpdateCommand": {} },
                        { "continuationCommand": { "token": token } }
                    ] } } } } }
                }
            })
        };
        let page = |first_selected: bool| {
            json!({ "header": { "chipBarViewModel": { "chips": [{ "chipViewModel": { "tapCommand": { "innertubeCommand": { "showSheetCommand": { "panelLoadingStrategy": { "inlineContent": { "sheetViewModel": { "content": { "listViewModel": {
                "listItems": [option("relevant", first_selected), option("new", false), option("az", !first_selected)]
            } } } } } } } } } }] } } })
        };
        // The shown order (A-Z) is the sampled one: take another.
        assert_eq!(sort_token(&page(false)).as_deref(), Some("relevant"));
        // Whatever is shown, an order that isn't: "most relevant" then "new activity".
        assert_eq!(sort_token(&page(true)).as_deref(), Some("new"));
        assert_eq!(sort_token(&json!({})), None);
    }

    #[test]
    fn channels_come_from_channel_and_grid_renderers() {
        let renderer = |title: &str, id: &str| {
            json!({
                "channelId": id,
                "title": { "simpleText": title },
                "thumbnail": { "thumbnails": [{ "url": "//example/thumb" }] },
                "videoCountText": { "simpleText": "1.2K subscribers" }
            })
        };
        let page = json!({
            "gridRenderer": { "items": [{ "gridChannelRenderer": renderer("Grid", "UCGRID00000000000000000") }] },
            "shelfRenderer": { "content": { "horizontalListRenderer": { "items": [{ "channelRenderer": renderer("List", "UCLIST00000000000000000") }] } } }
        });
        let channels = collect_channels(&page);
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0].title, "Grid");
        assert_eq!(channels[0].thumb.as_deref(), Some("https://example/thumb"));
        assert_eq!(channels[0].subscribers, Some(1200));
        assert_eq!(channels[1].id, "UCLIST00000000000000000");
    }

    fn history_fixture(start: usize, count: usize, next: &str) -> Value {
        let items: Vec<_> = (start..start + count).map(|i| json!({
            "tileRenderer": {
                "contentType": "TILE_CONTENT_TYPE_VIDEO",
                "contentId": format!("{i:011}"),
                "metadata": { "tileMetadataRenderer": { "title": { "simpleText": format!("Video {i}") } } }
            }
        })).collect();
        json!({ "items": items, "continuationCommand": { "token": next } })
    }

    #[test]
    fn recommendation_feedback_parses_not_interested_and_channel_block_tokens() {
        let page = json!({
            "videoRenderer": {
                "videoId": "aaaaaaaaaaa",
                "menu": { "menuRenderer": { "items": [
                    { "menuServiceItemRenderer": {
                        "text": { "runs": [{ "text": "Not interested" }] },
                        "serviceEndpoint": { "feedbackEndpoint": { "feedbackToken": "not-interested-token" } }
                    } },
                    { "menuServiceItemRenderer": {
                        "text": { "simpleText": "Don't recommend channel" },
                        "serviceEndpoint": { "feedbackEndpoint": { "feedbackToken": "channel-token" } }
                    } }
                ] } }
            }
        });
        let mut found = std::collections::HashMap::new();
        collect_recommendation_feedback(&page, &mut found);
        let feedback = found.get("aaaaaaaaaaa").unwrap();
        assert_eq!(feedback.not_interested.as_deref(), Some("not-interested-token"));
        assert_eq!(feedback.block_channel.as_deref(), Some("channel-token"));
    }

    #[test]
    fn browse_pages_append_new_videos_only() {
        let page = json!({
            "contents": [
                {"videoRenderer": {"videoId": "aaaaaaaaaaa", "title": {"runs": [{"text": "One"}]}}},
                {"videoRenderer": {"videoId": "aaaaaaaaaaa", "title": {"runs": [{"text": "One again"}]}}},
                {"videoRenderer": {"videoId": "bbbbbbbbbbb", "title": {"runs": [{"text": "Two"}]}}},
            ]
        });
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        collect_browse_page(&page, &mut seen, &mut out);
        collect_browse_page(&page, &mut seen, &mut out);
        assert_eq!(out.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert_eq!(out[0].title, "One");
    }

    #[test]
    fn tv_history_follows_grid_continuations() {
        let grid = |start, next: &str| json!({
            "items": history_fixture(start, 15, "")["items"],
            "continuations": [{ "nextContinuationData": { "continuation": next } }]
        });
        let first = json!({ "gridRenderer": grid(0, "page2") });
        let page = read_history_pages(first, 30, |token| {
            assert_eq!(token, "page2");
            Ok(json!({ "continuationContents": { "gridContinuation": grid(15, "page3") } }))
        }).unwrap();
        assert_eq!(page.videos.len(), 30);
        assert_eq!(page.next.as_deref(), Some("page3"));
    }

    #[test]
    fn history_accumulates_fifteen_item_pages_and_resumes_after_the_last_full_page() {
        let mut requests = Vec::new();
        let result = read_history_pages(history_fixture(0, 15, "15"), 150, |token| {
            let start: usize = token.parse().unwrap();
            requests.push(start);
            Ok(history_fixture(start, 15, &(start + 15).to_string()))
        }).unwrap();
        assert_eq!(requests, (15..150).step_by(15).collect::<Vec<_>>());
        assert_eq!(result.next.as_deref(), Some("150"));
        assert_eq!(result.videos.len(), 150);
        for (i, video) in result.videos.iter().enumerate() {
            assert_eq!(video.id, format!("{i:011}"));
        }
    }

    #[test]
    fn history_removes_only_overlapping_entries_and_stops_on_repeated_tokens() {
        let result = read_history_pages(history_fixture(0, 15, "a"), 16, |token| {
            assert_eq!(token, "a");
            Ok(history_fixture(14, 15, "b"))
        }).unwrap();
        assert_eq!(result.videos.len(), 29);
        assert_eq!(result.videos[0].title, "Video 0");
        assert_eq!(result.videos[28].title, "Video 28");
        assert_eq!(result.next.as_deref(), Some("b"));
        let end = read_history_pages(history_fixture(0, 15, "a"), 150, |_| Ok(history_fixture(0, 15, "a"))).unwrap();
        assert_eq!(end.videos.len(), 15);
        assert!(end.next.is_none());
    }

    #[test]
    fn tv_history_reel_tiles_are_shorts() {
        let tile = json!({
            "contentType": "TILE_CONTENT_TYPE_VIDEO",
            "contentId": "dQw4w9WgXcQ",
            "onSelectCommand": { "reelWatchEndpoint": { "videoId": "dQw4w9WgXcQ" } },
            "metadata": { "tileMetadataRenderer": {
                "title": { "simpleText": "Short" },
                "lines": [{ "lineRenderer": { "items": [{ "lineItemRenderer": {
                    "text": { "simpleText": "1K views" }
                }}]}}]
            } }
        });
        let mut day = String::new();
        let mut out = Vec::new();
        collect_history(&json!({ "tileRenderer": tile }), &mut day, &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].short);
    }

    #[test]
    fn tv_history_tiles_outside_item_sections_parse() {
        let page = json!({
            "contents": { "tvBrowseRenderer": { "content": { "tvSurfaceContentRenderer": {
                "content": { "gridRenderer": { "items": [{ "tileRenderer": {
                    "contentType": "TILE_CONTENT_TYPE_VIDEO",
                    "contentId": "dQw4w9WgXcQ",
                    "metadata": { "tileMetadataRenderer": {
                        "title": { "simpleText": "Song" },
                        "lines": []
                    } }
                }}] } }
            } } } }
        });
        let mut day = String::new();
        let mut out = Vec::new();
        collect_history(&page, &mut day, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "dQw4w9WgXcQ");
        assert_eq!(out[0].title, "Song");
    }

    #[test]
    fn tv_tiles_and_channels_parse() {
        let tile = json!({
            "contentType": "TILE_CONTENT_TYPE_VIDEO",
            "contentId": "dQw4w9WgXcQ",
            "metadata": { "tileMetadataRenderer": {
                "title": { "simpleText": "Song" },
                "lines": [
                    { "lineRenderer": { "items": [{ "lineItemRenderer": {
                        "text": { "simpleText": "Example Channel" },
                        "navigationEndpoint": { "browseEndpoint": { "browseId": "UCabc" } }
                    }}]}},
                    { "lineRenderer": { "items": [{ "lineItemRenderer": { "text": { "simpleText": "1.2K views" } } }] } },
                    { "lineRenderer": { "items": [{ "lineItemRenderer": { "text": { "simpleText": "3:32" } } }] } }
                ]
            }},
            "thumbnailOverlays": [{ "thumbnailOverlayTimeStatusRenderer": {
                "text": { "simpleText": "3:32" }, "style": "DEFAULT"
            }}]
        });
        let v = tile_video(&tile, "Dec 5").unwrap();
        assert_eq!(v.id, "dQw4w9WgXcQ");
        assert_eq!(v.title, "Song");
        assert_eq!(v.channel.as_deref(), Some("Example Channel"));
        assert_eq!(v.channel_url.as_deref(), Some("https://www.youtube.com/channel/UCabc"));
        assert_eq!(v.views, Some(1200));
        assert_eq!(v.duration, Some(212.0));
        assert_eq!(v.watched.as_deref(), Some("Dec 5"));

        // Sponsored tiles carry a 16-character ad content id; the actual video is in the click command.
        let ad = json!({
            "contentType": "TILE_CONTENT_TYPE_VIDEO",
            "contentId": "ZpBvhM6OBnaE8YIm",
            "onSelectCommand": { "commandExecutorCommand": { "commands": [
                { "watchEndpoint": { "videoId": "t2_6KkREZ1E" } }
            ] } },
            "metadata": { "tileMetadataRenderer": { "title": { "simpleText": "Ad" }, "lines": [] } }
        });
        assert_eq!(tile_video(&ad, "").unwrap().id, "t2_6KkREZ1E");
        let no_video = json!({
            "contentType": "TILE_CONTENT_TYPE_VIDEO",
            "contentId": "ZpBvhM6OBnaE8YIm",
            "metadata": { "tileMetadataRenderer": { "title": { "simpleText": "Ad" }, "lines": [] } }
        });
        assert!(tile_video(&no_video, "").is_none());

        let playlist = json!({
            "contentType": "TILE_CONTENT_TYPE_PLAYLIST",
            "contentId": "PL123",
            "metadata": { "tileMetadataRenderer": {
                "title": { "simpleText": "My playlist" },
                "lines": [{ "lineRenderer": { "items": [{ "lineItemRenderer": { "text": { "simpleText": "Private" } } }] } }]
            }},
            "header": { "tileHeaderRenderer": { "thumbnail": { "thumbnails": [{ "url": "//example/p.jpg" }] } } }
        });
        let p = tv_playlist_group(&playlist).unwrap();
        assert_eq!((p.id.as_str(), p.title.as_str(), p.privacy.as_deref()), ("PL123", "My playlist", Some("Private")));
        assert_eq!(p.thumb.as_deref(), Some("https://example/p.jpg"));

        let params = crate::backend::proxy::base64(b"\x08\x01UCabcdefghijklmnopqrstuv");
        assert_eq!(channel_id_from_params(&params).as_deref(), Some("UCabcdefghijklmnopqrstuv"));
        let page = json!({ "tabs": [{ "tabRenderer": {
            "title": { "simpleText": "Channel" },
            "endpoint": { "browseEndpoint": { "browseId": "UCtab" } }
        }}]});
        let channels = tv_subscribed_channels(&page);
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].id, "UCtab");
    }

    #[test]
    fn mixed_search_splits_channels_videos_playlists_and_limits_each() {
        let page = json!({ "contents": [{ "itemSectionRenderer": { "contents": [
            { "channelRenderer": {
                "channelId": "UCabc",
                "title": { "simpleText": "Channel Name" },
                "subscriberCountText": { "simpleText": "12K subscribers" },
                "thumbnail": { "thumbnails": [{ "url": "//example/avatar.jpg" }] }
            } },
            { "videoRenderer": {
                "videoId": "dQw4w9WgXcQ",
                "title": { "runs": [{ "text": "Video One" }] },
                "longBylineText": { "runs": [{ "text": "Channel Name", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCabc" } } }] },
                "lengthText": { "simpleText": "1:02" },
                "viewCountText": { "simpleText": "1.2K views" }
            } },
            { "videoRenderer": { "videoId": "dQw4w9WgXcQ", "title": { "simpleText": "Duplicate" } } },
            { "playlistRenderer": {
                "playlistId": "PLold",
                "title": { "simpleText": "Old Playlist" },
                "thumbnailRenderer": { "playlistVideoThumbnailRenderer": { "thumbnail": { "thumbnails": [{ "url": "//example/p.jpg" }] } } }
            } },
            { "lockupViewModel": {
                "contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST",
                "contentId": "PLnew",
                "metadata": { "lockupMetadataViewModel": { "title": { "content": "New Playlist" } } },
                "contentImage": { "collectionThumbnailViewModel": { "primaryThumbnail": { "thumbnailViewModel": { "image": { "sources": [{ "url": "https://example/n.jpg" }] } } } } }
            } },
            { "lockupViewModel": {
                "contentType": "LOCKUP_CONTENT_TYPE_COURSE",
                "contentId": "PLcourse",
                "metadata": { "lockupMetadataViewModel": { "title": { "content": "Course" } } }
            } }
        ] } }] });
        let bundle = collect_search_mixed(&page, 10);
        assert_eq!(bundle.channels.len(), 1);
        assert_eq!((bundle.channels[0].id.as_str(), bundle.channels[0].title.as_str()), ("UCabc", "Channel Name"));
        assert_eq!(bundle.channels[0].subscribers, Some(12_000));
        assert_eq!(bundle.channels[0].thumb.as_deref(), Some("https://example/avatar.jpg"));
        assert_eq!(bundle.videos.len(), 1);
        assert_eq!((bundle.videos[0].id.as_str(), bundle.videos[0].title.as_str()), ("dQw4w9WgXcQ", "Video One"));
        assert_eq!(bundle.videos[0].duration, Some(62.0));
        assert_eq!(bundle.videos[0].views, Some(1200));
        assert_eq!(bundle.videos[0].channel_url.as_deref(), Some("https://www.youtube.com/channel/UCabc"));
        assert_eq!(bundle.playlists.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["PLold", "PLnew", "PLcourse"]);
        let limited = collect_search_mixed(&page, 1);
        assert_eq!((limited.channels.len(), limited.videos.len(), limited.playlists.len()), (1, 1, 1));
    }

    #[test]
    fn a_live_lockup_reads_watchers_as_views_not_channel() {
        let v = json!({
            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "contentId": "Sp_iQpEOm8g",
            "contentImage": { "thumbnailViewModel": { "overlays": [{ "thumbnailBottomOverlayViewModel": { "badges": [
                { "thumbnailBadgeViewModel": { "text": "LIVE", "badgeStyle": "THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE" } }
            ] } }] } },
            "metadata": { "lockupMetadataViewModel": {
                "title": { "content": "Live now" },
                "metadata": { "contentMetadataViewModel": { "metadataRows": [{ "metadataParts": [
                    { "text": { "content": "42 watching" } }
                ] }] } }
            } }
        });
        let video = history_video(&v, "").unwrap();
        assert!(video.live);
        assert_eq!(video.channel, None);
        assert_eq!(video.views, Some(42));
        assert_eq!(video.id, "Sp_iQpEOm8g");
    }

    #[test]
    fn rich_comment_threads_parse_replies_sort_and_header() {
        let thread = json!({
            "commentThreadRenderer": {
                "commentViewModel": {"commentViewModel": {
                    "commentKey": "key-1",
                    "toolbarStateKey": "state-1",
                    "pinnedText": {"runs": [{"text": "Pinned by the channel"}]}
                }},
                "replies": {"commentRepliesRenderer": {
                    "contents": [{"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "reply-next"}}}}],
                    "viewReplies": {"buttonRenderer": {"text": {"runs": [{"text": "2 replies"}]}}}
                }}
            }
        });
        let page = json!({
            "onResponseReceivedEndpoints": [
                {"reloadContinuationItemsCommand": {"targetId": "comments-section", "continuationItems": [
                    {"commentsHeaderRenderer": {
                        "countText": {"runs": [{"text": "2,464,228"}, {"text": " Comments"}]},
                        "sortMenu": {"sortFilterSubMenuRenderer": {"subMenuItems": [
                            {"title": "Top", "selected": true, "serviceEndpoint": {"continuationCommand": {"token": "sort-top"}}},
                            {"title": "Newest", "selected": false, "serviceEndpoint": {"continuationCommand": {"token": "sort-newest"}}}
                        ]}}
                    }}
                ]}},
                {"reloadContinuationItemsCommand": {"targetId": "comments-section", "continuationItems": [
                    thread,
                    {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "comments-next"}}}}
                ]}}
            ],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [
                {"payload": {"commentEntityPayload": {
                    "key": "key-1",
                    "properties": {"commentId": "cid-1", "content": {"content": "First"}, "publishedTime": "2 hours ago"},
                    "author": {"channelId": "UCabc", "displayName": "@Alice", "avatarThumbnailUrl": "//example/a.jpg", "isVerified": true, "isCreator": true},
                    "toolbar": {"likeCountLiked": "13", "likeCountNotliked": "12", "replyCount": "2"}
                }}},
                {"payload": {"engagementToolbarStateEntityPayload": {
                    "key": "state-1",
                    "likeState": "TOOLBAR_LIKE_STATE_LIKED",
                    "heartState": "TOOLBAR_HEART_STATE_HEARTED"
                }}}
            ]}}
        });
        let parsed = parse_comment_page(&page);
        assert_eq!(parsed.comments.len(), 1);
        let c = &parsed.comments[0];
        assert_eq!(c.id, "cid-1");
        assert_eq!(c.author, "@Alice");
        assert_eq!(c.text, "First");
        assert_eq!(c.likes, Some(13));
        assert_eq!(c.age, "2 hours ago");
        assert!(c.pinned);
        assert_eq!(c.author_id.as_deref(), Some("UCabc"));
        assert_eq!(c.author_avatar.as_deref(), Some("https://example/a.jpg"));
        assert!(c.verified && c.creator && c.creator_heart && c.liked && !c.disliked);
        assert_eq!(c.reply_count, Some(2));
        assert_eq!(c.reply_token.as_deref(), Some("reply-next"));
        assert_eq!(parsed.next.as_deref(), Some("comments-next"));
        assert_eq!(parsed.total.as_deref(), Some("2,464,228 Comments"));
        assert_eq!(parsed.sorts.iter().map(|s| (s.label.as_str(), s.selected)).collect::<Vec<_>>(), vec![("Top", true), ("Newest", false)]);
    }

    #[test]
    fn comment_action_commands_and_create_params_parse() {
        let reply_command = json!({
            "innertubeCommand": {
                "commandMetadata": {"webCommandMetadata": {"ignoreNavigation": true}},
                "modalEndpoint": {"modal": {"dialog": {"commentReplyDialogRenderer": {
                    "replyButton": {"buttonRenderer": {"serviceEndpoint": {
                        "createCommentReplyEndpoint": {"createReplyParams": "reply-params"}
                    }}}
                }}}}
            }
        });
        let page = json!({
            "onResponseReceivedEndpoints": [{"reloadContinuationItemsCommand": {"continuationItems": [
                {"commentsHeaderRenderer": {
                    "countText": {"simpleText": "2"},
                    "createRenderer": {"commentSimpleboxRenderer": {"submitButton": {"buttonRenderer": {
                        "serviceEndpoint": {"createCommentEndpoint": {"createCommentParams": "create-top"}}
                    }}}}
                }},
                {"commentThreadRenderer": {"commentViewModel": {"commentViewModel": {
                    "commentKey": "key-1", "toolbarStateKey": "state-1", "toolbarSurfaceKey": "actions-1"
                }}}}
            ]}}],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [
                {"entityKey": "entity-1", "payload": {"commentEntityPayload": {
                    "key": "key-1",
                    "properties": {"commentId": "cid-1", "content": {"content": "Hello"}},
                    "author": {"displayName": "@A"},
                    "toolbar": {"likeCountLiked": "43", "likeCountNotliked": "42", "replyCount": "1"}
                }}},
                {"entityKey": "state-1", "payload": {"engagementToolbarStateEntityPayload": {
                    "likeState": "TOOLBAR_LIKE_STATE_LIKED"
                }}},
                {"entityKey": "actions-1", "payload": {"engagementToolbarSurfaceEntityPayload": {
                    "likeCommand": {"performCommentActionEndpoint": {"action": "like"}},
                    "unlikeCommand": {"performCommentActionEndpoint": {"actions": ["unlike"]}},
                    "dislikeCommand": {"performCommentActionEndpoint": {"action": "dislike"}},
                    "undislikeCommand": {"performCommentActionEndpoint": {"actions": ["undislike"]}},
                    "replyCommand": reply_command
                }}}
            ]}}
        });
        let parsed = parse_comment_page(&page);
        assert_eq!(parsed.create_params.as_deref(), Some("create-top"));
        assert_eq!(parsed.comments.len(), 1);
        let actions = &parsed.comments[0].actions;
        assert_eq!(actions.like, ["like"]);
        assert_eq!(actions.unlike, ["unlike"]);
        assert_eq!(actions.dislike, ["dislike"]);
        assert_eq!(actions.undislike, ["undislike"]);
        assert_eq!(actions.reply.as_deref(), Some("reply-params"));
        assert!(!actions.reply_uses_create_comment);
        assert_eq!(actions.likes_if_liked, Some(43));
        assert_eq!(actions.likes_if_unliked, Some(42));
    }

    #[test]
    fn legacy_comment_action_buttons_parse() {
        let r = json!({
            "commentId": "legacy-1",
            "authorText": {"simpleText": "Bob"},
            "contentText": {"simpleText": "Legacy"},
            "actionButtons": {"commentActionButtonsRenderer": {
                "likeButton": {"toggleButtonRenderer": {
                    "defaultServiceEndpoint": {"performCommentActionEndpoint": {"action": "like"}},
                    "toggledServiceEndpoint": {"performCommentActionEndpoint": {"actions": ["unlike"]}}
                }},
                "dislikeButton": {"toggleButtonRenderer": {
                    "defaultServiceEndpoint": {"performCommentActionEndpoint": {"action": "dislike"}},
                    "toggledServiceEndpoint": {"performCommentActionEndpoint": {"actions": ["undislike"]}}
                }},
                "replyButton": {"buttonRenderer": {"serviceEndpoint": {
                    "createCommentEndpoint": {"createCommentParams": "legacy-reply"}
                }}}
            }}
        });
        let comment = legacy_comment(&r).unwrap();
        assert_eq!(comment.actions.like, ["like"]);
        assert_eq!(comment.actions.unlike, ["unlike"]);
        assert_eq!(comment.actions.dislike, ["dislike"]);
        assert_eq!(comment.actions.undislike, ["undislike"]);
        assert_eq!(comment.actions.reply.as_deref(), Some("legacy-reply"));
        assert!(comment.actions.reply_uses_create_comment);
    }

    #[test]
    fn wrapped_comment_view_model_uses_its_payload() {
        let page = json!({
            "onResponseReceivedEndpoints": [{"reloadContinuationItemsCommand": {"continuationItems": [
                {"commentThreadRenderer": {"comment": {"commentViewModel": {"commentViewModel": {
                    "commentKey": "wrapped-1", "toolbarStateKey": "state-wrapped"
                }}}}}
            ]}}],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [
                {"entityKey": "wrapped-1", "payload": {"commentEntityPayload": {
                    "key": "wrapped-1",
                    "properties": {"commentId": "wrapped-comment", "content": {"content": "Wrapped"}},
                    "author": {"displayName": "@Wrapped"},
                    "toolbar": {}
                }}},
                {"entityKey": "state-wrapped", "payload": {"engagementToolbarStateEntityPayload": {
                    "likeState": "TOOLBAR_LIKE_STATE_LIKED"
                }}}
            ]}}
        });
        let parsed = parse_comment_page(&page);
        assert_eq!(parsed.comments.len(), 1);
        assert_eq!(parsed.comments[0].id, "wrapped-comment");
        assert_eq!(parsed.comments[0].text, "Wrapped");
        assert!(parsed.comments[0].liked);
    }

    #[test]
    fn comment_likes_prefers_the_current_like_state() {
        assert_eq!(comment_likes(&json!({"likeCountLiked": "3", "likeCountNotliked": " "}), true), Some(3));
        assert_eq!(comment_likes(&json!({"likeCountLiked": "3", "likeCountNotliked": "2"}), false), Some(2));
        assert_eq!(comment_likes(&json!({"likeCountLiked": "", "likeCountNotliked": ""}), false), Some(0));
        assert_eq!(comment_likes(&json!({}), false), None);
    }

    #[test]
    fn legacy_comment_threads_keep_replies_and_metadata() {
        let page = json!({
            "onResponseReceivedEndpoints": [{"reloadContinuationItemsCommand": {"targetId": "comments-section", "continuationItems": [
                {"commentThreadRenderer": {
                    "comment": {"commentRenderer": {
                        "commentId": "legacy-1",
                        "authorText": {"simpleText": "Bob"},
                        "contentText": {"runs": [{"text": "Legacy"}]},
                        "voteCount": {"simpleText": "1.2K"},
                        "publishedTimeText": {"simpleText": "3 years ago"},
                        "pinnedCommentBadge": {"pinnedCommentBadgeRenderer": {}},
                        "authorEndpoint": {"browseEndpoint": {"browseId": "UCbob"}},
                        "authorThumbnail": {"thumbnails": [{"url": "//example/b.jpg"}]},
                        "authorIsChannelOwner": true,
                        "voteStatus": "LIKE",
                        "replyCount": 4
                    }},
                    "replies": {"commentRepliesRenderer": {
                        "contents": [
                            {"commentRenderer": {
                                "commentId": "legacy-r1",
                                "authorText": {"simpleText": "Reply"},
                                "contentText": {"simpleText": "Hi"},
                                "voteCount": {"simpleText": "2"},
                                "publishedTimeText": {"simpleText": "1 year ago"}
                            }},
                            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "legacy-more"}}}}
                        ],
                        "viewReplies": {"buttonRenderer": {"text": {"simpleText": "4 replies"}}}
                    }}
                }}
            ]}}]
        });
        let parsed = parse_comment_page(&page);
        assert_eq!(parsed.comments.len(), 1);
        let c = &parsed.comments[0];
        assert_eq!(c.id, "legacy-1");
        assert_eq!(c.author, "Bob");
        assert_eq!(c.text, "Legacy");
        assert_eq!(c.likes, Some(1200));
        assert_eq!(c.age, "3 years ago");
        assert!(c.pinned && c.creator && c.liked);
        assert_eq!(c.author_id.as_deref(), Some("UCbob"));
        assert_eq!(c.author_avatar.as_deref(), Some("https://example/b.jpg"));
        assert_eq!(c.reply_count, Some(4));
        assert_eq!(c.reply_token.as_deref(), Some("legacy-more"));
        assert_eq!(c.replies.len(), 1);
        assert_eq!(c.replies[0].id, "legacy-r1");
        assert_eq!(c.replies[0].text, "Hi");
    }

    #[test]
    fn reply_pages_parse_view_models_and_next_continuation() {
        let page = json!({
            "onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {"targetId": "comment-replies-item-cid-1", "continuationItems": [
                {"commentViewModel": {"commentKey": "rkey-1", "toolbarStateKey": "rstate-1"}},
                {"commentViewModel": {"commentKey": "rkey-2"}},
                {"continuationItemRenderer": {"button": {"buttonRenderer": {"command": {"continuationCommand": {"token": "reply-next"}}}}}}
            ]}}],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [
                {"payload": {"commentEntityPayload": {
                    "key": "rkey-1",
                    "properties": {"commentId": "r1", "content": {"content": "Reply one"}, "publishedTime": "1 hour ago"},
                    "author": {"channelId": "UCr", "displayName": "@R"},
                    "toolbar": {"likeCountNotliked": "", "replyCount": ""}
                }}},
                {"payload": {"engagementToolbarStateEntityPayload": {
                    "key": "rstate-1",
                    "likeState": "TOOLBAR_LIKE_STATE_DISLIKED",
                    "heartState": "TOOLBAR_HEART_STATE_UNHEARTED"
                }}},
                {"payload": {"commentEntityPayload": {
                    "key": "rkey-2",
                    "properties": {"commentId": "r2", "content": {"content": "Reply two"}, "publishedTime": "2 hours ago"},
                    "author": {"channelId": "UCr2", "displayName": "@R2", "isCreator": true},
                    "toolbar": {"likeCountNotliked": "5", "replyCount": ""}
                }}}
            ]}}
        });
        let parsed = parse_comment_replies_page(&page);
        assert_eq!(parsed.replies.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["r1", "r2"]);
        assert_eq!(parsed.replies[0].likes, Some(0));
        assert!(parsed.replies[0].disliked && !parsed.replies[0].liked);
        assert_eq!(parsed.replies[1].likes, Some(5));
        assert!(parsed.replies[1].creator);
        assert_eq!(parsed.next.as_deref(), Some("reply-next"));
    }

    #[test]
    fn response_actions_pages_parse_items_and_replies() {
        let page = json!({
            "onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
                {"commentThreadRenderer": {"comment": {"commentRenderer": {
                    "commentId": "a1", "contentText": {"simpleText": "Action comment"}
                }}}},
                {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "more"}}}}
            ]}}]
        });
        let parsed = parse_comment_page(&page);
        assert_eq!(parsed.comments.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["a1"]);
        assert_eq!(parsed.next.as_deref(), Some("more"));

        let replies = parse_comment_replies_page(&json!({
            "onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
                {"commentRenderer": {"commentId": "r1", "contentText": {"simpleText": "Action reply"}}}
            ]}}]
        }));
        assert_eq!(replies.replies.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["r1"]);
    }

    #[test]
    fn header_only_comment_page_is_a_valid_empty_page() {
        let page = parse_comment_page(&json!({
            "onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
                {"commentsHeaderRenderer": {
                    "countText": {"simpleText": "0 Comments"},
                    "createRenderer": {"commentSimpleboxRenderer": {"submitButton": {"buttonRenderer": {
                        "serviceEndpoint": {"createCommentEndpoint": {"createCommentParams": "create-empty"}}
                    }}}}
                }}
            ]}}]
        }));
        assert!(page.comments.is_empty());
        assert_eq!(page.create_params.as_deref(), Some("create-empty"));
        assert!(!comment_page_is_unrecognized_empty(&page));
        assert!(comment_page_is_unrecognized_empty(&CommentPage::default()));
    }

    #[test]
    fn channel_playlists_parse_lockups_and_legacy_cards() {
        let page = json!({
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": {
                "title": "Playlists", "selected": true, "content": { "sectionListRenderer": { "contents": [{
                    "itemSectionRenderer": { "contents": [{ "gridRenderer": { "items": [
                        { "lockupViewModel": {
                            "contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST",
                            "contentId": "PLone",
                            "contentImage": { "collectionThumbnailViewModel": { "primaryThumbnail": { "thumbnailViewModel": {
                                "image": { "sources": [{ "url": "https://example/one.jpg" }] }
                            } } } },
                            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Playlist One" } } }
                        } },
                        { "lockupViewModel": {
                            "contentType": "LOCKUP_CONTENT_TYPE_SHOW",
                            "contentId": "PLshow",
                            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Show One" } } }
                        } },
                        { "lockupViewModel": {
                            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                            "contentId": "dQw4w9WgXcQ",
                            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Not a playlist" } } }
                        } }
                    ] } }] }
                }] } }
            } }] } }
        });
        let list = collect_channel_playlists(&page);
        assert_eq!(list.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["PLone", "PLshow"]);
        assert_eq!(list[0].title, "Playlist One");
        assert_eq!(list[0].url, "https://www.youtube.com/playlist?list=PLone");
        assert_eq!(list[0].thumb.as_deref(), Some("https://example/one.jpg"));
        assert_eq!(list[1].title, "Show One");

        let legacy = json!({ "gridPlaylistRenderer": {
            "playlistId": "PLold", "title": { "simpleText": "Old Playlist" },
            "thumbnails": [{ "url": "//example/old.jpg" }]
        } });
        let old = collect_channel_playlists(&legacy);
        assert_eq!(old.len(), 1);
        assert_eq!((old[0].id.as_str(), old[0].title.as_str()), ("PLold", "Old Playlist"));
        assert_eq!(old[0].thumb.as_deref(), Some("https://example/old.jpg"));
    }

    #[test]
    fn channel_about_continuation_comes_from_the_description_panel() {
        let command = json!({
            "showEngagementPanelEndpoint": { "engagementPanel": { "engagementPanelSectionListRenderer": {
                "content": { "sectionListRenderer": { "contents": [{ "itemSectionRenderer": { "contents": [{
                    "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "about-token" } } }
                }] } }] } }
            } } }
        });
        let page = json!({
            "header": { "pageHeaderRenderer": { "content": { "pageHeaderViewModel": {
                "description": { "descriptionPreviewViewModel": { "rendererContext": { "commandContext": { "onTap": {
                    "innertubeCommand": command
                } } } } }
            } } } },
            "contents": { "continuationCommand": { "token": "wrong-token" } }
        });
        assert_eq!(about_continuation(&page).as_deref(), Some("about-token"));
        assert!(about_continuation(&json!({})).is_none());
    }

    #[test]
    fn channel_about_parses_counts_links_and_join_date() {
        let vm = json!({
            "description": "Line one\n\nLine two",
            "subscriberCountText": "4.36M subscribers",
            "viewCountText": "848,827,723 views",
            "videoCountText": "881 videos",
            "joinedDateText": { "content": "Joined Apr 7, 2017" },
            "links": [
                { "channelExternalLinkViewModel": {
                    "title": { "content": "Courses" },
                    "link": { "content": "fireship.dev", "commandRuns": [{ "onTap": { "innertubeCommand": {
                        "urlEndpoint": { "url": "https://www.youtube.com/redirect?event=channel_description&q=https%3A%2F%2Ffireship.dev%2F" }
                    } } }] }
                } },
                { "channelExternalLinkViewModel": {
                    "title": { "content": "Direct" },
                    "link": { "content": "example.com", "commandRuns": [{ "onTap": { "innertubeCommand": {
                        "urlEndpoint": { "url": "https://example.com/path" }
                    } } }] }
                } }
            ]
        });
        let about = parse_channel_about(&vm);
        assert_eq!(about.description, "Line one\n\nLine two");
        assert_eq!(about.subscribers, Some(4_360_000));
        assert_eq!(about.views, Some(848_827_723));
        assert_eq!(about.videos, Some(881));
        assert_eq!(about.joined.as_deref(), Some("Apr 7, 2017"));
        assert_eq!(about.links.len(), 2);
        assert_eq!((about.links[0].title.as_str(), about.links[0].label.as_str()), ("Courses", "fireship.dev"));
        assert_eq!(about.links[0].url, "https://fireship.dev/");
        assert_eq!(about.links[1].url, "https://example.com/path");

        let page = json!({ "onResponseReceivedEndpoints": [{ "showEngagementPanelEndpoint": { "engagementPanel": {
            "engagementPanelSectionListRenderer": { "content": { "sectionListRenderer": { "contents": [{
                "itemSectionRenderer": { "contents": [{ "aboutChannelRenderer": { "metadata": {
                    "aboutChannelViewModel": { "description": "Channel bio", "videoCountText": "12 videos" }
                } } }] }
            }] } } }
        } } }] });
        let found = find_about(&page).unwrap();
        assert_eq!(found.description, "Channel bio");
        assert_eq!(found.videos, Some(12));
        assert_eq!(parse_channel_about(&json!({})), ChannelAbout::default());
    }

    #[test]
    fn channel_about_parses_header_identity_and_merges_into_continuation() {
        let vm = json!({
            "image": { "decoratedAvatarViewModel": { "avatar": { "avatarViewModel": { "image": { "sources": [
                { "url": "https://example/avatar-72.jpg", "width": 72 },
                { "url": "https://example/avatar-120.jpg", "width": 120 },
                { "url": "https://example/avatar-160.jpg", "width": 160 }
            ] } } } } },
            "banner": { "imageBannerViewModel": { "image": { "sources": [
                { "url": "https://example/banner-1060.jpg", "width": 1060 },
                { "url": "https://example/banner-2560.jpg", "width": 2560 }
            ] } } },
            "metadata": { "contentMetadataViewModel": { "metadataRows": [
                { "metadataParts": [{ "text": { "content": "@Fireship" } }] },
                { "metadataParts": [
                    { "text": { "content": "4.36M subscribers" } },
                    { "text": { "content": "881 videos" } }
                ] }
            ] } }
        });
        let page = json!({ "header": { "pageHeaderRenderer": { "content": { "pageHeaderViewModel": vm } } } });
        let header = parse_channel_header(&page);
        assert_eq!(header.avatar.as_deref(), Some("https://example/avatar-120.jpg"));
        assert_eq!(header.banner.as_deref(), Some("https://example/banner-1060.jpg"));
        assert_eq!(header.handle.as_deref(), Some("@Fireship"));
        assert_eq!(header.subscribers, Some(4_360_000));
        assert_eq!(header.videos, Some(881));

        let about = merge_channel_about(header, ChannelAbout {
            description: "Full bio".into(),
            subscribers: Some(5),
            ..ChannelAbout::default()
        });
        assert_eq!(about.description, "Full bio");
        assert_eq!(about.avatar.as_deref(), Some("https://example/avatar-120.jpg"));
        assert_eq!(about.banner.as_deref(), Some("https://example/banner-1060.jpg"));
        assert_eq!(about.handle.as_deref(), Some("@Fireship"));
        assert_eq!(about.subscribers, Some(5));
        assert_eq!(about.videos, Some(881));
    }
}
