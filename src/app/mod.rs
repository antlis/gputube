//! The application: its state (`GpuTube`), its behaviour in one file per feature, and the views.

use crate::backend::account::{Account, Me, VideoStatus};
use crate::backend::auth::{Auth, BROWSERS};
use crate::platform::embed::Embed;
use gpui::{
    Animation, AnimationExt, HighlightStyle, Pixels, AnyElement, ClipboardItem, Context, CursorStyle, ElementId, FocusHandle, Hsla, KeyDownEvent, MouseButton,
    MouseMoveEvent, ObjectFit, SharedString, Stateful, Task,
    Transformation, Window, canvas, div, img, list, prelude::*, px, radians, relative, rgb, svg,
    uniform_list, ListAlignment, ListState, ScrollStrategy, UniformListScrollHandle, ScrollHandle, Bounds as GBounds, Pixels as GPixels,
};
use crate::backend::player::Player;
use serde::{Serialize, de::DeserializeOwned};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::backend::store::{ChannelFlags, ChannelGroup, Config, History, Seen, Settings, StartupTab};
use crate::backend::yt::{Comment, Group, Video, fmt_count, fmt_duration};
use crate::backend::storyboard::{self, Storyboard};
use crate::backend::{account, cast, cli, dearrow, http, import, links, oauth, player, prefetch, proxy, store, thumbs, tools, yt};
use crate::platform::{self, mpris};
use crate::ui::{icons, textsel};
use crate::ui::*;

mod browse;
mod casting;
mod commands;
mod data_import;
mod hints;
mod images;
mod input;
mod layout;
mod library;
mod menus;
mod navigation;
mod palette;
mod playback;
mod playlist_edit;
mod recommendations;
mod seek;
mod segments;
mod session;
mod settings;
mod startup;
mod state;
use startup::*;
mod subscriptions;
mod tabs;
mod subtitles;
mod video_info;
mod video_rendering;
mod view;

pub(crate) use state::*;
pub(crate) use palette::*;
pub(crate) use tabs::{ClosedTab, WorkspaceTab};
pub(crate) use playlist_edit::{Owner, PlaylistEdit};
pub(crate) use subscriptions::*;
pub(crate) use settings::*;
pub(crate) use hints::*;
pub(crate) use layout::{LayoutAnim, LayoutMetrics, TabStripAnim};
pub(crate) use playback::playback_error_report;

/// A Play-all request waiting for the user to decide what happens to Up next.
pub(crate) struct QueuePrompt {
    pub(crate) videos: Vec<Video>,
    pub(crate) label: String,
}

/// Runtime layout saved on entering Cinematic; leaving restores it exactly.
pub(crate) struct CinematicSaved {
    pub(crate) split: f32,
    pub(crate) player: f32,
    pub(crate) lower_full: bool,
    pub(crate) player_full: bool,
    pub(crate) left_collapsed: bool,
    pub(crate) right_collapsed: bool,
    pub(crate) tab: Tab,
    pub(crate) lower: Lower,
    pub(crate) kb_focus: Option<GBounds<GPixels>>,
    pub(crate) focus_return: Option<GBounds<GPixels>>,
    pub(crate) vim_cursor: usize,
    pub(crate) vim_list: String,
    pub(crate) vim_top: usize,
    pub(crate) history_top: (usize, f32),
}

/// Settings subpage; search still looks across every page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsSection {
    General,
    Appearance,
    QuickJump,
    Playback,
    Controls,
    Browsing,
    Recommendations,
    Downloads,
    Notifications,
    Shortcuts,
    Account,
    Advanced,
}

impl SettingsSection {
    pub(crate) const ALL: [Self; 12] = [
        Self::General, Self::Appearance, Self::QuickJump, Self::Playback, Self::Controls, Self::Browsing,
        Self::Recommendations, Self::Downloads, Self::Notifications, Self::Shortcuts,
        Self::Account, Self::Advanced,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::General => "General", Self::Appearance => "Appearance", Self::QuickJump => "Quick jump",
            Self::Playback => "Playback",
            Self::Controls => "Controls", Self::Browsing => "Browsing", Self::Recommendations => "Recommendations",
            Self::Downloads => "Downloads", Self::Notifications => "Notifications", Self::Shortcuts => "Shortcuts",
            Self::Account => "Account", Self::Advanced => "Advanced",
        }
    }
}

/// A playback failure shown over the video square with Retry / Open in browser.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlaybackError {
    pub(crate) title: String,
    pub(crate) explanation: String,
    pub(crate) detail: Option<String>,
}

/// The last recommendation curation action, so its toast can restore it.
pub(crate) struct RecommendationUndo {
    pub(crate) message: String,
    pub(crate) action: RecommendationUndoAction,
    /// YouTube feedback token sent only after the undo window expires.
    pub(crate) feedback_token: Option<String>,
    /// Account/data generation when the action happened; stale feedback is never sent.
    pub(crate) data_generation: u64,
    pub(crate) at: Instant,
}

impl RecommendationUndo {
    pub(crate) fn feedback_for(&self, data_generation: u64) -> Option<&str> {
        if self.data_generation == data_generation {
            self.feedback_token.as_deref()
        } else {
            None
        }
    }
}

pub(crate) enum RecommendationUndoAction {
    Video(store::HiddenRecommendation),
    Channel(store::BlockedRecommendationChannel),
}

/// The last History removal, enough to put the exact entry and its neighbors back.
pub(crate) struct HistoryUndo {
    pub(crate) id: String,
    pub(crate) message: String,
    pub(crate) local: Option<(usize, store::Watched)>,
    pub(crate) remote: Option<(usize, Video)>,
    pub(crate) at: Instant,
}

