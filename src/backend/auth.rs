//! How the app signs in to YouTube: a browser session (yt-dlp reads the profile's
//! cookies) or an imported cookies.txt. The Connect panel only ever offers these two
//! choices — cookie values themselves never appear in the interface.

use crate::backend::store::config_dir;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where the login comes from. `resolve` picks the winner: config.toml (hand-edited,
/// deliberate) over the app's own auth.json. `Browser` keeps the raw yt-dlp spec, so
/// hand-edited values like "firefox:/path/to/profile" still round-trip. What lands in
/// auth.json is e.g. {"type":"browser","value":"firefox"}.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Auth {
    #[default]
    None,
    /// Signed in with Google's TV device flow (tokens live in oauth.json).
    Device,
    Browser(String),
    CookiesFile(PathBuf),
}

/// The browsers the Connect panel offers: display name, yt-dlp's `--cookies-from-browser`
/// value, and the executables looked up in PATH to detect them.
pub const BROWSERS: [(&str, &str, &[&str]); 5] = [
    ("Firefox", "firefox", &["firefox", "firefox-bin"]),
    ("Chrome", "chrome", &["google-chrome", "google-chrome-stable", "chrome"]),
    ("Chromium", "chromium", &["chromium", "chromium-browser"]),
    (
        "Brave",
        "brave",
        &["brave-browser", "brave-browser-beta", "brave-browser-dev", "brave-browser-nightly", "brave"],
    ),
    ("Edge", "edge", &["microsoft-edge", "microsoft-edge-stable", "msedge"]),
];

/// Where a Chromium-family browser keeps its profiles, stable channel first: yt-dlp only
/// knows the stable folder, so the others are found here and passed explicitly
/// (see `resolved_spec`). Relative to %LOCALAPPDATA% / $XDG_CONFIG_HOME.
#[cfg(windows)]
const BROWSER_DATA_DIRS: [(&str, &[&str]); 4] = [
    ("chrome", &["Google\\Chrome", "Google\\Chrome Beta", "Google\\Chrome Dev", "Google\\Chrome SxS"]),
    ("chromium", &["Chromium"]),
    (
        "brave",
        &[
            "BraveSoftware\\Brave-Browser",
            "BraveSoftware\\Brave-Browser-Beta",
            "BraveSoftware\\Brave-Browser-Dev",
            "BraveSoftware\\Brave-Browser-Nightly",
        ],
    ),
    ("edge", &["Microsoft\\Edge", "Microsoft\\Edge Beta", "Microsoft\\Edge Dev", "Microsoft\\Edge SxS"]),
];

#[cfg(not(windows))]
const BROWSER_DATA_DIRS: [(&str, &[&str]); 4] = [
    ("chrome", &["google-chrome", "google-chrome-beta", "google-chrome-unstable"]),
    ("chromium", &["chromium"]),
    (
        "brave",
        &[
            "BraveSoftware/Brave-Browser",
            "BraveSoftware/Brave-Browser-Beta",
            "BraveSoftware/Brave-Browser-Dev",
            "BraveSoftware/Brave-Browser-Nightly",
        ],
    ),
    ("edge", &["microsoft-edge", "microsoft-edge-beta", "microsoft-edge-dev"]),
];

/// Where Windows installs browsers by default; they are not on PATH.
#[cfg(windows)]
const WINDOWS_BROWSER_PATHS: [(&str, &[&str]); 5] = [
    ("firefox", &["Mozilla Firefox\\firefox.exe"]),
    ("chrome", &["Google\\Chrome\\Application\\chrome.exe"]),
    ("chromium", &["Chromium\\Application\\chrome.exe"]),
    (
        "brave",
        &[
            "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
            "BraveSoftware\\Brave-Browser-Beta\\Application\\brave.exe",
            "BraveSoftware\\Brave-Browser-Dev\\Application\\brave.exe",
            "BraveSoftware\\Brave-Browser-Nightly\\Application\\brave.exe",
        ],
    ),
    ("edge", &["Microsoft\\Edge\\Application\\msedge.exe"]),
];

impl Auth {
    /// The browser part of a yt-dlp spec ("firefox:/path" → "firefox",
    /// "brave+gnomekeyring" → "brave").
    fn browser_name(spec: &str) -> &str {
        spec.split([':', '+']).next().unwrap_or(spec)
    }

