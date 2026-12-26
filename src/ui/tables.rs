use crate::backend::store::Settings;

/// Settings page toggles: label, hint, field.
pub(crate) type Toggle = (&'static str, &'static str, fn(&mut Settings) -> &mut bool);

pub(crate) const TOGGLES: &[Toggle] = &[
    ("Subscriptions", "Your subscribed channels", |s| &mut s.subscriptions),
    ("Playlists", "Watch later, Liked and your playlists", |s| &mut s.playlists),
    ("History", "What you watched, on YouTube or this device", |s| &mut s.history),
    ("Local only", "Keep subscriptions, playlists and history on this device; don't sync or write them to YouTube", |s| &mut s.local_only),
    ("Tab counters", "Counts next to the Subscriptions, Playlists and History tabs", |s| &mut s.tab_counts),
    ("Chapters", "In this video button in the player controls (Chapters and Transcript tabs) for videos that have chapters", |s| &mut s.chapters),
    ("Description", "Description tab under the player, loaded when you open it", |s| &mut s.description),
    ("Transcript", "Transcript tab in the In this video menu: the captions as text, searchable; click a line to jump there", |s| &mut s.transcript),
    ("Comments", "Comments tab under the player, loaded when you open it", |s| &mut s.comments),
    ("Downloads tab", "Videos you downloaded, played from the file (also offline); shows once there is one", |s| &mut s.downloads_tab),
    ("Watch later tab", "Your Watch later list under the player (needs your login or Local only), loaded when you open it", |s| &mut s.watch_later_tab),
    ("Compact video rows", "64px video rows; turn off for taller 84px rows with two-line titles", |s| &mut s.compact_rows),
    ("Shorts", "Shorts tab on channels, and Shorts in feeds and search", |s| &mut s.shorts),
    ("Vim mode", "j/k move, Enter opens, h goes back, ⇧F shows click hints; ? lists all keys", |s| &mut s.vim),
    #[cfg(not(windows))]
    ("Window buttons", "Minimize, maximize and close, top right", |s| &mut s.window_buttons),
    ("Light theme", "Light colors instead of dark", |s| &mut s.light_theme),
    ("Reduce motion", "Skip optional menu, panel and toast fades and layout animations; selection, seeking and playback stay immediate", |s| &mut s.reduce_motion),
    ("Animations", "Animate column collapse, pane shifts and the picker side panel; off snaps instantly", |s| &mut s.animations),
];

/// Ctrl+K quick jump: which kinds of results and commands appear.
pub(crate) const QUICK_JUMP_TOGGLES: [Toggle; 10] = [
    ("Quick jump: tabs", "Include header tabs such as Subscriptions, History and Settings", |s| &mut s.quick_jump_tabs),
    ("Quick jump: channels", "Include subscribed channels, the open channel and the current video's channel", |s| &mut s.quick_jump_channels),
    ("Quick jump: playlists", "Include your playlists and the open playlist", |s| &mut s.quick_jump_playlists),
    ("Quick jump: videos", "Include the current, queued and recent History videos", |s| &mut s.quick_jump_videos),
    ("Quick jump: player panels", "Include Recommended, Description, Up next, Comments and Watch later", |s| &mut s.quick_jump_panels),
    ("Quick jump: Settings pages", "Include Settings subpages such as Appearance and Playback", |s| &mut s.quick_jump_settings),
    ("Quick jump: current-video actions", "Include Copy link, Save to playlist, Up next, Like and other actions for the playing video", |s| &mut s.quick_jump_actions),
    ("Quick jump: commands", "Include Search, Filter, Cinematic, Keyboard shortcuts, Refresh and column toggles", |s| &mut s.quick_jump_commands),
    ("Quick jump: pasted links", "Show YouTube video, playlist and channel links (and yt:<id>) as the top result", |s| &mut s.quick_jump_links),
    ("Quick jump: live YouTube search", "Search YouTube for channels, videos and playlists when local results are thin or after /", |s| &mut s.quick_jump_live),
];

