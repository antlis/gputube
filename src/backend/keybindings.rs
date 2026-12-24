//! Configurable keybindings (~/.config/gputube/keybindings.json). Missing file/keys = defaults.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyBindings {
    pub normal: BTreeMap<String, String>,
    pub vim: BTreeMap<String, String>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        let normal = [
            ("play_pause", "space"),
            ("play_pause_alt", "k"),
            ("seek_back_5", "left"),
            ("seek_forward_5", "right"),
            ("seek_back_10", "j"),
            ("seek_forward_10", "l"),
            ("fullscreen", "f"),
            ("mute", "m"),
            ("subtitles", "v"),
            ("cast", "t"),
            ("volume_up", "up"),
            ("volume_up_alt", "="),
            ("volume_down", "down"),
            ("volume_down_alt", "-"),
            ("player_full", "E"),
            ("lower_full", "e"),
            ("right_column", "B"),
            ("left_column", "b"),
            ("cinematic", "z"),
            ("tab_prev", "["),
            ("tab_next", "]"),
            ("copy_link_time", "C"),
            ("copy_link", "c"),
            ("open_browser", "o"),
            ("watch_later", "w"),
            ("next", "n"),
            ("prev", "p"),
            ("search", "/"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let vim = [
            ("play_pause", "space"),
            ("seek_back_5", "left"),
            ("seek_forward_5", "right"),
            ("seek_back_10", ","),
            ("seek_forward_10", "."),
            ("fullscreen", "f"),
            ("mute", "m"),
            ("subtitles", "v"),
            ("cast", "t"),
            ("volume_up", "+"),
            ("volume_up_alt", "="),
            ("volume_down", "-"),
            ("next", "n"),
            ("prev", "p"),
            ("copy_link", "y y"),
            ("copy_link_time", "y t"),
            ("open_browser", "o"),
            ("watch_later", "w"),
            ("move_down", "j"),
            ("move_up", "k"),
            ("page_down", "C-d"),
            ("page_up", "C-u"),
            ("filter", "C-f"),
            ("go_first", "g g"),
            ("go_last", "G"),
            ("open", "enter"),
            ("open_alt", "l"),
            ("back", "h"),
            ("tab_prev", "H"),
            ("tab_next", "L"),
            ("enqueue", "x"),
            ("hints", "F"),
            ("player_full", "E"),
            ("lower_full", "e"),
            ("right_column", "B"),
            ("left_column", "b"),
            ("cinematic", "z"),
            ("list_tab_prev", "["),
            ("list_tab_next", "]"),
            ("search", "/"),
            ("resize_left_grow", "C-w >"),
            ("resize_left_shrink", "C-w <"),
            ("resize_player_grow", "C-w +"),
            ("resize_player_shrink", "C-w -"),
            ("resize_reset", "C-w ="),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        Self { normal, vim }
    }
}

impl KeyBindings {
    pub fn load() -> Self {
        let path = super::store::config_dir().join("keybindings.json");
        let mut keys = Self::default();
        let Ok(text) = std::fs::read_to_string(&path) else { return keys };
        let Ok(file) = serde_json::from_str::<Self>(&text) else {
            eprintln!("{}: invalid keybindings", path.display());
            return keys;
        };
        // Merge: only override actions that exist in defaults (unknown names ignored).
        for (k, v) in file.normal {
            if keys.normal.contains_key(&k) {
                keys.normal.insert(k, v);
            }
        }
        for (k, v) in file.vim {
            if keys.vim.contains_key(&k) {
                keys.vim.insert(k, v);
            }
        }
        keys
    }

    /// Normal-mode key spec for a key event (no ctrl/alt/platform; those are handled separately).
    pub fn normal_spec(key: &str, key_char: Option<&str>, shift: bool) -> String {
        if shift {
            if let Some(c) = key_char {
                if c.len() == 1 && c.chars().next().is_some_and(|ch| ch.is_ascii_graphic()) {
                    return c.to_string();
                }
            }
            return format!("shift+{key}");
        }
        key.to_string()
    }

    /// The configured normal-mode action for this key, if any.
    pub fn normal_action(&self, key: &str, key_char: Option<&str>, shift: bool) -> Option<&str> {
        let spec = Self::normal_spec(key, key_char, shift);
        let alt = if shift { format!("shift+{}", key.to_lowercase()) } else { String::new() };
        self.normal
            .iter()
            .find(|(_, v)| {
                let b = v.as_str();
                b == spec || (!alt.is_empty() && b.eq_ignore_ascii_case(&alt))
            })
            .map(|(a, _)| a.as_str())
    }

    /// Vim action for a token (single key or "C-x" form produced by vim_key).
    pub fn vim_action(&self, token: &str) -> Option<&str> {
        self.vim.iter().find(|(_, v)| v.as_str() == token).map(|(a, _)| a.as_str())
    }

    /// Vim action for a two-key chord ("g g", "y y", "y t").
    pub fn vim_chord_action(&self, prefix: &str, token: &str) -> Option<&str> {
        let chord = format!("{prefix} {token}");
        self.vim.iter().find(|(_, v)| v.as_str() == chord).map(|(a, _)| a.as_str())
    }

    /// Vim action for a C-w chord ("C-w >", "C-w <", ...).
    pub fn vim_w_action(&self, token: &str) -> Option<&str> {
        self.vim_chord_action("C-w", token)
    }

    pub fn vim_cheatsheet_items(&self) -> Vec<(String, &'static str)> {
        let g = |a: &str| self.vim.get(a).cloned().unwrap_or_default();
        let p = |a: &str, b: &str| format!("{} / {}", g(a), g(b));
        vec![
            (g("play_pause"), "Play / pause"),
            (p("seek_back_5", "seek_forward_5"), "Back / forward 5 seconds"),
            (p("seek_back_10", "seek_forward_10"), "Back / forward 10 seconds"),
            (g("fullscreen"), "Fullscreen (Esc or f to leave)"),
            (g("mute"), "Mute"),
            (g("subtitles"), "Subtitles on / off"),
            (g("cast"), "Cast the video to the first cast target (config.toml)"),
            (p("volume_up", "volume_down"), "Volume up / down 5%"),
            (p("next", "prev"), "Next / previous video"),
            (g("copy_link"), "Copy the video's link"),
            (g("copy_link_time"), "Copy the link at the current time"),
            (g("open_browser"), "Open the video in your browser"),
            (g("watch_later"), "Add the video to Watch later"),
            ("Click / Double-click".into(), "Pause / fullscreen (on the video)"),
            (p("move_down", "move_up"), "Move down / up the list"),
            (format!("{} / {}", g("go_first"), g("go_last")), "First / last item"),
            (p("page_down", "page_up"), "Move 10 down / up"),
            (p("open", "open_alt"), "Open or play"),
            (format!("{} / Backspace", g("back")), "Back"),
            (p("tab_prev", "tab_next"), "Previous / next tab"),
            (g("enqueue"), "Add the selected video to Up next"),
            (g("hints"), "Click hints: type the label to click"),
            ("Alt+← / Alt+→".into(), "Back / forward through the videos you played"),
            (g("lower_full"), "Lower pane full height, and back"),
            (g("player_full"), "Player full height (hide the lower pane), and back"),
            (g("cinematic"), "Cinematic viewing mode, and back to the previous layout"),
            (p("list_tab_prev", "list_tab_next"), "Previous / next tab (header tabs, then the lower pane's)"),
            ("1 - 9".into(), "Switch tab, in the order shown: header tabs, then the lower pane's"),
            ("Tab / ⇧Tab".into(), "Move the focus ring (Enter or Space presses, Esc clears)"),
            (g("left_column"), "Hide or show the left column"),
            (g("right_column"), "Hide or show the right column"),
            (
                format!("{} / {} / {} / {} / {}", g("resize_left_grow"), g("resize_left_shrink"), g("resize_player_grow"), g("resize_player_shrink"), g("resize_reset")),
                "Resize columns and player split ( = resets)",
            ),
            (g("search"), "Search (a pasted YouTube link plays)"),
            ("Ctrl+K".into(), "Quick jump: channels, playlists, videos, settings and commands"),
            ("Ctrl+T".into(), "New workspace tab"),
            ("Ctrl+Shift+T".into(), "Reopen closed workspace tab"),
            ("Ctrl+W / Ctrl+Shift+W".into(), "Close workspace tab (Ctrl+Shift+W in Vim mode)"),
            ("Ctrl+Tab / Ctrl+Shift+Tab".into(), "Next / previous workspace tab"),
            ("Ctrl+1 - 9".into(), "Switch workspace tab"),
            ("Ctrl-v".into(), "Play the YouTube link on the clipboard"),
            (g("filter"), "Filter the list (channels, videos, history)"),
            ("?".into(), "Show these shortcuts"),
            ("Esc".into(), "Cancel / close / back"),
        ]
    }

    pub fn normal_cheatsheet_items(&self) -> Vec<(String, &'static str)> {
        let g = |a: &str| self.normal.get(a).cloned().unwrap_or_default();
        let p = |a: &str, b: &str| format!("{} / {}", g(a), g(b));
        vec![
            (p("play_pause", "play_pause_alt"), "Play / pause"),
            (p("seek_back_5", "seek_forward_5"), "Back / forward 5 seconds"),
            (p("seek_back_10", "seek_forward_10"), "Back / forward 10 seconds"),
            (g("fullscreen"), "Fullscreen (Esc or f to leave)"),
            (g("mute"), "Mute"),
            (g("subtitles"), "Subtitles on / off"),
            (g("cast"), "Cast the video to the first cast target (config.toml)"),
            (p("volume_up", "volume_down"), "Volume up / down 5%"),
            (p("next", "prev"), "Next / previous video"),
            (g("copy_link"), "Copy the video's link"),
            (g("copy_link_time"), "Copy the link at the current time"),
            (g("open_browser"), "Open the video in your browser"),
            (g("watch_later"), "Add the video to Watch later"),
            ("Click / Double-click".into(), "Pause / fullscreen (on the video)"),
            ("Alt+← / Alt+→".into(), "Back / forward through the videos you played"),
            (g("lower_full"), "Lower pane full height, and back"),
            (g("player_full"), "Player full height (hide the lower pane), and back"),
            (g("cinematic"), "Cinematic viewing mode, and back to the previous layout"),
            (p("tab_prev", "tab_next"), "Previous / next tab (header tabs, then the lower pane's)"),
            ("1 - 9".into(), "Switch tab, in the order shown: header tabs, then the lower pane's"),
            ("Tab / ⇧Tab".into(), "Move the focus ring (Enter or Space presses, Esc clears)"),
            (g("left_column"), "Hide or show the left column"),
            (g("right_column"), "Hide or show the right column"),
            (g("search"), "Search (a pasted YouTube link plays)"),
            ("Ctrl+K".into(), "Quick jump: channels, playlists, videos, settings and commands"),
            ("Ctrl+T".into(), "New workspace tab"),
            ("Ctrl+Shift+T".into(), "Reopen closed workspace tab"),
            ("Ctrl+W / Ctrl+Shift+W".into(), "Close workspace tab (Ctrl+Shift+W in Vim mode)"),
            ("Ctrl+Tab / Ctrl+Shift+Tab".into(), "Next / previous workspace tab"),
            ("Ctrl+1 - 9".into(), "Switch workspace tab"),
            ("Ctrl-v".into(), "Play the YouTube link on the clipboard"),
            ("Ctrl-f".into(), "Filter the list (channels, videos, history)"),
            ("?".into(), "Show these shortcuts"),
            ("Esc".into(), "Close the playlist picker, or go back from a channel"),
            ("Esc".into(), "Close this sheet"),
        ]
    }
}