    /// The programs that open the configured browser (to send the user to YouTube's sign-in in the
    /// browser the login is read from). Empty for a cookies file or a profile given by path
    /// ("firefox:/path"), where which browser it is can't be told: the system's default opens it.
    pub fn browser_programs(&self) -> &'static [&'static str] {
        match self {
            Auth::Browser(spec) if !spec.contains(':') => Self::programs_for(spec).unwrap_or(&[]),
            _ => &[],
        }
    }

    fn programs_for(spec: &str) -> Option<&'static [&'static str]> {
        let name = Self::browser_name(spec);
        BROWSERS.iter().find(|(_, yt_dlp, _)| *yt_dlp == name).map(|(_, _, programs)| *programs)
    }

    /// config.toml's `cookies_file` / `cookies_from_browser` first, then auth.json.
    pub fn resolve(cookies_file: Option<String>, cookies_from_browser: Option<String>) -> Auth {
        match (cookies_file, cookies_from_browser) {
            (Some(f), _) => Auth::CookiesFile(PathBuf::from(f)),
            (None, Some(b)) => Auth::Browser(b),
            _ => Auth::load(),
        }
    }

    /// yt-dlp's `--cookies` / `--cookies-from-browser` arguments; empty when not connected.
    pub fn cookie_args(&self) -> Vec<String> {
        match self {
            Auth::CookiesFile(p) => vec!["--cookies".into(), p.display().to_string()],
            Auth::Browser(spec) => vec!["--cookies-from-browser".into(), Self::resolved_spec(spec)],
            Auth::Device | Auth::None => vec![],
        }
    }

    /// The spec to actually hand yt-dlp. A browser's beta/dev/nightly channel keeps its
    /// cookie database in a folder yt-dlp does not know, so the profile path is passed
    /// explicitly; the stable channel is where yt-dlp looks already, and a spec that
    /// names its own profile ("firefox:/path") is used as it is.
    pub fn resolved_spec(spec: &str) -> String {
        if spec.contains(':') {
            return spec.to_string();
        }
        let (key, keyring) = match spec.split_once('+') {
            Some((key, keyring)) => (key, format!("+{keyring}")),
            None => (spec, String::new()),
        };
        let roots = data_roots(key);
        let Some((i, profile)) = roots
            .iter()
            .enumerate()
            .find_map(|(i, root)| profile_with_cookies(root).map(|p| (i, p)))
        else {
            return spec.to_string();
        };
        // Index 0 is the stable channel's folder, which yt-dlp reads by default.
        if i == 0 {
            return spec.to_string();
        }
        format!("{key}{keyring}:{}", profile.display())
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Auth::None)
    }

    /// Short label for the active login, shown in Settings → Account.
    pub fn login_kind(&self) -> Option<String> {
        match self {
            Auth::Device => Some("Innertube · Google TV".into()),
            Auth::Browser(_) => Some(format!("Browser cookies · {}", self.source_label().unwrap_or_default())),
            Auth::CookiesFile(_) => Some("Cookies file".into()),
            Auth::None => None,
        }
    }

    /// What to show after "Connected via …": the browser's display name, or the
    /// cookies file's path.
    pub fn source_label(&self) -> Option<String> {
        match self {
            Auth::Device => Some("Google account".into()),
            Auth::Browser(spec) => Some(
                BROWSERS
                    .iter()
                    .find(|(_, s, _)| *s == Self::browser_name(spec))
                    .map_or_else(|| spec.clone(), |(name, ..)| (*name).to_string()),
            ),
            Auth::CookiesFile(p) => Some(p.display().to_string()),
            Auth::None => None,
        }
    }

    /// The default browser's yt-dlp spec: $XDG_DEFAULT_BROWSER, then `xdg-settings`
    /// (both normally give a desktop file id like "firefox.desktop").
    pub fn default_browser() -> Option<&'static str> {
        let raw = crate::platform::desktop::default_browser_id()?;
        let id = raw.strip_suffix(".desktop").unwrap_or(&raw).to_ascii_lowercase();
        // Desktop ids are usually just the executable name ("google-chrome.desktop").
        BROWSERS.iter().find(|(_, _, bins)| bins.iter().any(|b| *b == id)).map(|(_, spec, _)| *spec)
    }

    /// Executables to try for this browser: its names on PATH, plus the standard Windows
    /// install locations (browsers there are not on PATH).
    fn browser_path_candidates(spec: &str) -> Vec<PathBuf> {
        let name = Self::browser_name(spec);
        let Some(bins) = Self::programs_for(spec) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = bins
            .iter()
            .map(|b| PathBuf::from(if cfg!(windows) { format!("{b}.exe") } else { (*b).to_string() }))
            .collect();
        #[cfg(windows)]
        {
            let relative = WINDOWS_BROWSER_PATHS.iter().find(|(s, _)| *s == name).map_or(&[][..], |(_, p)| *p);
            for base in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(dir) = std::env::var_os(base) {
                    for path in relative {
                        paths.push(PathBuf::from(&dir).join(path));
                    }
                }
            }
        }
        paths
    }

    /// Executables to open for the configured browser; empty for a profile given by path,
    /// where which browser it is can't be told.
    pub fn browser_executables(&self) -> Vec<PathBuf> {
        match self {
            Auth::Browser(spec) if !spec.contains(':') => Self::browser_path_candidates(spec),
            _ => Vec::new(),
        }
    }

    /// Is this browser installed and detectable? (Used to mark detected browsers and to
    /// fall back when no usable default was found.)
    pub fn installed(spec: &str) -> bool {
        #[cfg(windows)]
        {
            Self::browser_path_candidates(spec).iter().any(|p| p.exists())
        }
        #[cfg(not(windows))]
        {
            let Some(bins) = Self::programs_for(spec) else {
                return false;
            };
            std::env::var_os("PATH")
                .map(|path| std::env::split_paths(&path).any(|dir| bins.iter().any(|b| dir.join(b).is_file())))
                .unwrap_or(false)
        }
    }

    fn path() -> PathBuf {
        config_dir().join("auth.json")
    }

    /// The app's private copy of an imported cookies.txt (0600).
    pub fn imported_cookies_path() -> PathBuf {
        config_dir().join("cookies.txt")
    }

    pub fn load() -> Auth {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config_dir());
        if let Auth::None = self {
            Self::clear();
        } else if let Ok(json) = serde_json::to_vec(self) {
            let _ = std::fs::write(Self::path(), json);
        }
    }

    /// Forget the app-managed login: auth.json plus our imported copy of cookies.txt
    /// (never the user's original file — the copy lives in our config dir).
    pub fn clear() {
        let _ = std::fs::remove_file(Self::path());
        let _ = std::fs::remove_file(Self::imported_cookies_path());
        crate::backend::oauth::clear();
    }
}