pub(crate) const PLAYER_TOGGLES: [Toggle; 8] = [
    ("Autoplay next", "Play the next video of the list when one ends", |s| &mut s.autoplay),
    ("Audio only", "Don't fetch or show video, e.g. for music and podcasts", |s| &mut s.audio_only),
    ("Prefer hardware-friendly codecs", "Skip AV1, which many GPUs can't decode, for lower CPU use", |s| &mut s.prefer_hw_codecs),
    ("Hardware decoding", "Decode video on the GPU with copy-back for embedded X11 video", |s| &mut s.hwdec),
    ("Load videos ahead", "Look up the streams of the video under the pointer, the first rows of a list, the head of Up next and the next video, so they start sooner; off: nothing is requested until you play", |s| &mut s.prefetch),
    ("Hover controls on the video", "A bar with play, seek, volume and fullscreen when the pointer is over the video", |s| &mut s.video_controls),
    ("mpv controls and hotkeys", "mpv's own on-screen controls and key bindings over the video; off: only this app's", |s| &mut s.native_controls),
    ("Block in-video ads (SponsorBlock)", "Skip sponsor reads and other segments marked by the community, and colour marked segments on the progress bar", |s| &mut s.sponsorblock),
];

/// Toggles that do nothing without a login; hidden in Settings until one is connected.
pub(crate) const ACCOUNT_ONLY: [&str; 8] = [
    "Subscriptions",
    "Playlists",
    "Watch later tab",
    "Subscribe",
    "Save to playlist",
    "Watch later",
    "Like",
    "Dislike",
];

pub(crate) const SUB_TOGGLES: [Toggle; 2] = [
    ("Subtitles", "Show subtitles on videos; the CC button or V turns them on or off and keeps that choice for later videos", |s| &mut s.subtitles),
    ("Auto-generated captions", "Also use YouTube's automatic and translated captions when a video has none of its own", |s| &mut s.sub_auto),
];

/// Subtitle sizes: label and mpv's `sub-scale`.
pub(crate) const SUB_SCALES: [(&str, f32); 4] = [("Small", 0.8), ("Normal", 1.0), ("Large", 1.4), ("Huge", 1.8)];
pub(crate) const QUALITIES: [u32; 5] = [480, 720, 1080, 1440, 2160];
pub(crate) const NOTIFY_MINUTES: [u32; 4] = [5, 15, 30, 60];

pub(crate) const NOTIFY_TOGGLES: [Toggle; 1] = [(
    "Upload notifications",
    "Desktop notification when a channel with the bell on (in its header) uploads",
    |s| &mut s.notifications,
)];

/// SponsorBlock categories: label, API name.
pub(crate) const SEGMENTS: [(&str, &str); 8] = [
    ("Sponsor", "sponsor"),
    ("Self-promotion", "selfpromo"),
    ("Like/subscribe reminders", "interaction"),
    ("Intro", "intro"),
    ("Credits", "outro"),
    ("Preview/recap", "preview"),
    ("Filler", "filler"),
    ("Non-music in music videos", "music_offtopic"),
];

pub(crate) const SPEEDS: [f32; 6] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

pub(crate) const REC_TOGGLES: &[Toggle] = &[
    ("Mix topics evenly", "Alternate results from each topic", |s| &mut s.mix_topics),
    ("Hide watched videos", "Skip finished videos and videos in loaded YouTube history", |s| &mut s.hide_watched_recs),
];

/// Settings text fields: label, hint, field.
pub(crate) const TEXT_FIELDS: [(&str, &str, fn(&mut Settings) -> &mut String); 7] = [
    ("Topics", "Separate with commas, e.g. Rust, Linux, game development", |s| &mut s.rec_topics),
    ("Cast command", "catt -d \"Living Room\" cast {url}", |s| &mut s.cast_command),
    ("Subtitle language", "Code, e.g. en or ru, or several (en,ru); empty uses your system language", |s| &mut s.sub_lang),
    ("Extra mpv options", "e.g. --volume=70 --deband", |s| &mut s.mpv_args),
    ("Download folder", "Empty for your Downloads folder; ~/ works", |s| &mut s.download_dir),
    ("Hide videos with words", "Comma-separated, e.g. reaction, prank, #shorts: hidden from feeds, channels, recommendations and search", |s| &mut s.hide_words),
    ("Proxy address", "socks5://127.0.0.1:9050 (Tor), socks5://127.0.0.1:1080 (ByeDPI), or http://host:port; user:password@ before the host if it needs a login", |s| &mut s.proxy),
];

/// Settings → Network → Connection: label, value.
pub(crate) const CONNECTIONS: [(&str, &str); 3] = [("Direct", "direct"), ("Bypass slowdown", "bypass"), ("Proxy", "proxy")];