pub(crate) struct GpuTube {
    pub(crate) cfg: Arc<Config>,
    pub(crate) settings: Settings,
    pub(crate) keys: crate::backend::keybindings::KeyBindings,
    pub(crate) dragging: Option<Split>,
    /// Pointer y and Continue watching height when that drag started.
    pub(crate) drag_from: (f32, f32),
    pub(crate) continue_scroll: UniformListScrollHandle,
    pub(crate) tab: Tab,
    /// Workspace tabs: one active browsing page, the rest their saved snapshots.
    pub(crate) tabs: Vec<WorkspaceTab>,
    pub(crate) active_tab: usize,
    pub(crate) next_tab_id: u64,
    pub(crate) closed_tabs: Vec<ClosedTab>,
    /// The restored tab had an in-flight browser load that must be restarted.
    pub(crate) pending_tab_reload: bool,
    /// Pointer over an auto-hiding vertical tab rail.
    pub(crate) tabs_hovered: bool,
    /// Smooth width expansion/collapse of the vertical tab strip.
    pub(crate) tabs_anim: Option<TabStripAnim>,
    /// Clip the native video to consecutive frames while panes are moving.
    pub(crate) embed_clip: bool,
    /// Generation of the latest deferred native-video placement.
    pub(crate) embed_place_seq: Rc<Cell<u64>>,
    /// Once tab placement has been configured, keep the strip visible even with one tab.
    pub(crate) tabs_chrome: bool,
    /// Horizontal tab strip's "All tabs" popover and the focus ring to restore.
    pub(crate) workspace_tabs_menu: bool,
    pub(crate) tabs_menu_return: Option<GBounds<GPixels>>,
    pub(crate) subs: Browser,
    pub(crate) yt_history: Load<Video>,
    /// YouTube's token for the history page after the one on screen; None when there is none.
    pub(crate) yt_history_next: Option<String>,
    /// Auto-request each continuation once. A failed request can still be retried by scrolling.
    pub(crate) history_more_requested: bool,
    /// Video id → the day it was posted ("Dec 6, 2026"), fetched one watch page at a time.
    pub(crate) posted: HashMap<String, String>,
    /// Videos whose upload date was already asked for (asked once per session, even on failure).
    pub(crate) posted_asked: HashSet<String>,
    /// When YouTube's history was last asked for in this session (the startup list is the one
    /// saved last time).
    pub(crate) yt_history_asked: Option<Instant>,
    /// The current playback failure, drawn over the video square until Retry or another video.
    pub(crate) playback_error: Option<PlaybackError>,
    pub(crate) playlists: Browser,
    pub(crate) recs: Load<Video>,
    /// InnerTube continuation token for the next recommendations page, if any.
    pub(crate) recs_next: Option<String>,
    /// Further recommendations continuation tokens (TV home shelves after the feed ends).
    pub(crate) recs_more: Vec<String>,
    /// A bottom scroll already requested the next recommendations page.
    pub(crate) recs_more_requested: bool,
    /// The last load-more page added only duplicates; fetch its next token in after_load.
    pub(crate) recs_continue: bool,
    /// YouTube's filter chips for Recommended (signed-in home feed), in server order.
    pub(crate) rec_chips: Vec<account::BrowseChip>,
    /// Index of the active Recommended filter chip, if the feed has chips.
    pub(crate) rec_chip: Option<usize>,
    pub(crate) topics_changed: bool,
    /// Locally removed videos and blocked channels for Recommended.
    pub(crate) rec_filters: store::RecommendationFilters,
    /// Recommendation filters are still loading from disk.
    rec_filters_loading: bool,
    /// Recommendation filter edits made while loading, replayed once the file arrives.
    rec_filter_ops: Vec<store::RecommendationFilterOp>,
    /// YouTube feedback tokens from the recommendation pages currently cached.
    pub(crate) rec_feedback: HashMap<String, account::RecommendationFeedback>,
    /// Last recommendation removal or channel block, for Undo.
    pub(crate) rec_undo: Option<RecommendationUndo>,
    /// Watch later, for its tab under the player; fetched when the tab is first shown.
    pub(crate) watch_later: Load<Video>,
    /// Description of the video `description_for` (one item); fetched when its tab is first shown.
    pub(crate) description: Load<String>,
    pub(crate) description_for: Option<String>,
    /// Caption lines (start, text) of the video `transcript_for`; fetched when the Transcript tab
    /// in the In this video picker is first shown. The rows are variable-height (wrapped text),
    /// so they live in a measured list; `transcript_shown` is the line scrolled to when the list
    /// appeared (it follows the video only then, not while you read).
    pub(crate) transcript: Load<(f64, String)>,
    pub(crate) transcript_for: Option<String>,
    pub(crate) transcript_list_state: ListState,
    /// Video id and filter the transcript list was built for, to reset it when they change.
    pub(crate) transcript_layout: Option<(String, String)>,
    pub(crate) transcript_shown: Option<usize>,
    /// Line scrolled to by "Sync to video time", hidden from the button until scrolled again.
    pub(crate) transcript_synced: Option<usize>,
    /// Width the transcript rows were last measured at.
    pub(crate) transcript_width: f32,
    /// Comments of the video `comments_for`; fetched when the Comments tab is first shown.
    pub(crate) comments: Load<Comment>,
    pub(crate) comments_for: Option<String>,
    /// Continuation token for the next page of top-level comments.
    pub(crate) comments_next: Option<String>,
    /// Total comment count as YouTube words it ("2,464,228 Comments").
    pub(crate) comments_total: Option<String>,
    /// Sort orders YouTube offers and the label currently selected.
    pub(crate) comments_sorts: Vec<yt::CommentSort>,
    pub(crate) comments_sort: Option<String>,
    /// A top-level "Load more comments" page is in flight or failed.
    pub(crate) comments_more_loading: bool,
    pub(crate) comments_more_error: Option<String>,
    /// Long comments expanded with "Read more".
    pub(crate) comments_text_open: HashSet<String>,
    /// Expanded reply threads, in-flight reply requests and their errors.
    pub(crate) comments_replies_open: HashSet<String>,
    pub(crate) comments_replies_loading: HashSet<String>,
    pub(crate) comments_replies_error: HashMap<String, String>,
    /// Bumped whenever the comment list resets, so stale async results are dropped and
    /// the scroll list starts fresh.
    pub(crate) comments_request: usize,
    /// Cached reply-thread layout for each top-level comment (keyed by comment id).
    pub(crate) comments_reply_trees: HashMap<String, ReplyTree>,
    /// `createCommentParams` for the top-level composer.
    pub(crate) comments_create_params: Option<String>,
    pub(crate) comments_draft: String,
    pub(crate) comments_sending: bool,
    /// Inline reply draft (one open composer at a time).
    pub(crate) comments_reply: Option<CommentReplyDraft>,
    /// Comment ids with a reaction request in flight.
    pub(crate) comments_reacting: HashSet<String>,
    pub(crate) comments_focus: FocusHandle,
    pub(crate) comments_reply_focus: FocusHandle,
    /// Latest uploads across subscriptions, for the "New uploads" row and per-channel counts.
    pub(crate) feed: Load<Video>,
    /// Streams live now across all subscribed channels (Subscriptions → Live).
    pub(crate) live: Load<Video>,
    pub(crate) live_at: Option<Instant>,
    /// The logged-out home: a random anonymous mix (see `yt::anonymous`).
    pub(crate) anon: Load<Video>,
    pub(crate) seen: Seen,
    pub(crate) query: String,
    pub(crate) search_filter: yt::SearchFilter,
    pub(crate) search: Load<Video>,
    /// YouTube's suggestions for the search field, and the one Up/Down selected.
    pub(crate) suggestions: Vec<String>,
    pub(crate) suggest_pick: Option<usize>,
    /// Bumped when the query changes, so a slow suggestion response for an old query is dropped.
    pub(crate) suggest_generation: u64,
    pub(crate) search_focus: FocusHandle,
    /// Ctrl+K quick jump: whether it's open, the typed query, candidates/results, selection,
    /// focus and the focus to return to on Escape.
    pub(crate) quick_jump: bool,
    pub(crate) jump_query: String,
    pub(crate) jump_candidates: Vec<JumpItem>,
    pub(crate) jump_results: Arc<[JumpItem]>,
    pub(crate) jump_pick: usize,
    pub(crate) jump_focus: FocusHandle,
    pub(crate) jump_scroll: UniformListScrollHandle,
    pub(crate) jump_return_focus: Option<FocusHandle>,
    pub(crate) jump_recent: Vec<JumpUse>,
    /// Live YouTube lookup for quick jump: query state, loading/error, cached answer, debounce guard.
    pub(crate) jump_live_query: String,
    pub(crate) jump_live_loading: bool,
    pub(crate) jump_live_error: Option<String>,
    pub(crate) jump_live_results: Option<yt::SearchBundle>,
    pub(crate) jump_live_generation: u64,
    pub(crate) jump_live_cache: HashMap<String, (Instant, yt::SearchBundle)>,
    pub(crate) picker_filter: String,
    /// The video the Save to playlist picker acts on (the current one by default).
    pub(crate) picker_video: Option<Video>,
    /// Ids of the playlists the open Save list may offer (YouTube's own list of ones you can add to):
    /// None while it loads, Some(None) when YouTube didn't say (then every playlist is shown).
    pub(crate) save_editable: Option<Option<HashSet<String>>>,
    pub(crate) picker_focus: FocusHandle,
    /// Focused when no text field is, so keyboard shortcuts work.
    pub(crate) root_focus: FocusHandle,
    /// Videos queued with "+", played before the list's next video.
    pub(crate) up_next: Vec<Video>,
    /// Which list is shown under the player.
    pub(crate) lower: Lower,
    /// Vim mode: selected index in the left column's list, which list it is, and its scroll.
    pub(crate) vim_cursor: usize,
    pub(crate) vim_list: String,
    pub(crate) vim_scroll: UniformListScrollHandle,
    /// History's mixed rows (day headings and videos), which are not all the same height.
    pub(crate) history_list: ListState,
    /// Chapters list scroll, the chapter it last scrolled to, and the open tab of the Chapters picker.
    pub(crate) chapters_scroll: UniformListScrollHandle,
    pub(crate) chapter_shown: Option<usize>,
    pub(crate) chapter_tab: ChapterTab,
    pub(crate) last_chapters: Option<(String, Vec<serde_json::Value>)>,
    /// First "g" of "gg" was pressed.
    pub(crate) vim_g: bool,
    /// First "y" of "yy" was pressed.
    pub(crate) vim_y: bool,
    /// `Ctrl-w` was pressed, so the next key resizes a column/pane.
    pub(crate) vim_w: bool,
    /// Selection per list, restored when going back to it.
    pub(crate) vim_positions: HashMap<String, usize>,
    /// Clickable elements and their click actions, collected every frame (Vim mode) for `f`.
    pub(crate) hint_targets: Rc<RefCell<Vec<HintTarget>>>,
    /// Clickable items inside the open video menu (keyboard navigation stays inside it).
    pub(crate) menu_hint_targets: Rc<RefCell<Vec<HintTarget>>>,
    /// The element the Tab focus ring is on (where it was last seen); None when the ring is off.
    pub(crate) kb_focus: Option<GBounds<GPixels>>,
    /// Keep a just-restored focus ring where it is for one frame instead of following stale targets.
    pub(crate) kb_hold: bool,
    /// `[` / `]` are cycling in the lower pane's tabs (otherwise in the header tabs).
    pub(crate) cycle_lower: bool,
    /// Hint mode: the targets when `f` was pressed, and the letters typed so far.
    pub(crate) hints: Option<(Vec<HintTarget>, String)>,
    /// Picture-in-picture: mpv plays in its own small always-on-top window.
    pub(crate) pip: bool,
    /// Set while the video plays on a cast receiver (see `Casting`).
    pub(crate) casting: Option<Casting>,
    /// Closing the window was asked while casting: the dialog offers to stop the receiver too.
    pub(crate) quit_prompt: bool,
    /// Focused while the queue decision is open so its K/R/Esc keys work after a click too.
    pub(crate) queue_prompt_focus: FocusHandle,
    /// A Play-all request waiting for the Keep/Replace Up next decision.
    pub(crate) queue_prompt: Option<QueuePrompt>,
    /// Whether the queue decision already received initial keyboard focus.
    pub(crate) queue_prompt_focused: bool,
    /// While a kept playlist plays, its next video comes before Up next.
    pub(crate) queue_leads_next: bool,
    /// Last removed History entry, for Undo on its toast.
    pub(crate) history_undo: Option<HistoryUndo>,
    /// Tab focus ring from before a menu/picker/dialog opened, restored on close.
    pub(crate) focus_return: Option<GBounds<GPixels>>,
    /// Cinematic viewing mode: narrow library, player-first right column, folded queue strip.
    pub(crate) cinematic: bool,
    /// Whether the folded Cinematic queue panel is expanded.
    pub(crate) cinematic_queue_open: bool,
    /// Layout, tab, focus and scroll position to restore when leaving Cinematic.
    pub(crate) cinematic_saved: Option<CinematicSaved>,
    /// Header tab chooser when the left pane is too narrow for every tab.
    pub(crate) tab_overflow: bool,
    /// Tab focus ring from before the overflow chooser opened.
    pub(crate) tab_overflow_return: Option<GBounds<GPixels>>,
    /// Direct-search filter panel under the search field.
    pub(crate) search_filters_open: bool,
    /// Toggleable filter/actions panel under a tab's filter row.
    pub(crate) tab_panel_open: bool,
    /// Live filter for the left list (channels, a channel's videos, History), and its focus.
    pub(crate) list_filter: String,
    pub(crate) filter_focus: FocusHandle,
    /// Cursor and selection of the text field being edited.
    pub(crate) caret: Caret,
    /// The mouse's selection over a text block (title, description, comment): which block,
    /// its text, and where the press and the pointer are in it (see `textsel`).
    pub(crate) text_sel: Option<textsel::TextSel>,
    /// Set while the press that started `text_sel` is still down, so the root's own press
    /// handler — which runs after the block's, as the ancestor — doesn't clear it.
    pub(crate) text_press: bool,
    /// Search mode: the header shows a full-width search field instead of the tabs.
    pub(crate) searching: bool,
    /// Tab to return to when leaving search.
    pub(crate) prev_tab: Tab,
    /// Last queries, newest first.
    pub(crate) recent_searches: Vec<String>,
    /// Muted / notify-on-upload channels.
    pub(crate) flags: ChannelFlags,
    /// Re-checks the feed for notifications every few minutes.
    pub(crate) _notify_poll: Task<()>,
    /// Channel groups, and the one Subscriptions is filtered to.
    pub(crate) groups: Vec<ChannelGroup>,
    pub(crate) active_group: Option<String>,
    /// The group editor (membership chips) is open in the channel header.
    pub(crate) editing_groups: bool,
    /// Name being typed for a new group, and its field's focus.
    pub(crate) new_group: Option<String>,
    pub(crate) new_group_focus: FocusHandle,
    /// Group waiting for the second click on "Delete?".
    pub(crate) confirm_delete_group: Option<String>,
    /// Channel waiting for the second click on "Unsubscribe?".
    pub(crate) confirm_unsub: Option<String>,
    /// The lower pane (Recommended, Up next, and the optional tabs) takes the whole right column.
    pub(crate) lower_full: bool,
    /// The lower pane is hidden; the player takes the whole right column.
    pub(crate) player_full: bool,
    /// The left column is hidden (its width setting is kept for when it comes back).
    pub(crate) left_collapsed: bool,
    /// The right column (player and lower pane) is hidden; the left one takes the window.
    pub(crate) right_collapsed: bool,
    /// Layout width transition currently being drawn (column collapse, split, side picker).
    pub(crate) layout_anim: Option<LayoutAnim>,
    /// Last settled pane widths, used as the start of the next layout transition.
    pub(crate) last_layout: LayoutMetrics,
    /// A picker panel still sliding closed after `picker` was cleared.
    pub(crate) closing_picker: Option<Picker>,
    /// The picker is currently docked as a right-hand panel (wide window only).
    pub(crate) picker_side: bool,
    /// Right-click menu on a subscription: the channel, where it was opened and when (it closes by itself).
    pub(crate) channel_menu: Option<(Group, gpui::Point<Pixels>, Instant)>,
    /// Right-click menu of a video in any list: the video, where it opened, and whether mpv's
    /// window must hide because the menu can reach over it (clicks outside the left column), and
    /// when the pointer was last on it: like the subscription menu, it closes by itself after the
    /// pointer has been away for 2 seconds.
    pub(crate) video_menu: Option<(Video, gpui::Point<Pixels>, bool, Instant)>,
    /// Whether the open video menu belongs to a row in Recommended.
    pub(crate) menu_in_recs: bool,
    /// Right-click menu of a playlist in the list of playlists (Cast); closes like the others.
    pub(crate) playlist_menu: Option<(Group, gpui::Point<Pixels>, Instant)>,
    /// Whether the open playlist menu was opened on the Playlists tab, where its entries are editable.
    pub(crate) playlist_menu_editable: bool,
    /// The playlist whose Delete in that menu waits for its second click.
    pub(crate) confirm_delete_playlist: Option<String>,
    /// Downloaded files waiting for the delete-file Yes/No confirmation.
    pub(crate) confirm_delete_download: Option<Vec<DownloadKey>>,
    /// Whether the non-destructive clear-list confirmation is open.
    pub(crate) confirm_clear_downloads: bool,
    /// Downloaded files Ctrl/Cmd-clicked in the Downloads tab for bulk deletion.
    pub(crate) downloads_selected: HashSet<DownloadKey>,
    /// A background file-deletion batch is running.
    downloads_deleting: bool,
    /// Downloads being deleted now; new jobs for these keys wait until the deletion finishes.
    downloads_deleting_keys: HashSet<DownloadKey>,
    /// Cached filtered Downloads list, rebuilt only when the library, filter or Shorts setting changes.
    pub(crate) downloads_view: Arc<[Video]>,
    pub(crate) downloads_view_kinds: Arc<[DownloadKind]>,
    downloads_view_revision: u64,
    downloads_view_filter: String,
    downloads_view_shorts: bool,
    /// A background download-library file check is running.
    library_pruning: bool,
    /// The download library and saved failed jobs are still loading from disk.
    library_loading: bool,
    /// Incremented whenever the download library changes; stale prune results are discarded.
    library_revision: u64,
    /// What the playlist field is for, the text typed in it; and the field's focus.
    pub(crate) playlist_edit: Option<(playlist_edit::PlaylistEdit, String)>,
    pub(crate) playlist_edit_focus: FocusHandle,
    /// "Remove watched" in Watch later waits for its second click.
    pub(crate) confirm_clear_watched: bool,
    /// Playlists tab shows only these playlists (None: all).
    pub(crate) playlist_owner: Option<Owner>,
    /// The list the right-clicked video is in, for "Cast from here"; None on the playing video.
    pub(crate) menu_queue: Option<Arc<[Video]>>,
    /// The open row menu is for a History entry / a video in this playlist.
    pub(crate) menu_history: bool,
    pub(crate) menu_playlist: Option<Group>,
    /// The playlists that menu offers for the video id, with whether it is in each; None while loading.
    pub(crate) menu_lists: Option<(String, Option<Vec<account::SaveOption>>)>,
    /// Filter typed into the right-click video menu's Save to playlist list, and its focus.
    pub(crate) menu_filter: String,
    pub(crate) menu_filter_focus: FocusHandle,
    /// That menu was opened for the playing video.
    pub(crate) player_menu: bool,
    /// The player menu is the gear settings panel (not the right-click context menu).
    pub(crate) gear_menu: bool,
    /// A quality picked for one video (its id, and a height or 0 for audio only) instead of the
    /// settings' maximum; dropped when another video starts.
    pub(crate) quality: Option<(String, u32)>,
    /// Likes and dislikes of the video `votes.0` (None while they load, or when there are none).
    pub(crate) votes: Option<(String, Option<(u64, u64)>)>,
    /// Settings → Network → Test connection's result.
    pub(crate) net_test: Option<String>,
    /// Missing runtime programs found at startup, as lines for the banner under the header.
    pub(crate) tools_missing: Vec<String>,
    /// DeArrow's answer per video id; None while asked (or after a failure, not asked again).
    pub(crate) dearrow: HashMap<String, Option<dearrow::Branding>>,
    /// The player menu's quality list is open.
    pub(crate) quality_menu: bool,
    /// The player menu's playback speed list is open.
    pub(crate) speed_menu: bool,
    /// The player menu's audio track list is open.
    pub(crate) audio_menu: bool,
    /// Audio tracks of the playing video (id, label) and the selected one, collected when the
    /// player menu opens.
    pub(crate) menu_audio: Vec<(String, String)>,
    pub(crate) menu_audio_current: Option<String>,
    pub(crate) sleep: Option<Sleep>,
    /// The player menu's sleep timer list is open.
    pub(crate) sleep_menu: bool,
    /// The pointer is over the menu (it closes 2 seconds after the pointer is away).
    pub(crate) menu_hovered: bool,
    /// The keyboard shortcuts card (opened with ?).
    pub(crate) show_keys: bool,
    pub(crate) settings_filter: String,
    pub(crate) settings_section: SettingsSection,
    pub(crate) settings_focus: FocusHandle,
    pub(crate) accent_focus: [FocusHandle; 7],
    pub(crate) settings_scroll: ScrollHandle,
    pub(crate) settings_highlight: Option<String>,
    pub(crate) settings_jump: Option<String>,
    /// Focus of the settings text fields, in TEXT_FIELDS order.
    pub(crate) field_focus: [FocusHandle; TEXT_FIELDS.len()],
    /// Latest fetch per list; older fetches of the same list are ignored.
    pub(crate) generations: HashMap<&'static str, u64>,
    /// Local-only data, kept in memory so rendering and input never read or write the disk.
    pub(crate) local_playlists: store::LocalPlaylists,
    pub(crate) local_subs: Vec<Group>,
    /// Latest local-store mutation, so a slow write doesn't undo a newer edit.
    pub(crate) local_playlists_version: u64,
    pub(crate) local_subs_version: u64,
    /// Incremented on early actions, so late startup reads cannot overwrite them.
    pub(crate) startup_epoch: u64,
    /// Per-store bits for stores changed before the deferred startup read returned.
    pub(crate) startup_touched: u32,
    pub(crate) up_next_version: u64,
    pub(crate) flags_version: u64,
    pub(crate) startup_history_loaded: bool,
    pub(crate) startup_local_loaded: bool,
    pub(crate) startup_stores_loaded: bool,
    pub(crate) startup_tab_switched: bool,
    pub(crate) startup_content_started: bool,
    pub(crate) startup_first_paint_scheduled: bool,
    /// Bumped when Local only or the login changes; stale account/local completions are ignored.
    pub(crate) data_generation: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) history: History,
    pub(crate) current: Option<Video>,
    pub(crate) player: Player,
    /// When we last set the volume: mpv's reported volume is ignored for a moment after.
    pub(crate) volume_set: Instant,
    /// X11 child window mpv renders into; None until created, or on Wayland.
    pub(crate) embed: Option<Rc<RefCell<Embed>>>,
    renderer_support: video_rendering::RendererSupport,
    /// Effective session choice, including the environment override and failure recovery.
    pub(crate) gpu_opt_in: bool,
    pub(crate) gpu_fallback: Option<String>,
    gpu_hdr_video: Option<String>,
    /// Vulkan adapter UUID, so the EGL producer picks the same GPU as the renderer.
    pub(crate) gpu_uuid: Option<[u8; 16]>,
    pub(crate) gpu_wake: async_channel::Sender<()>,
    /// GPU videos whose render thread is stopping; their GPUI textures are destroyed once it exits.
    pub(crate) gpu_cleanups: Vec<crate::platform::GpuShutdown>,
    /// The last-watched video has been loaded (paused) into mpv at startup.
    pub(crate) preloaded: bool,
    /// The video the pointer rests on, and when each video was last resolved ahead of time.
    pub(crate) hover_video: Option<String>,
    /// Subscriptions shows the streams live now (the Live tab) instead of the channel list.
    pub(crate) subs_live: bool,
    /// Videos played, oldest first (seeded from the watch history), and where the current one is:
    /// what the back / forward buttons walk.
    pub(crate) nav: Vec<Video>,
    pub(crate) nav_pos: Option<usize>,
    pub(crate) nav_moving: bool,
    pub(crate) prefetched: HashMap<(String, String), PrefetchState>,
    pub(crate) prefetching: usize,
    pub(crate) prefetch_queue: Vec<PrefetchJob>,
    /// Videos or Shorts list of the History tab.
    pub(crate) history_view: ChannelView,
    /// Start time of a pasted link, taken by the next `start`.
    pub(crate) link_start: Option<f64>,
    /// A video whose captions the next tick should fetch.
    pub(crate) subs_wanted: Option<String>,
    /// Captions being downloaded for this video id.
    pub(crate) subs_loading: Option<String>,
    /// Downloaded captions, waiting for mpv to have that video open.
    pub(crate) subs_pending: Option<(String, PathBuf)>,
    /// The video id we found no captions for.
    pub(crate) subs_none: Option<String>,
    pub(crate) fullscreen: bool,
    /// A video was requested and mpv hasn't started playing it yet.
    pub(crate) loading: bool,
    /// When the current video was handed to mpv (for `GPUTUBE_TIMING`).
    pub(crate) load_started: Instant,
    pub(crate) load_attempt: u64,
    pub(crate) load_requested: Instant,
    /// Since when the playing video hasn't moved, and from where (see `watch_stall`).
    pub(crate) stall: Option<(Instant, f64)>,
    /// The video reloaded for not moving, and whether that was said to have failed too.
    pub(crate) stall_retried: Option<(String, bool)>,
    /// The video reloaded for ending early (a stale stream link), and whether that was said too.
    pub(crate) end_retried: Option<(String, bool)>,
    /// Where a seek the app asked for is headed, and when it was sent: the bar shows it at once.
    pub(crate) seek_target: Option<(f64, Instant)>,
    seek_batch: Option<seek::Batch>,
    /// Hide mpv's window while loading, so the old video's last frame doesn't linger.
    /// Not on a fresh mpv start: mpv keeps its window unmapped if ours is hidden then.
    pub(crate) hide_while_loading: bool,
    /// The list the current video was picked from, for Prev / Next.
    pub(crate) queue: Arc<[Video]>,
    pub(crate) state: Option<player::State>,
    pub(crate) thumbs_requested: HashSet<String>,
    /// Thumbnails known to be on disk: no file check for them on every frame.
    pub(crate) thumbs_ready: HashSet<String>,
    /// The playing video's seek-bar previews: its id, the storyboard (none: the video has none, or
    /// its lookup isn't kept yet, asked again after a few seconds), and when it was looked up.
    pub(crate) storyboard: Option<(String, Option<Arc<Storyboard>>, Instant)>,
    raw_sheets: Option<images::RawSheets>,
    /// The playing video's SponsorBlock segments for the seek bar and hover preview.
    pub(crate) segments: Option<segments::SegmentState>,
    /// Last SponsorBlock segments JSON sent to mpv; cleared when playback restarts.
    pub(crate) segments_sent: Option<String>,
    /// Thumbnails whose download failed: shown as a plain box, not a pulsing skeleton.
    pub(crate) thumbs_failed: HashSet<String>,
    /// Logged-in account for subscribe / like / save; loaded on first use.
    pub(crate) account: Option<Arc<Account>>,
    /// The Connect YouTube flow (Settings, and offered on first run).
    pub(crate) connect: Connect,
    /// In-progress Google TV device sign-in code/polling.
    pub(crate) device_login: DeviceLogin,
    /// The browser the Connect panel has selected (yt-dlp spec, e.g. "firefox").
    pub(crate) connect_browser: String,
    /// Which page the first-run/login modal shows.
    pub(crate) welcome_panel: WelcomePanel,
    /// Pending cookies.txt path in Settings → Advanced.
    pub(crate) import_path: String,
    pub(crate) import_focus: FocusHandle,
    /// Result of the last cookies.txt import, shown under the field.
    pub(crate) import_msg: Option<(bool, String)>,
    /// Data export path, its focus, and the latest parse/import result.
    pub(crate) data_import_path: String,
    pub(crate) data_import_focus: FocusHandle,
    pub(crate) data_import: DataImportState,
    pub(crate) data_import_attempt: u64,
    /// Like/subscription state of the video with this id.
    pub(crate) status: Option<(String, VideoStatus)>,
    /// Video whose state was last requested, so a failure isn't retried every tick.
    pub(crate) status_requested: Option<String>,
    /// Video whose status request failed, so loading placeholders can stop.
    pub(crate) status_failed: Option<String>,
    /// Video whose end already triggered autoplay.
    pub(crate) ended: Option<String>,
    /// Full-height picker over the right column.
    pub(crate) picker: Option<Picker>,
    /// Result of the last account action, shown next to its buttons.
    pub(crate) notice: Option<String>,
    /// The notice as last seen by `tick`, and when it appeared; it's cleared after a few seconds.
    pub(crate) notice_seen: Option<(String, std::time::Instant)>,
    /// App-wide FIFO download queue and progress.
    pub(crate) downloads: DownloadQueue,
    /// Videos saved with Download, newest first: the Downloads tab (stored as `downloads.json`).
    pub(crate) library: Vec<Saved>,
    /// Which library entries' files are currently present, refreshed when the library changes.
    pub(crate) downloads_present: HashMap<String, u8>,
    pub(crate) ticks: u32,
    pub(crate) _poll: Task<()>,
    pub(crate) wake_poll: async_channel::Sender<()>,
}

