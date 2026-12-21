//! Google account sign-in with YouTube's TV device flow, and the tokens it gives.
//!
//! The app shows a short code and opens youtube.com/activate in the browser; the
//! user picks an account and allows access there. The token is saved in a private
//! config file and is used for the TV Innertube client: personal feeds, history,
//! subscriptions, playlist changes, and the TV stream fallback. Ordinary playback uses
//! the anonymous visionOS client; when that fails, the TV client's request carries the
//! account token when signed in, so account-only videos can play too. Watch-history
//! reporting from playback is not wired yet.

use crate::backend::store::config_dir;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

// Public OAuth client of the YouTube TV app (the same one SmartTube uses).
const CLIENT_ID: &str = "861556708454-d6dlm3lh05idd8npek18k6be8ba3oc68.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "SboVhoG9s0rNafixCSGGKXAT";
const SCOPE: &str = "http://gdata.youtube.com https://www.googleapis.com/auth/youtube-paid-content";
pub const TV_VERSION: &str = "7.20251120.13.00";
const TV_UA: &str = "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/25.lts.30.1034943-gold (unlike Gecko), Unknown_TV_Unknown_0/Unknown (Unknown, Unknown)";
const ACTIVATE_URL: &str = "https://www.youtube.com/activate";
const ORIGIN: &str = "https://www.youtube.com";

/// A login YouTube no longer accepts (the refresh token was revoked).
pub const SIGNED_OUT: &str = crate::backend::account::SIGNED_OUT;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountInfo {
    pub name: String,
    pub handle: Option<String>,
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    expires_at: i64,
    #[serde(default)]
    account: AccountInfo,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    active: Option<Stored>,
    #[serde(default)]
    saved: Vec<Stored>,
}

impl Store {
    fn normalize(&mut self) {
        self.saved.retain(|s| !s.refresh_token.is_empty());
        if self.active.as_ref().is_some_and(|s| s.refresh_token.is_empty()) {
            self.active = None;
        }
        if self.active.is_none() && !self.saved.is_empty() {
            self.active = Some(self.saved.remove(0));
        }
        if let Some(active) = &self.active {
            self.saved.retain(|s| !same_account(s, active));
        }
    }
}

fn path() -> std::path::PathBuf {
    config_dir().join("oauth.json")
}

fn load() -> Store {
    let mut s: Store = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    s.normalize();
    s
}

fn persist(s: &Store) -> std::io::Result<()> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = path();
    let tmp = dir.join("oauth.json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let json = serde_json::to_vec(s).map_err(std::io::Error::other)?;
    {
        let mut f = crate::platform::fs::private_file().write(true).create_new(true).open(&tmp)?;
        f.write_all(&json)?;
    }
    #[cfg(windows)]
    let _ = std::fs::remove_file(&path);
    std::fs::rename(&tmp, &path)
}

fn store() -> &'static Mutex<Store> {
    static S: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(load()));
    &S
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn same_account(a: &Stored, b: &Stored) -> bool {
    if !a.refresh_token.is_empty() && a.refresh_token == b.refresh_token {
        return true;
    }
    match (&a.account.handle, &b.account.handle) {
        (Some(x), Some(y)) if !x.is_empty() => x == y,
        (None, None) => !a.account.name.is_empty() && a.account.name == b.account.name,
        _ => false,
    }
}

fn make_active(s: &mut Store, mut next: Stored) {
    if let Some(prev) = s.active.take().filter(|p| !p.refresh_token.is_empty() && !same_account(p, &next)) {
        s.saved.retain(|x| !same_account(x, &next));
        s.saved.insert(0, prev);
    } else {
        s.saved.retain(|x| !same_account(x, &next));
    }
    if next.account.name.is_empty() {
        next.account.name = "YouTube account".into();
    }
    s.active = Some(next);
}

/// The active account's public details.
pub fn account() -> Option<AccountInfo> {
    store().lock().unwrap().active.as_ref().map(|s| s.account.clone())
}

pub fn signed_in() -> bool {
    store().lock().unwrap().active.as_ref().is_some_and(|s| !s.refresh_token.is_empty())
}

/// Other accounts saved on this device, most recently used first.
pub fn other_accounts() -> Vec<AccountInfo> {
    store().lock().unwrap().saved.iter().map(|s| s.account.clone()).collect()
}