/// How Bypass splits the first packet: label, value.
pub(crate) const BYPASS_METHODS: [(&str, &str); 3] = [("TLS split (recommended)", "tls"), ("TLS + TCP split", "both"), ("TCP split", "tcp")];

/// Proxy presets: label, address (the programs' default ports).
pub(crate) const PROXY_PRESETS: [(&str, &str); 2] = [("Tor", "socks5://127.0.0.1:9050"), ("ByeDPI", "socks5://127.0.0.1:1080")];

pub(crate) const BUTTON_TOGGLES: [Toggle; 13] = [
    ("Back / forward", "Arrows to the video you played before, and back again (Alt+← / Alt+→); the player's own previous / next follow the list", |s| &mut s.history_buttons),
    ("Subscribe", "Subscribe / unsubscribe to the video's channel", |s| &mut s.subscribe_button),
    ("Save to playlist", "Add the video to Watch later or one of your playlists", |s| &mut s.save_button),
    ("Watch later", "Add the video to Watch later in one click (W)", |s| &mut s.watch_later_button),
    ("Like", "Like the video, or remove your like", |s| &mut s.like_button),
    ("Dislike", "Dislike the video, or remove your dislike", |s| &mut s.dislike_button),
    ("Volume", "Mute button and volume bar on the player controls", |s| &mut s.volume_control),
    ("Subtitles", "CC button: subtitles on / off for the video (V); on the hover bar over the video, or under the player without it (hover controls off, picture-in-picture, casting); language and size are under Subtitles", |s| &mut s.subtitles_button),
    ("Cast", "Show Cast targets in the video's right-click menu (T casts to the first); appears once a Cast command (Settings) or a [cast] target (config.toml) exists", |s| &mut s.cast_button),
    ("Share", "Show Copy link in the video's right-click menu", |s| &mut s.share_button),
    ("Share at current time", "Show Copy link at current time in the video's right-click menu", |s| &mut s.share_time_button),
    ("Open in browser", "Show Open in browser in the video's right-click menu", |s| &mut s.browser_button),
    ("Download", "Show Download in the video's right-click menu", |s| &mut s.download_button),
];

pub(crate) const INFO_TOGGLES: [Toggle; 4] = [
    ("Views", "View counts on videos (the playing video needs your login)", |s| &mut s.show_views),
    ("Upload date", "When the playing video was posted (needs your login)", |s| &mut s.show_date),
    ("Likes and dislikes", "Counts beside the Like and Dislike buttons when shown, otherwise in the video info line, from the Return YouTube Dislike project (dislikes are its estimate; it learns which video you watch)", |s| &mut s.show_votes),
    ("Subscribers", "Subscriber counts of channels", |s| &mut s.show_subs),
];

pub(crate) const DEARROW_TOGGLES: [Toggle; 2] = [
    ("Better titles (DeArrow)", "Titles the community wrote to replace clickbait ones; hover a title for the original. Asks DeArrow by a hash prefix of the video id, so it doesn't learn which video", |s| &mut s.dearrow_titles),
    ("Better thumbnails (DeArrow)", "A frame from the video the community picked, instead of the clickbait thumbnail", |s| &mut s.dearrow_thumbs),
];

/// Keyboard shortcuts (also listed in Settings). Keys reach mpv instead while the pointer is
/// over the video; mpv's own defaults there are similar (Space, arrows, f).
pub(crate) const SHORTCUTS: [(&str, &str); 35] = [
    ("Space / K", "Play / pause"),
    ("← / →", "Back / forward 5 seconds"),
    ("J / L", "Back / forward 10 seconds"),
    ("F", "Fullscreen (Esc or f to leave)"),
    ("M", "Mute"),
    ("V", "Subtitles on / off"),
    ("T", "Cast the video to the first cast target (config.toml)"),
    ("↑ / ↓", "Volume up / down 5%"),
    ("C", "Copy the video's link"),
    ("⇧C", "Copy the link at the current time"),
    ("O", "Open the video in your browser"),
    ("W", "Add the video to Watch later"),
    ("Click / Double-click", "Pause / fullscreen (on the video)"),
    ("N", "Next (Up next first)"),
    ("P", "Previous"),
    ("Alt+← / Alt+→", "Back / forward through the videos you played"),
    ("E", "Lower pane full height, and back"),
    ("⇧E", "Player full height (hide the lower pane), and back"),
    ("[ / ]", "Previous / next tab (header tabs, then the lower pane's)"),
    ("1 - 9", "Switch tab, in the order shown: header tabs, then the lower pane's"),
    ("Tab / ⇧Tab", "Move the focus ring (Enter or Space presses, Esc clears)"),
    ("B", "Hide or show the left column"),
    ("⇧B", "Hide or show the right column"),
    ("/", "Search (a pasted YouTube link plays)"),
    ("Ctrl+K", "Quick jump: channels, playlists, videos, settings and commands"),
    ("Ctrl+T", "New workspace tab"),
    ("Ctrl+Shift+T", "Reopen closed workspace tab"),
    ("Ctrl+W / Ctrl+Shift+W", "Close workspace tab (Ctrl+Shift+W in Vim mode)"),
    ("Ctrl+Tab / Ctrl+Shift+Tab", "Next / previous workspace tab"),
    ("Ctrl+1 - 9", "Switch workspace tab"),
    ("Ctrl-v", "Play the YouTube link on the clipboard"),
    ("Ctrl-f", "Filter the list (channels, videos, history)"),
    ("?", "Show these shortcuts"),
    ("Esc", "Close the playlist picker, or go back from a channel"),
    ("Esc", "Close this sheet"),
];