impl GpuTube {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>, settings: Settings) -> Self {
        let downloads = DownloadQueue::default();
        let library = Vec::new();
        let downloads_present: HashMap<String, u8> = HashMap::new();
        let mut local_playlists = store::LocalPlaylists::default();
        local_playlists.ensure_watch_later();
        let local_subs = Vec::new();
        let keys = crate::backend::keybindings::KeyBindings::load();
        // Before anything goes out: lists, thumbnails and mpv follow Settings → Network.
        if let Err(e) = apply_network(&settings) {
            eprintln!("gputube: {e}");
        }
        let cfg = Arc::new(Config::load());
        let volume = settings.volume;
        LIGHT.store(settings.light_theme, std::sync::atomic::Ordering::Relaxed);
        set_accent(settings.accent_color);
        crate::platform::embed::set_window(window);
        let renderer_support = video_rendering::RendererSupport::detect(window);
        let (gpu_opt_in, gpu_fallback) = renderer_support.resolve(settings.video_rendering);
        #[cfg(target_os = "linux")]
        let gpu_uuid = window.gpu_texture_factory().map(|f| f.device_uuid());
        #[cfg(not(target_os = "linux"))]
        let gpu_uuid = None;
        if let Some(reason) = &gpu_fallback {
            eprintln!("gputube: GPU video unavailable ({reason}); using native playback");
        }
        let (gpu_wake, gpu_wake_rx) = async_channel::bounded(1);
        // Window teardown asks the GPU video render threads to stop before the renderer dies.
        #[cfg(target_os = "linux")]
        {
            gpui::set_gpu_video_quit(crate::platform::gpu_video::quit_live);
            gpui::set_gpu_video_join(crate::platform::gpu_video::join_live);
        }
        let root_focus = cx.focus_handle();
        window.focus(&root_focus);
        // A close from the window manager asks the same question as our close button.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |this, cx| {
                let casting = this.casting.is_some();
                this.quit_prompt |= casting;
                if !casting {
                    this.player.shutdown();
                }
                cx.notify();
                !casting
            })
            .unwrap_or(true)
        });
        // The restored video, history and navigation are filled by the deferred startup read.
        let tab = layout::startup_tab(&settings, settings.local_only, cfg.has_auth(), settings.downloads_tab);
        // Refresh the feed every few minutes while some channel has notifications on.
        let notify_poll = cx.spawn(async move |this, cx| {
            loop {
                let Ok(minutes) = this.update(cx, |this, _| this.settings.notify_minutes.max(1)) else { break };
                cx.background_executor().timer(Duration::from_secs(minutes as u64 * 60)).await;
                let res = this.update(cx, |this, cx| {
                    let wanted = this.settings.notifications && !this.flags.notify.is_empty() && this.cfg.has_auth() && !this.local_data();
                    if wanted && !matches!(this.feed, Load::Loading(_)) {
                        this.fetch(cx, "feed", |s| &mut s.feed, Some("feed".into()), |cfg, on| yt::feed(cfg, on));
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        });
        let (wake_poll, wake) = async_channel::bounded(1);
        let poll = cx.spawn_in(window, async move |this, cx| {
            let normal = Duration::from_millis(250);
            let mut last_tick = Instant::now();
            let mut delay = normal;
            loop {
                let timer = cx.background_executor().timer(delay);
                let woken = futures_lite::future::or(async { wake.recv().await.is_ok() }, async {
                    timer.await;
                    false
                })
                .await;
                let Ok((attempt, poller)) =
                    this.update(cx, |this, _| (this.load_attempt, this.player.poller()))
                else {
                    break;
                };
                let state = match poller {
                    Some(poller) => {
                        if woken {
                            platform::trace_pause("wake");
                        }
                        blocking::unblock(move || {
                            platform::trace_pause("query");
                            let state = poller.query();
                            platform::trace_pause("reply");
                            state
                        })
                        .await
                    }
                    None => None,
                };
                let Ok(next) = this.update_in(cx, |this, window, cx| {
                    // A queued reply from a replaced load must never update history or reveal its frame.
                    if attempt != this.load_attempt {
                        return Duration::ZERO;
                    }
                    let ready = this.loading
                        && state.as_ref().is_some_and(|s| {
                            let url = this.current.as_ref().map(|v| this.media_path(v));
                            let url = this
                                .player
                                .native
                                .as_ref()
                                .and_then(|session| session.source.clone())
                                .or(url);
                            playback::load_finished(s, url.as_deref(), this.load_started.elapsed())
                        });
                    let ready = ready
                        || this
                            .player
                            .native
                            .as_ref()
                            .is_some_and(|session| session.bootstrap_complete());
                    // A pause property change wakes the same serialized poller
                    // as startup. Redraw even if a CLI command predicted the value.
                    if woken
                        && !ready
                        && !this.loading
                        && this.casting.is_none()
                        && let (Some(current), Some(sample)) = (&mut this.state, &state)
                        && playback::confirm_pause(
                            current,
                            sample,
                            this.player
                                .native
                                .as_ref()
                                .and_then(|s| s.source.as_deref()),
                        )
                    {
                        if let Some(session) = this.player.native.as_mut() {
                            session.paused = sample.paused;
                        }
                        platform::trace_pause("notify");
                        cx.notify();
                    }
                    // Keep the normal cadence for history saves, feeds and other maintenance.
                    if ready || last_tick.elapsed() >= normal {
                        this.tick(state, window, cx);
                        last_tick = Instant::now();
                    }
                    let left = normal.saturating_sub(last_tick.elapsed());
                    playback::poll_delay(this.loading,
                        this.load_requested.elapsed(), left)
                }) else { break };
                delay = next;
            }
        });
        // Replaced once the deferred browser detection finishes; a user choice is kept.
        let connect_browser = BROWSERS[0].1.to_string();
        let mut app = Self {
            cfg,
            settings,
            keys,
            dragging: None,
            drag_from: (0., 0.),
            continue_scroll: UniformListScrollHandle::new(),
            tab,
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            closed_tabs: Vec::new(),
            pending_tab_reload: false,
            tabs_hovered: false,
            workspace_tabs_menu: false,
            tabs_menu_return: None,
            subs: Browser::new(),
            yt_history: Load::Idle,
            yt_history_next: None,
            history_more_requested: false,
            posted: HashMap::new(),
            posted_asked: HashSet::new(),
            yt_history_asked: None,
            playback_error: None,
            playlists: Browser::new(),
            recs: Load::Idle,
            recs_next: None,
            recs_more: Vec::new(),
            recs_more_requested: false,
            recs_continue: false,
            rec_chips: Vec::new(),
            rec_chip: None,
            topics_changed: false,
            rec_filters: store::RecommendationFilters::default(),
            rec_filters_loading: true,
            rec_filter_ops: Vec::new(),
            rec_feedback: HashMap::new(),
            rec_undo: None,
            watch_later: Load::Idle,
            description: Load::Idle,
            description_for: None,
            transcript: Load::Idle,
            transcript_for: None,
            transcript_list_state: ListState::new(0, ListAlignment::Top, px(600.)).measure_all(),
            transcript_layout: None,
            transcript_shown: None,
            transcript_synced: None,
            transcript_width: 0.,
            comments: Load::Idle,
            comments_for: None,
            comments_next: None,
            comments_total: None,
            comments_sorts: Vec::new(),
            comments_sort: None,
            comments_more_loading: false,
            comments_more_error: None,
            comments_text_open: HashSet::new(),
            comments_replies_open: HashSet::new(),
            comments_replies_loading: HashSet::new(),
            comments_replies_error: HashMap::new(),
            comments_request: 0,
            comments_create_params: None,
            comments_draft: String::new(),
            comments_sending: false,
            comments_reply: None,
            comments_reacting: HashSet::new(),
            comments_focus: cx.focus_handle(),
            comments_reply_focus: cx.focus_handle(),
            comments_reply_trees: HashMap::new(),
            feed: Load::Idle,
            live: Load::Idle,
            live_at: None,
            anon: Load::Idle,
            seen: Seen::default(),
            query: String::new(),
            search_filter: yt::SearchFilter::default(),
            search: Load::Idle,
            suggestions: Vec::new(),
            suggest_pick: None,
            suggest_generation: 0,
            search_focus: cx.focus_handle(),
            quick_jump: false,
            jump_query: String::new(),
            jump_candidates: Vec::new(),
            jump_results: Arc::from(Vec::<JumpItem>::new()),
            jump_pick: 0,
            jump_focus: cx.focus_handle(),
            jump_scroll: UniformListScrollHandle::new(),
            jump_return_focus: None,
            jump_recent: Vec::new(),
            jump_live_query: String::new(),
            jump_live_loading: false,
            jump_live_error: None,
            jump_live_results: None,
            jump_live_generation: 0,
            jump_live_cache: HashMap::new(),
            picker_filter: String::new(),
            picker_video: None,
            save_editable: None,
            picker_focus: cx.focus_handle(),
            root_focus,
            up_next: Vec::new(),
            lower: Lower::Description,
            show_keys: false,
            confirm_unsub: None,
            lower_full: false,
            player_full: false,
            left_collapsed: false,
            right_collapsed: false,
            channel_menu: None,
            video_menu: None,
            menu_in_recs: false,
            playlist_menu: None,
            playlist_menu_editable: false,
            confirm_delete_playlist: None,
            confirm_delete_download: None,
            confirm_clear_downloads: false,
            downloads_selected: HashSet::new(),
            downloads_deleting: false,
            downloads_deleting_keys: HashSet::new(),
            downloads_view: Arc::new([]),
            downloads_view_kinds: Arc::new([]),
            downloads_view_revision: 0,
            downloads_view_filter: String::new(),
            downloads_view_shorts: false,
            library_pruning: false,
            library_loading: true,
            library_revision: 0,
            playlist_edit: None,
            playlist_edit_focus: cx.focus_handle(),
            confirm_clear_watched: false,
            playlist_owner: None,
            menu_queue: None,
            menu_history: false,
            menu_playlist: None,
            player_menu: false,
            gear_menu: false,
            quality: None,
            votes: None,
            net_test: None,
            tools_missing: Vec::new(),
            dearrow: HashMap::new(),
            quality_menu: false,
            speed_menu: false,
            audio_menu: false,
            menu_audio: Vec::new(),
            menu_audio_current: None,
            sleep: None,
            sleep_menu: false,
            menu_lists: None,
            menu_filter: String::new(),
            menu_filter_focus: cx.focus_handle(),
            menu_hovered: false,
            pip: false,
            casting: None,
            quit_prompt: false,
            queue_prompt_focus: cx.focus_handle(),
            queue_prompt: None,
            queue_prompt_focused: false,
            queue_leads_next: false,
            history_undo: None,
            focus_return: None,
            cinematic: false,
            cinematic_queue_open: false,
            cinematic_saved: None,
            tab_overflow: false,
            tab_overflow_return: None,
            search_filters_open: false,
            tab_panel_open: false,
            searching: false,
            list_filter: String::new(),
            filter_focus: cx.focus_handle(),
            caret: Caret::default(),
            text_sel: None,
            text_press: false,
            prev_tab: Tab::Subscriptions,
            recent_searches: Vec::new(),
            groups: Vec::new(),
            flags: ChannelFlags::default(),
            _notify_poll: notify_poll,
            active_group: None,
            editing_groups: false,
            new_group: None,
            new_group_focus: cx.focus_handle(),
            confirm_delete_group: None,
            vim_cursor: 0,
            vim_list: String::new(),
            vim_scroll: UniformListScrollHandle::new(),
            history_list: ListState::new(0, ListAlignment::Top, px(600.)),
            chapters_scroll: UniformListScrollHandle::new(),
            chapter_shown: None,
            chapter_tab: ChapterTab::Chapters,
            last_chapters: None,
            vim_g: false,
            vim_y: false,
            vim_w: false,
            vim_positions: HashMap::new(),
            hint_targets: Rc::new(RefCell::new(Vec::new())),
            menu_hint_targets: Rc::new(RefCell::new(Vec::new())),
            kb_focus: None,
            kb_hold: false,
            cycle_lower: false,
            hints: None,
            settings_filter: String::new(),
            settings_section: SettingsSection::General,
            settings_focus: cx.focus_handle(),
            accent_focus: std::array::from_fn(|_| cx.focus_handle()),
            settings_scroll: ScrollHandle::new(),
            settings_highlight: None,
            settings_jump: None,
            field_focus: std::array::from_fn(|_| cx.focus_handle()),
            generations: HashMap::new(),
            local_playlists,
            local_subs,
            local_playlists_version: 0,
            local_subs_version: 0,
            startup_epoch: 0,
            startup_touched: 0,
            up_next_version: 0,
            flags_version: 0,
            startup_history_loaded: false,
            startup_local_loaded: false,
            startup_stores_loaded: false,
            startup_tab_switched: false,
            startup_content_started: false,
            startup_first_paint_scheduled: false,
            data_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            current: None,
            history: History::default(),
            nav: Vec::new(),
            nav_pos: None,
            player: Player::new(volume),
            volume_set: Instant::now(),
            embed: None,
            embed_place_seq: Rc::new(Cell::new(0)),
            preloaded: false,
            hover_video: None,
            subs_live: false,
            nav_moving: false,
            prefetched: HashMap::new(),
            prefetching: 0,
            prefetch_queue: Vec::new(),
            history_view: ChannelView::Videos,
            link_start: None,
            subs_wanted: None,
            subs_loading: None,
            subs_pending: None,
            subs_none: None,
            fullscreen: false,
            loading: false,
            load_started: Instant::now(),
            load_attempt: 0,
            load_requested: Instant::now(),
            stall: None,
            stall_retried: None,
            end_retried: None,
            seek_batch: None,
            seek_target: None,
            hide_while_loading: false,
            queue: Arc::new([]),
            state: None,
            thumbs_requested: HashSet::new(),
            thumbs_ready: HashSet::new(),
            storyboard: None,
            raw_sheets: None,
            segments: None,
            segments_sent: None,
            thumbs_failed: HashSet::new(),
            account: None,
            connect: Connect::Idle,
            device_login: DeviceLogin::default(),
            connect_browser,
            welcome_panel: WelcomePanel::Choices,
            import_path: String::new(),
            import_focus: cx.focus_handle(),
            import_msg: None,
            data_import_path: String::new(),
            data_import_focus: cx.focus_handle(),
            data_import: DataImportState::Idle,
            data_import_attempt: 0,
            status: None,
            status_requested: None,
            status_failed: None,
            ended: None,
            layout_anim: None,
            last_layout: LayoutMetrics::default(),
            closing_picker: None,
            picker_side: false,
            tabs_anim: None,
            embed_clip: false,
            tabs_chrome: false,
            picker: None,
            notice: None,
            notice_seen: None,
            downloads,
            library,
            downloads_present,
            ticks: 0,
            _poll: poll,
            wake_poll,
            renderer_support,
            gpu_opt_in,
            gpu_fallback,
            gpu_hdr_video: None,
            gpu_uuid,
            gpu_wake,
            gpu_cleanups: Vec::new(),
        };
        cx.spawn_in(window, async move |this, cx| {
            while gpu_wake_rx.recv().await.is_ok() {
                let updated = this.update_in(cx, |this, window, cx| {
                    #[cfg(target_os = "linux")]
                    if let Some(embed) = &this.embed
                        && let Embed::Gpu(video) = &mut *embed.borrow_mut()
                        && video.replace_frame(window)
                    {
                        return;
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
        app.init_workspace_tabs();
        app.spawn_startup_load(cx);
        let load_revision = app.library_revision;
        let loaded = blocking::unblock(|| {
            (
                Saved::load(),
                store::load_data::<Vec<SavedFailed>>("failed_downloads").unwrap_or_default(),
            )
        });
        cx.spawn(async move |this, cx| {
            let (library, failed) = loaded.await;
            this.update(cx, |this, cx| this.finish_library_load(library, failed, load_revision, cx))
                .ok();
        })
        .detach();
        let rec_filters = blocking::unblock(store::RecommendationFilters::load);
        cx.spawn(async move |this, cx| {
            let filters = rec_filters.await;
            this.update(cx, |this, cx| this.finish_rec_filters_load(filters, cx)).ok();
        })
        .detach();
        let check = blocking::unblock(tools::missing);
        cx.spawn(async move |this, cx| {
            let missing = check.await;
            this.update(cx, |this, cx| {
                this.tools_missing = missing;
                cx.notify();
            })
            .ok();
        })
        .detach();
        // Apply pending edits when leaving Topics without pressing Enter.
        let topics = TEXT_FIELDS.iter().position(|t| t.0 == "Topics").unwrap();
        cx.on_blur(&app.field_focus[topics], window, |this, _, cx| {
            if this.topics_changed {
                this.reset_recs(cx);
            }
        }).detach();
        app
    }

    /// Notices ("Link copied", "Saved to …") disappear after 4 seconds; a finished download's
    /// line after 6. Watching the value here keeps every place that sets them simple.
    pub(crate) fn expire_notices(&mut self, cx: &mut Context<Self>) {
        let now = std::time::Instant::now();
        if self.history_undo.as_ref().is_some_and(|u| u.at.elapsed() > Duration::from_secs(15)) {
            self.history_undo = None;
            cx.notify();
        }
        if self.rec_undo.as_ref().is_some_and(|u| u.at.elapsed() > Duration::from_secs(15)) {
            self.expire_recommendation_undo(cx);
            cx.notify();
        }
        match (&self.notice, &self.notice_seen) {
            (None, _) => self.notice_seen = None,
            (Some(n), Some((seen, at))) if n == seen => {
                if now.duration_since(*at) > Duration::from_secs(6) {
                    self.notice = None;
                    self.notice_seen = None;
                    cx.notify();
                }
            }
            (Some(n), _) => self.notice_seen = Some((n.clone(), now)),
        }
        if !self.menu_hovered && self.channel_menu.as_ref().is_some_and(|(_, _, at)| at.elapsed() > Duration::from_secs(2)) {
            self.close_channel_menu();
            cx.notify();
        }
        // Context menus stay open until an outside click or Escape; the gear menu sits above the
        // controls, away from the pointer that opened it.
        if !self.menu_hovered && self.playlist_menu.as_ref().is_some_and(|m| m.2.elapsed() > Duration::from_secs(2)) {
            self.close_playlist_menu();
            cx.notify();
        }
    }

    pub(crate) fn tick(&mut self, state: Option<player::State>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.gpu_cleanups.is_empty() {
            let cleanups = std::mem::take(&mut self.gpu_cleanups);
            for cleanup in cleanups {
                if cleanup.finished() {
                    cleanup.destroy(window);
                } else {
                    self.gpu_cleanups.push(cleanup);
                }
            }
        }
        let fallback = self.embed.as_ref().and_then(|e| e.borrow().gpu_error());
        if let Some(reason) = fallback {
            self.fallback_gpu(reason, cx);
            return;
        }
        self.ticks += 1;
        self.expire_notices(cx);
        if self.ticks % 15 == 0 {
            self.poll_cast(cx);
        }
        let mut state = state;
        if self.poll_native(state.as_mut()) {
            cx.notify();
            return;
        }
        self.preload(cx);
        if self.ticks % 8 == 0 {
            self.prefetch_top(cx);
        }
        if crate::backend::media_preload::enabled() {
            self.preload_next_media(state.as_ref());
        }
        self.load_status(cx);
        self.load_votes(cx);
        // The seek bar's pictures, found once the lookup of the video is kept: not left to a redraw,
        // which a paused video may not get.
        self.storyboard(cx);
        self.segments(cx);
        self.sync_raw_sheets();
        self.poll_subtitles(state.as_ref(), cx);
        let url = self.current.as_ref().map(|v| self.media_path(v));
        let was_loading = self.loading;
        if let Some(s) = &state {
            if playback::load_finished(s, url.as_deref(), self.load_started.elapsed()) {
                self.loading = false;
            }
            // Volume keys over the video are handled by mpv itself: remember its volume.
            if let Some(v) = s.volume.filter(|v| (*v as f32 - self.settings.volume).abs() >= 1. && self.volume_set.elapsed() > Duration::from_secs(1)) {
                self.settings.volume = v as f32;
                self.settings.save();
                self.player.set_volume(self.settings.volume);
                cx.notify();
            }
        }
        if !self.player.alive() {
            self.loading = false;
        }
        self.watch_stall(state.as_ref(), url.as_deref(), cx);
        // Until mpv plays the new video, its state still describes the previous one.
        if state.is_some() {
            self.player.bind_mouse();
        }
        if self.pip && !self.player.alive() {
            // The PiP window was closed: next video plays in the app again.
            self.pip = false;
            cx.notify();
        }
        if let Some(action) = state.as_ref().map(|s| s.action.clone()).filter(|a| !a.is_empty()) {
            self.player.clear_action();
            match action.as_str() {
                "next" => self.play_next(cx),
                "prev" => {
                    if let Some(v) = self.neighbor(-1) {
                        self.play(v, None, cx);
                    }
                }
                "pip" => self.toggle_pip(cx),
                "autoplay" => self.toggle_autoplay(cx),
                "subtitles" => self.toggle_subtitles(cx),
                "chapters" => self.toggle_chapters(window, cx),
                "fullscreen" => {
                    if self.casting.is_none() {
                        self.player.set_fullscreen(!self.fullscreen);
                    }
                }
                a if a.starts_with("menu") => {
                    if let Some(at) = player::menu_position(a) {
                        self.open_player_menu(at, window, cx);
                    }
                }
                a if a.starts_with("gear") => {
                    if let Some(at) = player::menu_position(a) {
                        self.open_gear_menu(at, window, cx);
                    }
                }
                _ => {}
            }
        }
        if state.as_ref().is_some_and(|s| s.help) {
            self.player.clear_help();
            self.show_keys = !self.show_keys;
            cx.notify();
        }
        let state = if self.playback_error.is_some() { None } else { state.filter(|s| !s.idle && !self.loading) };
        if let (Some(s), Some(v), true) = (&state, &self.current, self.casting.is_none()) {
            // Finished videos restart from the beginning next time, and show as watched.
            let finished = s.duration > 0. && s.position > s.duration - 15.;
            let pos = if finished { 0. } else { s.position };
            self.history.set_position(&v.id, pos, finished);
            if self.ticks % 20 == 0 {
                self.history.save_progress();
            }
        }
        // Sleep timer: pause when the time is up (the receiver while casting), or end with this
        // video (marking it ended, so autoplay below leaves it there).
        match self.sleep {
            Some(Sleep::At(t)) if Instant::now() >= t => {
                self.sleep = None;
                let _ = self.run_command(cli::Command::Pause, window, cx);
                self.notice = Some("Sleep timer: paused".into());
                cx.notify();
            }
            Some(Sleep::EndOfVideo) => {
                if let (Some(s), Some(v)) = (&state, &self.current) {
                    if s.ended && self.ended.as_ref() != Some(&v.id) {
                        self.ended = Some(v.id.clone());
                        self.sleep = None;
                        self.notice = Some("Sleep timer: stopped after the video".into());
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
        if let (Some(s), Some(v)) = (&state, &self.current) && s.ended && self.ended.as_ref() != Some(&v.id) {
            // Mark the end whether or not autoplay is on, so turning it on afterwards
            // applies to the next video instead of starting one immediately.
            self.ended = Some(v.id.clone());
            if self.queue_leads_next && self.neighbor(1).is_none() {
                self.queue_leads_next = false;
            }
            if self.settings.autoplay {
                if let Some(next) = self.next_video() {
                    self.play(next, None, cx);
                    return;
                }
            }
        }
        let full = state.as_ref().is_some_and(|s| s.fullscreen);
        if full != self.fullscreen {
            self.fullscreen = full;
            window.toggle_fullscreen();
            cx.notify();
        }
        if was_loading && !self.loading {
            if yt::timing_on() {
                let result = playback::load_result(state.as_ref(), url.as_deref());
                yt::timing(&format!("playback attempt={} result={result}", self.load_attempt), self.load_requested);
            }
            // mpv kept its old frame while the new video loaded; now show the new one.
            self.hide_while_loading = false;
        }
        let mut progress = None;
        let changed = was_loading != self.loading
            || match (&state, &self.state) {
                (Some(a), Some(b)) => {
                    let controls = a.paused != b.paused
                        || a.chapters != b.chapters
                        || a.duration != b.duration
                        || a.ended != b.ended
                        || a.sub_on != b.sub_on
                        || a.muted != b.muted
                        // History membership can change between integer clock ticks.
                        || (a.position > 30.) != (b.position > 30.)
                        || (a.position > a.duration - 15.) != (b.position > b.duration - 15.);
                    let moved = a.position as u64 != b.position as u64;
                    if moved && !controls && self.can_repaint_progress(b, a) {
                        progress = Some(a.position);
                    }
                    controls || moved
                }
                (a, b) => a.is_some() != b.is_some(),
            };
        // A seek the bar showed ahead of mpv is over (or failed): follow mpv again.
        if let Some((_, since)) = self.seek_target {
            let over = state.as_ref().is_none_or(|s| !s.seeking) && since.elapsed() > Duration::from_millis(800);
            if over || since.elapsed() > Duration::from_secs(60) {
                self.seek_target = None;
                cx.notify();
            }
        }
        self.state = state;
        if was_loading && !self.loading {
            self.fetch_missing_chapters(cx);
        }
        self.sync_embed();
        if changed && !progress.is_some_and(|pos| window.update_video_progress(pos, cx)) {
            cx.notify();
        }
    }

    fn can_repaint_progress(&self, old: &player::State, new: &player::State) -> bool {
        // A normal draw handles seeks, timed lists, history membership changes,
        // and a wider clock. Periodic layout also bounds the text layout cache.
        let second = new.position as u64;
        let previous = old.position as u64;
        new.playing
            && !new.paused
            && !new.ended
            && !new.seeking
            && !old.seeking
            && new.duration > 0.
            && old.path == new.path
            && second == previous.saturating_add(1)
            && previous > 0
            && second % 60 != 0
            && self.picker.is_none()
            && self.closing_picker.is_none()
            && self.seek_target.is_none()
            && self.casting.is_none()
            && !self.pip
            && !self.loading
            && self
                .embed
                .as_ref()
                .is_some_and(|e| e.borrow().draws_in_gpui())
    }
}