/// Sign every account out of this device.
pub fn clear() {
    let mut s = store().lock().unwrap();
    *s = Store::default();
    let _ = std::fs::remove_file(path());
    let _ = std::fs::remove_file(config_dir().join("oauth.json.tmp"));
}

/// Make the `index`th of [`other_accounts`] the active one; returns its details.
pub fn switch_to(index: usize) -> Option<AccountInfo> {
    let mut s = store().lock().unwrap();
    if index >= s.saved.len() {
        return None;
    }
    let next = s.saved.remove(index);
    let info = next.account.clone();
    make_active(&mut s, next);
    let _ = persist(&s);
    Some(info)
}

#[derive(Clone, Debug)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub interval: u64,
    pub expires_in: u64,
}

impl DeviceCode {
    /// The activation page with the code filled in.
    pub fn sign_in_url(&self) -> String {
        sign_in_url(&self.user_code)
    }

    /// Where to enter the code by hand, for another device.
    pub const fn manual_url() -> &'static str {
        "youtube.com/activate"
    }
}

fn make_device_id() -> String {
    let mut h = RandomState::new().build_hasher();
    h.write_u64(std::process::id() as u64);
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    let a = h.finish();
    let mut h = RandomState::new().build_hasher();
    h.write_u64(a);
    h.write_u64(now() as u64);
    let b = h.finish();
    format!("{a:016x}{b:016x}")
}

/// Percent-encode like a query value (unreserved bytes kept as they are).
fn encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn sign_in_url(user_code: &str) -> String {
    format!("{ACTIVATE_URL}?user_code={}", encode_query(user_code))
}

fn post_json_status(url: &str, body: &Value) -> Result<(u16, Value), String> {
    let req = crate::backend::http::agent().post(url).set("User-Agent", TV_UA);
    match req.send_json(body.clone()) {
        Ok(resp) => {
            let status = resp.status();
            let v = resp.into_json().map_err(|e| e.to_string())?;
            Ok((status, v))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let v = resp.into_json().unwrap_or(Value::Null);
            Ok((code, v))
        }
        Err(e) => Err(e.to_string()),
    }
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Step 1: get a code for the user to approve at youtube.com/activate.
pub fn start_login() -> Result<DeviceCode, String> {
    let (_, v) = post_json_status(
        "https://www.youtube.com/o/oauth2/device/code",
        &json!({ "client_id": CLIENT_ID, "scope": SCOPE, "device_id": make_device_id(), "device_model": "ytlr::" }),
    )?;
    Ok(DeviceCode {
        device_code: str_field(&v, "device_code").ok_or("no device code")?.to_string(),
        user_code: str_field(&v, "user_code").ok_or("no user code")?.to_string(),
        interval: v.get("interval").and_then(Value::as_u64).unwrap_or(5),
        expires_in: v.get("expires_in").and_then(Value::as_u64).unwrap_or(1800),
    })
}

pub enum PollResult {
    Pending,
    SlowDown,
    Approved(LoginGrant),
}

pub struct LoginGrant {
    stored: Stored,
}

impl LoginGrant {
    /// Make this account the active one (the previous active account stays saved).
    pub fn activate(self) -> AccountInfo {
        let mut s = store().lock().unwrap();
        let info = self.stored.account.clone();
        make_active(&mut s, self.stored);
        if let Err(e) = persist(&s) {
            eprintln!("gputube: oauth: {e}");
        }
        info
    }
}

/// Step 2: poll until the user has approved the code.
pub fn poll_login(dc: &DeviceCode) -> Result<PollResult, String> {
    let (_, v) = post_json_status(
        "https://www.youtube.com/o/oauth2/token",
        &json!({
            "client_id": CLIENT_ID, "client_secret": CLIENT_SECRET, "code": dc.device_code,
            "grant_type": "http://oauth.net/grant_type/device/1.0"
        }),
    )?;
    if let Some(err) = str_field(&v, "error") {
        return match err {
            "authorization_pending" => Ok(PollResult::Pending),
            "slow_down" => Ok(PollResult::SlowDown),
            "expired_token" => Err("The code expired. Try again.".into()),
            "access_denied" => Err("Sign-in was cancelled.".into()),
            e => Err(format!("Sign-in failed: {e}")),
        };
    }
    let access = str_field(&v, "access_token").ok_or("no access token")?.to_string();
    let refresh = str_field(&v, "refresh_token").ok_or("Sign-in failed: no refresh token")?.to_string();
    let expires = v.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
    let account = fetch_account(&access).unwrap_or_else(|_| AccountInfo { name: "YouTube account".into(), ..Default::default() });
    Ok(PollResult::Approved(LoginGrant {
        stored: Stored { access_token: access, refresh_token: refresh, expires_at: now() + expires - 60, account },
    }))
}

fn text(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return (!s.is_empty()).then(|| s.to_string());
    }
    for key in ["simpleText", "content", "text"] {
        if let Some(s) = v.get(key).and_then(text) {
            return Some(s);
        }
    }
    let runs = v.get("runs")?.as_array()?;
    let s: String = runs.iter().filter_map(|r| r.get("text").and_then(Value::as_str)).collect();
    (!s.is_empty()).then_some(s)
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) {
                return Some(x);
            }
            m.values().find_map(|v| find_key(v, key))
        }
        Value::Array(a) => a.iter().find_map(|v| find_key(v, key)),
        _ => None,
    }
}