/// Cheatsheet groups: title, how many SHORTCUTS entries it takes (in order), and its column.
pub(crate) const SHEET_GROUPS: [(&str, usize, usize); 2] = [("Playback", 9, 0), ("Navigation", 25, 1)];

/// Vim mode's keys (case matters: ⇧ means Shift).
pub(crate) const VIM_SHORTCUTS: [(&str, &str); 42] = [
    ("Space", "Play / pause"),
    ("← / →", "Back / forward 5 seconds"),
    (", / .", "Back / forward 10 seconds"),
    ("f", "Fullscreen (Esc or f to leave)"),
    ("m", "Mute"),
    ("v", "Subtitles on / off"),
    ("t", "Cast the video to the first cast target (config.toml)"),
    ("+ / -", "Volume up / down 5%"),
    ("n / p", "Next / previous video"),
    ("y y", "Copy the video's link"),
    ("y t", "Copy the link at the current time"),
    ("o", "Open the video in your browser"),
    ("w", "Add the video to Watch later"),
    ("Click / Double-click", "Pause / fullscreen (on the video)"),
    ("j / k", "Move down / up the list"),
    ("g g / ⇧G", "First / last item"),
    ("Ctrl-d / Ctrl-u", "Move 10 down / up"),
    ("Enter / l", "Open or play"),
    ("h / Backspace", "Back"),
    ("⇧H / ⇧L", "Previous / next tab"),
    ("x", "Add the selected video to Up next"),
    ("⇧F", "Click hints: type the label to click"),
    ("Alt+← / Alt+→", "Back / forward through the videos you played"),
    ("e", "Lower pane full height, and back"),
    ("⇧E", "Player full height (hide the lower pane), and back"),
    ("[ / ]", "Previous / next tab (header tabs, then the lower pane's)"),
    ("1 - 9", "Switch tab, in the order shown: header tabs, then the lower pane's"),
    ("Tab / ⇧Tab", "Move the focus ring (Enter or Space presses, Esc clears)"),
    ("b", "Hide or show the left column"),
    ("⇧B", "Hide or show the right column"),
    ("Ctrl-w > / < / + / - / =", "Resize columns and player split ( = resets)"),
    ("/", "Search (a pasted YouTube link plays)"),
    ("Ctrl+K", "Quick jump: channels, playlists, videos, settings and commands"),
    ("Ctrl+T", "New workspace tab"),
    ("Ctrl+Shift+T", "Reopen closed workspace tab"),
    ("Ctrl+W / Ctrl+Shift+W", "Close workspace tab (Ctrl+Shift+W in Vim mode)"),
    ("Ctrl+Tab / Ctrl+Shift+Tab", "Next / previous workspace tab"),
    ("Ctrl+1 - 9", "Switch workspace tab"),
    ("Ctrl-v", "Play the YouTube link on the clipboard"),
    ("Ctrl-f", "Filter the list (channels, videos, history)"),
    ("?", "Show these shortcuts"),
    ("Esc", "Cancel / close / back"),
];

pub(crate) const VIM_SHEET_GROUPS: [(&str, usize, usize); 3] = [("Playback", 10, 0), ("Navigation", 16, 1), ("General", 16, 0)];