/// The browser's profile folders, stable channel first; empty for browsers yt-dlp finds
/// on its own (Firefox) and unknown specs.
fn data_roots(key: &str) -> Vec<PathBuf> {
    let Some((_, names)) = BROWSER_DATA_DIRS.iter().find(|(k, _)| *k == key) else {
        return Vec::new();
    };
    let base = if cfg!(windows) { dirs::data_local_dir() } else { dirs::config_dir() };
    let Some(base) = base else { return Vec::new() };
    names
        .iter()
        .map(|d| {
            let root = base.join(d);
            if cfg!(windows) { root.join("User Data") } else { root }
        })
        .collect()
}

/// The profile folder yt-dlp should read: `Default` when it holds the cookie database
/// (Chromium keeps it in `Network/` these days), else the first `Profile N` that does.
fn profile_with_cookies(root: &Path) -> Option<PathBuf> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n == "Default" || n.starts_with("Profile "))
        .collect();
    names.sort_by_key(|n| (n != "Default", n.clone()));
    names
        .into_iter()
        .map(|n| root.join(n))
        .find(|p| p.join("Network/Cookies").is_file() || p.join("Cookies").is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_configured_browser_opens_the_sign_in() {
        assert_eq!(
            Auth::Browser("brave+gnomekeyring".into()).browser_programs(),
            &["brave-browser", "brave-browser-beta", "brave-browser-dev", "brave-browser-nightly", "brave"]
        );
        assert_eq!(Auth::Browser("firefox".into()).browser_programs(), &["firefox", "firefox-bin"]);
        // A profile by path could be any Firefox-based browser (Zen, LibreWolf): the default opens it.
        assert!(Auth::Browser("firefox:/home/x/.config/zen/profile".into()).browser_programs().is_empty());
        assert!(Auth::Browser("vivaldi".into()).browser_programs().is_empty());
        assert!(Auth::None.browser_programs().is_empty());
        assert!(Auth::CookiesFile("/tmp/c.txt".into()).browser_programs().is_empty());
    }

    #[test]
    fn browser_executables_follow_the_configured_browser() {
        let brave = Auth::Browser("brave+gnomekeyring".into()).browser_executables();
        assert!(brave.iter().any(|p| p.to_string_lossy().contains("brave")));
        assert!(Auth::Browser("firefox:/tmp/profile".into()).browser_executables().is_empty());
    }

    #[test]
    fn login_kind_names_cookie_and_innertube_logins() {
        assert_eq!(Auth::None.login_kind(), None);
        assert_eq!(Auth::Device.login_kind().as_deref(), Some("Innertube · Google TV"));
        assert_eq!(Auth::Browser("brave".into()).login_kind().as_deref(), Some("Browser cookies · Brave"));
        assert_eq!(Auth::CookiesFile("/tmp/c.txt".into()).login_kind().as_deref(), Some("Cookies file"));
    }

    #[test]
    fn the_profile_with_the_cookie_database_is_found_in_a_channel_folder() {
        let root = std::env::temp_dir().join(format!("gputube-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Profile 1/Network")).unwrap();
        std::fs::write(root.join("Profile 1/Network/Cookies"), "").unwrap();
        // A Default without the database is skipped in favour of the profile that has it.
        assert_eq!(profile_with_cookies(&root), Some(root.join("Profile 1")));
        std::fs::create_dir_all(root.join("Default/Network")).unwrap();
        std::fs::write(root.join("Default/Network/Cookies"), "").unwrap();
        assert_eq!(profile_with_cookies(&root), Some(root.join("Default")));
        assert_eq!(profile_with_cookies(&root.join("missing")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_explicit_profile_or_unknown_browser_is_left_alone() {
        assert_eq!(Auth::resolved_spec("firefox:/home/x/zen/profile"), "firefox:/home/x/zen/profile");
        assert_eq!(Auth::resolved_spec("firefox"), "firefox");
        assert_eq!(Auth::resolved_spec("vivaldi"), "vivaldi");
    }
}