fn account_info_from(r: &Value) -> AccountInfo {
    let item = find_key(r, "accountItem").or_else(|| find_key(r, "accountItemRenderer")).unwrap_or(r);
    let name = item.get("accountName").and_then(text).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "YouTube account".into());
    let handle = item.get("channelHandle").and_then(text).filter(|s| !s.trim().is_empty());
    let avatar = item
        .get("accountPhoto")
        .or_else(|| item.get("avatar"))
        .and_then(|p| p.get("thumbnails"))
        .and_then(Value::as_array)
        .and_then(|a| a.last())
        .and_then(|t| t.get("url"))
        .and_then(Value::as_str)
        .map(|u| if u.starts_with("//") { format!("https:{u}") } else { u.to_string() });
    AccountInfo { name, handle, avatar }
}

fn fetch_account(token: &str) -> Result<AccountInfo, String> {
    let r = tv_call_with(token, "account/accounts_list", json!({ "accountReadMask": { "returnOwner": true } }))?;
    Ok(account_info_from(&r))
}

/// Check the active login with YouTube and return the account's details.
pub fn fetch_me() -> Result<AccountInfo, String> {
    let cur = store().lock().unwrap().active.clone().ok_or_else(|| "not signed in".to_string())?;
    let r = tv_call("account/accounts_list", json!({ "accountReadMask": { "returnOwner": true } }))?;
    let info = account_info_from(&r);
    let mut s = store().lock().unwrap();
    if s.active.as_ref().is_some_and(|a| a.refresh_token == cur.refresh_token) {
        if let Some(a) = s.active.as_mut() {
            a.account = info.clone();
            let _ = persist(&s);
        }
    }
    Ok(info)
}

/// Login credentials for the web player (youtubei.js): the saved access/refresh tokens and
/// expiry, so its signed-in requests skip YouTube's anonymous "not a bot" check and can play as
/// the account. Read without a network refresh here (this runs on the UI thread); youtubei.js
/// refreshes an expired token through the local proxy. Never logged.
pub fn web_credentials() -> Option<Value> {
    let s = store().lock().unwrap();
    let a = s.active.as_ref()?;
    if a.access_token.is_empty() || a.refresh_token.is_empty() {
        return None;
    }
    Some(json!({
        "access_token": a.access_token,
        "refresh_token": a.refresh_token,
        "expires_at": a.expires_at,
        "client": { "client_id": CLIENT_ID, "client_secret": CLIENT_SECRET },
    }))
}

/// A valid access token, refreshed when needed.
pub fn access_token() -> Option<String> {
    let cur = store().lock().unwrap().active.clone()?;
    if cur.refresh_token.is_empty() {
        return None;
    }
    if cur.expires_at > now() + 5 && !cur.access_token.is_empty() {
        return Some(cur.access_token);
    }
    refresh(cur)
}

fn refresh(cur: Stored) -> Option<String> {
    let (status, v) = post_json_status(
        "https://www.youtube.com/o/oauth2/token",
        &json!({
            "client_id": CLIENT_ID, "client_secret": CLIENT_SECRET,
            "refresh_token": cur.refresh_token, "grant_type": "refresh_token"
        }),
    )
    .ok()?;
    if let Some(tok) = str_field(&v, "access_token") {
        let exp = v.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
        let mut s = store().lock().unwrap();
        if s.active.as_ref().is_some_and(|a| a.refresh_token == cur.refresh_token) {
            if let Some(a) = s.active.as_mut() {
                a.access_token = tok.to_string();
                a.expires_at = now() + exp - 60;
            }
            let _ = persist(&s);
        }
        return Some(tok.to_string());
    }
    if status == 400 || status == 401 {
        let mut s = store().lock().unwrap();
        if s.active.as_ref().is_some_and(|a| a.refresh_token == cur.refresh_token) {
            s.active = None;
            s.normalize();
            let _ = persist(&s);
        }
    }
    None
}

fn tv_call_with(token: &str, endpoint: &str, mut body: Value) -> Result<Value, String> {
    body["context"] = json!({ "client": { "clientName": "TVHTML5", "clientVersion": TV_VERSION, "hl": "en" } });
    let auth = format!("Bearer {token}");
    let req = crate::backend::http::agent()
        .post(&format!("{ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false"))
        .set("User-Agent", TV_UA)
        .set("Authorization", &auth)
        .set("X-YouTube-Client-Name", "7")
        .set("X-YouTube-Client-Version", TV_VERSION)
        .set("Origin", ORIGIN);
    match req.send_json(body) {
        Ok(resp) => resp.into_json().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(401 | 403, _)) => Err(SIGNED_OUT.to_string()),
        Err(ureq::Error::Status(code, _)) => Err(format!("YouTube refused ({code})")),
        Err(e) => Err(e.to_string()),
    }
}

/// An authorized call to the TV Innertube client.
pub fn tv_call(endpoint: &str, body: Value) -> Result<Value, String> {
    let token = access_token().ok_or_else(|| SIGNED_OUT.to_string())?;
    match tv_call_with(&token, endpoint, body.clone()) {
        Err(e) if e == SIGNED_OUT => {
            // An access token can be refused before its expiry; try the refresh token once.
            let cur = store().lock().unwrap().active.clone();
            let Some(fresh) = cur.and_then(refresh) else { return Err(e) };
            tv_call_with(&fresh, endpoint, body)
        }
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_url_carries_the_code() {
        assert_eq!(sign_in_url("HDZ-QKX-JSMD"), "https://www.youtube.com/activate?user_code=HDZ-QKX-JSMD");
        assert_eq!(sign_in_url("A&B C"), "https://www.youtube.com/activate?user_code=A%26B+C");
        assert_eq!(DeviceCode::manual_url(), "youtube.com/activate");
    }

    #[test]
    fn moving_accounts_keeps_the_previous_one_saved() {
        let account = |handle: &str, refresh: &str| Stored {
            refresh_token: refresh.into(),
            account: AccountInfo { name: handle.into(), handle: Some(handle.into()), avatar: None },
            ..Default::default()
        };
        let mut s = Store { active: Some(account("@a", "r1")), saved: vec![] };
        make_active(&mut s, account("@b", "r2"));
        assert_eq!(s.active.as_ref().unwrap().account.name, "@b");
        assert_eq!(s.saved.len(), 1);
        assert_eq!(s.saved[0].account.name, "@a");
        // Signing in with the same account again replaces it, keeping the other saved.
        make_active(&mut s, account("@a", "r1b"));
        assert_eq!(s.active.as_ref().unwrap().account.name, "@a");
        assert_eq!(s.saved.len(), 1);
        assert_eq!(s.saved[0].account.name, "@b");
    }

    #[test]
    fn account_details_are_found_in_the_tv_answer() {
        let r = json!({ "contents": [{ "accountItemRenderer": {
            "accountName": { "runs": [{ "text": "Jane" }] },
            "channelHandle": { "simpleText": "@jane" },
            "accountPhoto": { "thumbnails": [{ "url": "//example/a.jpg" }] }
        }}]});
        let item = find_key(&r, "accountItemRenderer").unwrap();
        assert_eq!(item.get("accountName").and_then(text).as_deref(), Some("Jane"));
        assert_eq!(item.get("channelHandle").and_then(text).as_deref(), Some("@jane"));
    }
}
