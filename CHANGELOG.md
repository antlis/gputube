# Changelog

All notable changes to GPUTube. Newest first.
Versions follow [Semantic Versioning](https://semver.org): while below 1.0, a minor bump (0.2.0)
may add features or change behaviour, a patch bump (0.1.1) only fixes bugs.

## 0.67.1 - 2027-01-02

- **Windows release builds**: the vendored GPUI Windows renderer now handles the Linux-only GPU-texture batch instead of failing to compile, so the Windows portable zip and installer are built and attached to releases again.

## 0.67.0 - 2027-01-02

- **Video-left columns by default**: the video player and its Description/Comments pane now sit on the left, and the menu tabs and lists on the right. **Settings → Appearance → Column layout** chooses **Video left** (default) or **Video right** (the previous menu-left layout) and saves the choice. Dragging the divider, `B` / `⇧B` column hide/show rails, Cinematic mode, right-click menus and window controls work in either orientation. On wide windows the **In this video** and **Save to playlist** side pickers take the menu column's place on whichever side it sits, keeping the player column's width and position unchanged; the picker's × button or Escape restores the menu, with no collapsed-menu rail.
- **Left menu tabs**: **Recommended**, **Watch later** and **Up next** now sit in the menu column's tab row instead of under the player, in the order **Recommended**, **Subscriptions**, **Playlists**, **History**, **Downloads**, **Watch later**, **Up next** (each shown when enabled and available). **Description** and **Comments** remain under the player. **Settings → General → Startup tab** chooses which left-menu tab is selected at launch; a hidden or unavailable choice falls back to the first visible tab.
- **Recommended filters**: Recommended has a **Filter recommended** box (also Ctrl+F) that narrows titles and channels as you type, with a clear (×) button and Escape to reset it, plus a filter button that opens the YouTube filter chips panel (closed by default; a reset cross clears an active chip back to **All**). Chips keep YouTube's labels and order, mark the active one, fetch that chip's videos and continuation pages (pagination stays inside the chip), and ignore slower answers from a previous chip. The Google TV device sign-in, whose home feed has named shelves instead of chipCloud filters, exposes those shelves ("All", **Recommended**, **Recently uploaded**, ...) as the same chips and continues each shelf independently; after the TV home feed's own continuation pages end, further scrolling keeps loading every queued shelf continuation in order, automatically advancing past pages that add only duplicates so available pages keep loading. They stay hidden when the feed has none (custom topics, signed-out anonymous feed, or fallback). The filter box has its own clear (×) button and Escape clears both the text and panel. Direct-selection chips work with mouse, Tab/Shift+Tab and Enter/Space and wrap in narrow panes.

## 0.66.0 - 2026-12-31

- **Linux GPU video.** Quick Jump, help and menus can now appear over moving video. Under **Settings → Playback → Video rendering**, Automatic uses GPU textures on tested Intel UHD 620 systems and native mpv elsewhere. Choose GPU textures to try another Linux GPU, or Native mpv to switch back. Windows keeps native playback.
- **Smoother startup and switching.** The thumbnail stays visible while the first picture loads. Switching videos discards the old poster. Hover controls keep their size and position across wide and tall player layouts.
- **Faster seeking.** The first keyboard or inline seek goes through immediately. Rapid repeats combine into precise jumps while the preview follows each input.
- **Lower rendering overhead.** GPUI reuses the scene for video frames, combines progress updates with incoming frames and skips redundant redraws. Supported Linux systems can share decoded frames without a CPU copy. Linux prefers VA-API on single-GPU Intel and AMD systems.
- **Playback recovery.** Slow streams get time to report color information. HDR uses native playback for that video, then GPU textures can resume for SDR. Unsupported renderers and GPU failures fall back to native playback. Run `gputube status` to see the renderer, decoder and fallback reason.

## 0.65.0 - 2026-12-27

- **Keyboard-ready startup**: the window paints and accepts keyboard input before large local stores (history, local playlists and subscriptions, quick-jump/search history and saved lists) and browser detection finish loading on a background thread; late reads never overwrite early navigation, settings changes or a launch URL, and network/privacy settings are applied before any outbound startup work. `GPUTUBE_TIMING=1` now logs process start, first paint, first keyboard input and first usable list separately.
- **Accent color**: Settings → Appearance now offers **Accent color** presets (Red, Pink, Purple, Blue, Teal, Green and Amber). Choosing one recolors switches, highlights, progress and seek bars immediately and is remembered across restarts; dark and light themes keep text and control contrast readable.
- **Curate Recommended**: right-clicking or using **More** on a Recommended video now offers **Remove from recommended** and **Don't recommend this channel**. Removed videos and blocked channels disappear immediately from the YouTube home feed, custom topics and the anonymous mix, persist locally across restarts, and show an **Undo** toast. **Settings → Recommendations** lists removed videos and blocked channels with **Restore** / **Unblock** and restore-all/unblock-all buttons; signed-in sessions also send YouTube's own feedback once the Undo window expires (unless undone), when its tokens are available. If filters hide every video on the loaded page, a **Load more** button fetches the next recommendations page instead of leaving the list stuck empty.
- **Chapters and SponsorBlock segments on the seek bar**: the hover seek bar now marks chapter boundaries and shows the hovered chapter's title above the timestamp (following the **Chapters** setting); with SponsorBlock on it also draws colored blocks for every SponsorBlock category (Sponsor, Self Promotion, Interaction Reminder, Intro, Outro, Preview, Hook, Non-Music, Filler, Highlight and Exclusive Access) on both the hover and inline seek bars, with category names and color swatches in the hover preview. Selecting a chapter in **In this video** seeks there without closing the picker, matching transcript clicks.
- **Stable channel row while loading**: the player's channel row now reserves the avatar slot and the channel name/subscriber lines with fixed-size skeleton placeholders, so switching videos no longer changes the row height when the channel information or logo arrives. A minimum channel-column width also keeps the Subscribe button from shifting sideways as those details load.
- **Channel Playlists and About tabs**: opening a channel now shows **Playlists** and **About** beside **Videos | Shorts | Live**. **Playlists** lists the channel's public playlists and opens them in the Playlists tab with the usual playlist actions (click to open, Play/Cast/Download from the right-click menu). **About** opens with the channel's banner, avatar (with monogram fallback), handle, subscriber/video/view counts, join date and the complete linked description wrapped to the available panel width, followed by its external links; all metadata comes from InnerTube's channel header and About continuation, with loading, empty and error/Retry states and a list filter on Playlists. Left-edge subscription, playlist and About link tooltips now open to the right instead of clipping off screen.

## 0.64.0 - 2026-12-26

- **Failed downloads are kept across restarts**: failed download jobs are saved in `failed_downloads.json` and restored in the Downloads queue on the next launch with their error and playlist/channel batch, so **Retry N failed** still works after restarting; queued/active jobs remain session-only.
- **Audio-only downloads**: every download action now also offers audio only — **Download audio only** in a video's right-click menu and Ctrl+K quick jump, **Download audio only** for a playlist in its right-click menu, and a music button beside **Download all** for playlist/channel headers. Audio-only jobs use the same queue, batch folders, progress, cancel/retry and Downloads manager as videos but save just the audio stream (m4a when available) so no video is downloaded.
- **Large queue responsiveness**: the Downloads queue now renders only visible job rows, so starting or watching a large playlist/channel batch no longer freezes the window; deleting downloaded files and saving the download library run off the UI thread, and batch start checks the completed-file library once per batch. A draggable separator under the queue lets you resize the queue and completed-downloads panes, and **Retry N failed** retries every failed job at once.
- **Download bot-check and 403 recovery**: downloads use yt-dlp's visionOS client first for normal speed; when YouTube bot-checks it, returns HTTP 403 / 429, no formats, or a transient network / 5xx failure, they retry with short bounded backoff (and through the app's InnerTube login by reloading that direct answer in yt-dlp), then `android_producer`. Each attempt uses its own temp folder so a fallback never resumes partial data from the failed source; fallback metadata uses a private, exclusively created temporary file.
- **Download library review fixes**: the downloads and failed-jobs libraries load and validate asynchronously off the UI thread and only count regular files, so a missing or moved file cannot suppress downloads while running or after restart or discard retryable failed jobs after restart, and large libraries do not block startup, batch enqueueing or deleting files. The Downloads list caches its filtered view so large libraries do not rebuild it every frame, playback re-checks a chosen local file and streams instead if it vanished, and deleting files cannot drop a newly re-downloaded copy. Playlists and channels list all videos without truncation.
- **Download queue and manager**: downloads now run through a FIFO queue with at most two active yt-dlp jobs, so starting several no longer launches them all at once. Each job shows **Queued**, **Downloading** with a progress bar and speed/ETA detail, **Completed**, **Failed** or **Cancelled**; queued or active jobs can be cancelled, failed/cancelled jobs retried or removed, and completed files offer **Open download folder** alongside Play/Delete. The **Downloads** tab is the unified manager with active/queued jobs at the top, batch progress for playlists/channels and completed files below; queued/active state is session-only while failed jobs and completed files are kept. Playlist and channel headers gain **Download all** (the active Videos / Shorts / Live tab), resolving the full list in the background, skipping already downloaded/queued videos, and reporting the batch summary. Batch downloads go into a folder named after the playlist or channel, keeping a playlist's videos together. Downloads use YouTube's visionOS formats (plus configured cookies) to avoid the 403 and “Sign in to confirm you're not a bot” failures from web/Android downloads. Videos with a downloaded file show a **LOCAL** badge wherever they appear (History, playlists, recommendations and other lists), and playing them from any list uses the downloaded file instead of streaming.
- **Download list clearing and bulk deletion**: **Clear list** removes completed downloads from the list while keeping their files on disk, and **Remove from list** in a downloaded video's menu forgets one entry the same way; **Delete all files**, **Delete N file(s)**, and **Delete N downloaded files** in a right-click menu remove files after a confirmation. Right-clicking any row in a multi-selection acts on the whole selection, and the confirmation shows how many files will be permanently removed. **Ctrl/Cmd-click** selects rows without playing them; Esc cancels either confirmation.
- **Playlist context menu download**: right-clicking a playlist in the Playlists list now offers **Download playlist**, queueing all its videos (skipping already downloaded or queued ones) without opening the playlist.
- **Full channel and playlist downloads**: **Download all** and **Download playlist** now list the whole playlist or channel past 5,000 videos instead of truncating, and the saved downloads library and failed download jobs load from disk off the UI thread at startup.
- **Signed-in TV fallback metadata**: when the signed-in TV fallback supplies formats without title/channel fields, the shim now fills string metadata so mpv's yt-dlp hook accepts the answer instead of failing with a generic "YouTube didn't return a playable stream" error; bot-checked videos play after this fallback.
- **Live stream buffering**: direct InnerTube playback now detects live / post-live DVR responses and routes them through the adaptive Android HLS retry instead of a fixed 1080p60 ~5 Mbps direct stream; the HLS variant probe also handles combined live formats (not only split video/audio formats), so slow links step down based on measured segment speed. Finished live replays that still carry YouTube's low-latency flag are treated as ordinary videos, so they play from the beginning once YouTube publishes the replay.
- **Live badge and row hover polish**: the player's LIVE badge now sits at the end of the title instead of in a separate row below it (and a leading red-circle emoji is dropped from live titles), the **LOCAL** download badge sits on the thumbnail instead of taking space in the title, and row hover quick-actions (Up next / Watch later) only cover the buttons themselves so hovering nearby no longer blocks scrolling the list.
- **Live cookie retry review fixes**: anonymous retry now applies only to live-format failures, preserves the original error/status if all fallbacks fail, strips all credential flags, and avoids noisy retries for unrelated failures.
- **Transcript and Chapters polish**: clicking or pressing Enter on a transcript line seeks without closing the In this video panel; when the video has no chapters, the Chapters tab is no longer shown.

## 0.63.0 - 2026-12-25

- **Docked pickers and layout animations**: **In this video** (Chapters / Transcript) and **Save to playlist** now open in their own right-hand column on wide windows instead of over the video; the video, title/actions, comments, recommendations and Up next stay visible in the left main column while the browsing column (History / Playlists / Settings tabs and list) collapses to a narrow arrow rail. Clicking the rail expands the browsing column and closes the picker; the In this video button toggles its picker open and closed; closing with Escape or selection also restores the layout and returns focus. Narrow windows keep the overlay picker. Column collapse/expand, pane resize, picker open/close, vertical tab-strip hover reveal and Cinematic layout changes animate smoothly without the native video covering adjacent panels; Settings → Appearance adds **Animations** (on by default) and **Reduce motion** skips layout animations along with optional fades.
- **Workspace tab placement and toolbar grouping**: switching **Tab position** back to **Top** keeps the strip visible even with one tab, **Hidden** removes the strip entirely while tab shortcuts and Ctrl+K still switch tabs, the vertical **Reveal on hover** rail keeps its full tab layout while expanding/collapsing smoothly, and the channel/actions row keeps save, watch later, refresh, Back/Forward, subtitles and In this video controls together on one line instead of wrapping individual buttons.
- **Live streams with browser/cookie login**: when a cookie-authenticated yt-dlp lookup returns `No video formats found!` (or another live-format failure), mpv's yt-dlp helper now retries the public live stream anonymously (Android client first, then default) before reporting the playback error. Members-only streams still try the signed-in cookie session first, and the original error is kept if every fallback fails.

- **Copy playback errors**: the video-square error overlay now has **Copy error**, which copies the title, explanation, underlying player/yt-dlp detail and video URL to the clipboard for bug reports.

## 0.62.0 - 2026-12-24

- **Comments closer to YouTube parity**: **Top** / **Newest** sort controls when YouTube offers them, the total count and **Load more comments** / **Load more replies** now follow InnerTube continuation tokens instead of refetching the whole list. Top-level comments and replies show circular author avatars (monogram fallback), **CREATOR** and verified markers, pinned labels, liked/disliked state, creator hearts and like counts; **View N replies** opens nested replies indented under their parent, with Stream Tube-style avatar thread branches and answers that start with an `@handle` nested under the reply they answer (up to three levels), **Hide replies** keeps loaded replies for reopening, long comments clamp with **Read more** / **Show less**, and failures offer per-page or per-thread **Retry**. Links, timestamps and @handles stay clickable/selectable in comments and replies.

- **Comment posting and reactions**: with a browser or `cookies.txt` sign-in, post a top-level comment from the composer or open **Reply** on a comment to post an inline reply; **Comment** / **Reply** submit (Enter submits, Cancel clears), errors stay in the notice, and the page reloads after a post. Like/dislike icons toggle optimistically and can remove a reaction, rolling back if YouTube refuses. Writes use InnerTube `createComment` / `createCommentReply` / `performCommentAction`; the TV device sign-in cannot call those endpoints, so without cookie login the composer, Reply and like/dislike controls are hidden and a note explains the requirement. Settings → Account shows the active login method, **Innertube · Google TV**, **Browser cookies · Brave** or **Cookies file**.

## 0.61.0 - 2026-12-24

- **Workspace tabs**: open multiple browsing pages at once with **Ctrl+T** (new home tab), **Ctrl+W** (close; Ctrl+Shift+W in Vim mode because Ctrl+W is the resize prefix), **Ctrl+Shift+T** (reopen closed), **Ctrl+Tab / Ctrl+Shift+Tab** and **Ctrl+1–9** to switch. Each tab keeps its own left page, search, filters, scroll, selection, open video and lower-pane tab while the account, shared player, Up next, downloads and media caches stay app-wide; switching restores that tab's video at its saved position. **Open in new tab** in the video menu and **Ctrl/Cmd-click** on a list row open a video in a new tab while the old page stays put. Tabs appear when a second top tab opens, or always when placed elsewhere; Settings → Appearance adds **Tab position** (Top, Bottom, Left, Right) and **Vertical tabs** (Icons, Expanded, Reveal on hover). The horizontal strip has an **All tabs** popover, and Ctrl+K lists open workspace tabs plus new/close/reopen/next/previous commands.

## 0.60.0 - 2026-12-24

- **Autoplay switch**: an **Autoplay** toggle now sits in the hover controls' top-right corner, like YouTube's, and the controls shown when hover controls are disabled have the same switch plus an elapsed / total time readout. Both update Settings → Playback → *Autoplay next* immediately without reloading playback; turned off, playback stops at the end of the video, and turning it back on after a video ended applies to the next one instead of starting one right away. **Turn autoplay off/on** is also a command under Ctrl+K.

## 0.59.0 - 2026-12-24

- **Quick jump (Ctrl+K)**: a fuzzy command palette for jumping to subscribed channels, playlists, recent and queued videos, tabs, player panels, Settings pages and common actions (search, filter, Cinematic, shortcuts, refresh, column toggles). When a video is current it also offers its actions: Copy link, Copy link at current time, Open in browser, Save to Watch later, Save to playlist, Add/Remove from Up next, Download, Play in separate window and Like/Dislike. Type to filter, use ↑/↓ (or Tab, Ctrl+N/P, PgUp/PgDn) and Enter to open, or click a row; Esc closes and returns focus. The field also matches channel names and video titles, and the palette works from the search and filter fields. Paste a YouTube video, playlist or channel link (or `yt:<id>` / `id:<id>`) to route it from the top of the palette; video links can open, queue, save to Watch later, save to a chosen playlist or open in the browser. Scope queries with `@` channels, `#` playlists, `:` Settings, `>` commands/actions, and `/` YouTube search; aliases such as `wtl`, `cy` and `app` rank first, and an empty palette puts recent and frequent jumps first. Settings → **Quick jump** toggles each category of result and command on its own page. When local matches are thin or after `/`, quick jump also searches YouTube live for channels, videos and playlists in the background, grouped under Channels / Videos / Playlists with loading and error feedback, short-lived caching and stable selection while loading; this live lookup can be turned off under Settings → Quick jump. Individual Settings toggles, choices, text fields and actions are also results; picking one opens its page, scrolls to the row and highlights it.

## 0.58.1 - 2026-12-23

- Row hover quick actions (**Watch later** and **Up next**) stay visible and clickable when the pointer moves onto them instead of vanishing before a click.

## 0.58.0 - 2026-12-23

- **Playback errors now appear in the video square** with a plain-language reason and likely cause, the underlying yt-dlp/player detail when available, and **Retry** and **Open in browser** actions. Anonymous-playback blocks, repeated HTTP 403/429 rejections, unavailable, private or removed videos, network failures and stuck or stalled players each explain what happened and what to try. The explanation scrolls inside small players while the actions stay visible.
- **Recommendations load more as you reach the bottom** of the signed-in home feed, appending YouTube's next continuation page without repeating videos. A loading footer matching History shows while the next page is fetched.
- Review polish: Local only lists no longer suggest signing in when they fail, failing playlists/channels restore the Tab focus ring when their menu closes, pasted video links ignore attached playlist params, History rows share one progress/watched lookup per frame, and the focus ring stays high-contrast over accent-filled buttons in both themes. Channel, playlist and picker overlays now honor Reduce motion like the other optional fades.
- Further review fixes: Enter activates focused actions in the video menu and tab overflow chooser, Escape closes open pickers/menus before leaving fullscreen, menus overlapping the playing video keep their X11 cut-out, resetting split sizes in Cinematic restores the saved tab/focus state, and every video list indexes watched state once per frame.
- Settings follow-ups: Open Settings actions from login errors and empty recommendations land on Account and Recommendations, the Download button toggle lives under Controls, shortcut-only settings searches no longer show the empty-state message, and closing the header tab overflow chooser with Escape restores the Tab focus ring.
- Pasted YouTube links now show the real video title instead of the 11-character id: placeholder titles from flat/direct metadata are rejected and full metadata is fetched.
- Player header now follows YouTube's layout more closely: the channel row shows avatar, channel name and subscriber count stacked with the **Subscribe** pill spaced beside it (inverted fill, quiet "Subscribed" state), and one wrapping action toolbar keeps the Like / Dislike segmented pill with counts beside the icons, icon-only **Save** and **Watch later** buttons, **Refresh** and the previous/next arrows on the same level; wrapped controls align to the left edge. Channel hover names the channel above "Show this channel's videos". Counts fall back to the video info line when those buttons are hidden, zero counts stay off the buttons, and the redundant `0:00 / 6:38` readout under the title is gone, as is an empty metadata line. Notice toasts, including errors, add **Copy** and **Dismiss** buttons, and right-clicking the player surface opens the context menu before playback starts.
- Phase 5 refinement: Settings is organized into General, Appearance, Playback, Controls, Browsing, Recommendations, Downloads, Notifications, Shortcuts, Account and Advanced pages with direct navigation; search still finds settings across every page, and affected pages note when player/source changes restart the current video in place; no app restart is needed. Optional menus, filter panels, confirmation dialogs and toasts fade in over 170 ms and are skipped by the new **Reduce motion** setting; playback, seeking, dragging and selection stay immediate. Large History lists (1,000+ entries) stay responsive, and Cinematic no longer risks an empty lower-tab panic. Clicking a row More button or its hover quick actions no longer also starts playback, Retry reloads only the failed resource, and Continue watching keeps at least one row tall after switching densities.
- Video actions consolidated into the right-click video menu (and row More menu): Cast, Open in browser, Download (or Delete downloaded file), Copy link and Copy link at current time are removed from the player action row and grouped one after another, with the two copy actions together. They respect the Cast, Share, Share at current time, Open in browser and Download toggles under Settings → Controls. Fixed the embedded player resizing when Cinematic's queue is expanded/collapsed, kept History Undo from saving an unavailable remote list, kept keyboard focus/Escape handling above menus and pickers, cut the native video window under menus so they no longer crop, anchored left-pane hover tooltips away from the video, and kept the focus ring inside window edges so top tabs are no longer cropped.
- UI e2e PR comments now render screenshot Markdown correctly inside collapsible sections and include an inline animated GIF preview beside the full screen recording link.
- Phase 4 adaptive layout and viewing: header tabs that don't fit collapse into a focusable `⋯` overflow chooser that keeps the active tab visible, narrow headers hide counts and secondary icons, and collapsing either pane leaves a restore rail. Player actions group Subscribe / Save / Watch later controls with wrapping utility controls and responsive padding. Search filters now open as a direct-selection panel with an active count, **Reset filters**, and Escape to close the panel before leaving search. Added optional **Cinematic viewing mode** (`z` or the header film button): it widens the player, folds the queue into an **Expand queue** strip (`E` toggles it), and restores the prior split, tab, focus ring and list scroll without changing saved settings or playback.
- Phase 3 interaction and reliability: a non-empty Up next is protected when Play all starts a playlist, offering Keep Up next and play (K), Replace Up next and play (R), or Cancel (Esc); a kept playlist leads Next ahead of Up next. History removal now shows an Undo (Ctrl+Z) toast that restores the exact row, ordering, finished state, watched time and local progress, with clear sync caveats. Closing a menu or picker restores the Tab focus ring to its opener. Failed lists show Retry (plus Open Settings when login needs attention), empty filtered lists show Clear filter, and empty Shorts History offers Show Videos.
- Phase 2 video rows: a visible 32 px **⋯ More** button replaces the hidden 104 px action rail; quick Add to Up next / Watch later actions overlay on hover, while History removal and playlist removal moved into the contextual menu alongside the existing actions. The menu is keyboard-navigable with Tab and shows its focus ring; each row's More button is reachable with Tab/Enter and Vim hints. Action-row separators now have equal spacing on both sides.
- Added **Compact** (64 px, default) and **Comfortable** (84 px, two-line titles) row densities under Settings → Appearance → **Compact video rows**. Durations moved onto thumbnails, Continue watching shows remaining times and a count with **Hide/Show**, and its saved height is clamped to the selected row density.
- Tightened and balanced the spacing around the filter fields in the In this video / In this playlist picker and the Add to playlist video menu; the fields themselves use 30 px height with vertically centered text.
- Fixed TV-device History treating Shorts as ordinary videos: Shorts tiles now carry `short: true`, so they appear under History's Shorts tab instead of Videos.
- Removed the duplicate Chapters tab from the lower pane; chapters stay in the In this video picker. Made the like/dislike segmented pill and action-row separator spacing consistent.
- Distinct row states and accessible semantic colors: selected rows, a playing row with a speaker marker and accent bar, and a separate Tab focus ring; hovering no longer masks the playing or selected state. Error text and accent-colored progress use higher-contrast tokens in both themes.
- Watched videos now dim only their thumbnail, keeping titles, metadata and progress bars legible.

## 0.57.0 - 2026-12-22

- Refreshed the interface with a warm-tinted, higher-contrast theme (dark and light), a fixed type scale and readable labels, ghost icon buttons, a hover rail for row actions with tooltips above them, and thumbs up/down beside the like count above the channel name.
- Chapters became **In this video** in the player controls' hover bar (it also stays in the action row when the hover bar is off): a picker with Chapters and Transcript tabs. Chapter rows show the title above a time badge; Transcript lines wrap to the available width, and a **Sync to video time** button scrolls back to the playing line.
- Select and copy chapter titles, chapter times and transcript lines in the In this video picker with Ctrl+C.
- When YouTube rate-limits auto-translated captions (HTTP 429), fall back to the original-language auto-captions instead of showing an error.
- Transcript rows are grouped into multiline paragraphs like YouTube's, captions are prefetched when a video starts and the original auto track is fetched alongside the translated one, and auto-caption phrases count characters rather than bytes (so non-Latin captions no longer split every few words).

## 0.56.0 - 2026-12-22

- Build a [custom recommendation feed](https://github.com/antlis/gputube/blob/v0.56.0/docs/features.md#custom-recommendations) in **Settings → Recommendations → Custom topics**, even when signed out. Mix topics evenly, hide watched videos, or switch back to YouTube without losing your topics.
- Open Chapters beside Open in browser to filter by title or timestamp. Chapter rows show previews when YouTube provides a usable storyboard. Click a chapter to seek or press Enter for the first match. The seek bar below the video now appears only when hover controls are off.
- On X11, switching back to GPUTube in i3 now lets the interface repaint before revealing the video. Playback continues while you switch workspaces.
- Fixed YouTube History dropping earlier pages and stopping after 15 videos. Scrolling with the wheel, keyboard, or scrollbar loads older entries.
- Scrollbars appear on hover in scrollable lists, panes, and menus. Choose Hidden, On hover, or Always visible under Settings → Show → Scrollbars.

## 0.55.0 - 2026-12-21

- All packages include the experimental native SABR helper. Switch between Direct (default) and Native SABR under Settings → Player → mpv source. Public SABR playback can still fall back to Direct.
- Subscriptions → Live checks likely live channels first and updates cached results during the scan.
- Lists show the first result as soon as it arrives. Sidebar rendering, prefetch and Settings avoid copying unused rows and preferences.
- Seek previews load in the background. A missing sheet no longer delays later previews. Paused and live playback skip unchanged history writes.

## 0.54.0 - 2026-12-21

### Upgrading
- GPUTube now uses mpv for all playback. The Shaka WebView, backend selector and separate Shaka AppImage have been removed. Existing settings work without migration.
- AppImage users should download `gputube-0.54.0-x86_64.AppImage`. Nix users who selected `gputube-shaka` should switch to `gputube` or `default`.

### Playback
- Opening a link reuses resolved streams. Playback can join a pending prefetch and start while chapters are still loading.
- Stream caches account for login, network, audio selection and signed URL expiry. When media links fail, playback can retry with yt-dlp and an alternative audio format.
- Embedded X11 playback uses hardware copy-back to prevent black frames on affected drivers. mpv now receives replacement commands in order so a delayed stop cannot cancel the next video.
- Live streams reopen at the live edge. Long videos use smaller range requests to avoid rejected downloads. Seeking and buffering show a spinner.
- Detailed embedded mpv logs are opt-in with `GPUTUBE_MPV_LOG=1`. Logs can include signed URLs.
- Source builds can try native SABR with the `native-sabr` feature and a separate helper. Public video support remains experimental and failed sessions fall back to Direct. Release packages use Direct playback.

### Player controls and browsing
- The gear panel groups quality, playback speed, audio track, audio-only mode, looping and the sleep timer. Right-click the video for actions such as Stats, casting and copying a timestamped link.
- On X11, playback stays visible while player menus are open. Closing a menu restores hover controls, including in fullscreen.
- Subtitles default to off and the CC toggle remembers your preference. Changing audio language reloads the video at the same position.
- Settings search has a clear button. You can select and copy text in Settings and on the welcome and login screens.
- Local history shows when you watched each video. Thumbnails use higher resolution when available.
- The Live tab displays cached results while refreshing. Switching accounts refreshes feeds, subscriptions, playlists and history immediately.
- Fixed blank sponsored recommendation tiles and improved the development launcher's Nix environment refresh.

## 0.53.41 - 2026-12-20

### Fixed
- Google TV account history now reads the TV client's history tiles, so History loads after switching accounts instead of showing an unauthenticated yt-dlp "login details are needed" error. Account-only lists no longer fall back to yt-dlp when signed in with a Google account.
- The account switcher in Settings shows every saved Google account as an avatar circle, with the active account highlighted.

## 0.53.40 - 2026-12-19

### Fixed
- **Account switching** now reloads the new account's subscriptions, playlists and history instead of keeping the previous account's cached lists, and the switch-account buttons in Settings fit inside the account panel.

## 0.53.39 - 2026-12-19

### Added
- **Import data** in Settings → Account and the first-run/login modal: bring subscriptions, playlists and history into the local stores from FreeTube `.db` (line-delimited JSON exports), YouTube Takeout (`subscriptions.csv`, `watch-history.json`, OPML), and NewPipe subscriptions JSON. A preview shows what will be added, existing local data is kept, duplicates are skipped, and importing turns Local only on.
- The first-run/login modal now shows three peer options — **Sign in with Google** (InnerTube TV device sign-in), **Use browser cookies** (browser selection or `cookies.txt` import), and **Import data** — plus Continue without account. The same choices remain in Settings → Account / Sign in.

## 0.53.38 - 2026-12-19

### Added
- **Local only mode** (Settings → SHOW → Local only): use subscriptions, playlists and history saved on this device instead of your YouTube account's, even while signed in. Subscribe/unsubscribe, Save to playlist, Watch later, playlist create/rename/delete and history removal work against local stores; YouTube watch history is not written while it is on. Signing in stays separate for account-only playback, and switching Local only back off restores the account lists. Old `history_local` settings migrate to Local only.
- Local subscriptions and playlists are stored in `local_subscriptions.json` and `local_playlists.json` in the data folder; local playlists include a built-in Watch later.

### Fixed
- Local only mode no longer leaves signed-out Recommendations stuck on a loading skeleton, subscribes to a channel's canonical id instead of mixing handle and `UC…` entries, and writes local subscriptions/playlists atomically in the background with a visible error if a save fails.

## 0.53.37 - 2026-12-18

### Fixed
- AppImage: bundle the SponsorBlock mpv script and point `GPUTUBE_SPONSORBLOCK` at it in `AppRun`, so skipping sponsored segments works without the Nix shell's environment. The missing-script notice now names `GPUTUBE_SPONSORBLOCK` instead of telling every build to use a nix-shell.

## 0.53.36 - 2026-12-18

### Fixed
- AppImage: set `SSL_CERT_FILE` to the system's CA bundle when it is unset, so the bundled FFmpeg's OpenSSL finds certificates on hosts like NixOS where its compiled-in `/usr/lib/ssl` path is missing. Without this, media URLs failed with "certificate verify failed" and the video stayed idle.

## 0.53.35 - 2026-12-18

### Added
- YouTube's JavaScript stream challenges (`n` and `signatureCipher`) are now solved without Deno: the app embeds QuickJS and runs yt-dlp's public-domain ejs solver scripts, with Deno/Node used automatically when installed for speed and solved results cached per player. When the visionOS direct lookup has no usable formats, the TV client is tried and its challenge URLs are unlocked; signing in with Google lets that TV lookup play account-only videos.

## 0.53.34 - 2026-12-18

### Fixed
- AppImage: build the minimal libmpv with Lua enabled (`liblua5.2-dev`) so mpv's built-in yt-dlp hook, `osc` option and user Lua scripts work; without Lua, mpv rejected `ytdl-format`, `ytdl-raw-options`, `osc` and `--script` options and videos did not play. The startup tool check no longer shows an optional "deno not found" notice; ordinary playback uses the direct InnerTube lookup without Deno (Stream Tube-style embedded QuickJS support is a future step for JS-challenge fallbacks).

## 0.53.33 - 2026-12-18

### Added
- Subscriptions → Live now asks every subscribed channel's own Live tab for streams that are live right now, instead of only filtering the recent uploads feed, so subscribed channels that are live outside the feed slice appear (and shows the channel name and viewer count properly on live rows).

### Changed
- The AppImage is much smaller: it bundles a minimal libmpv/FFmpeg built from source in CI instead of copying the distro `libmpv` dependency closure (which pulled in ICU, lapack, rsvg, speech voices and other unused libraries), and it no longer bundles `yt-dlp` or `deno`. The app uses `yt-dlp`/`deno` from `PATH` when installed; ordinary playback still works without `yt-dlp` through the direct InnerTube lookup.
- Faster playback start with the mpv backend: ordinary videos are resolved directly through YouTube's InnerTube player API (visionOS client) instead of starting yt-dlp (live/unusual videos still fall back to yt-dlp). Prefetched answers now include storyboards and chapters.
- Prefetch scheduling is priority-based (next/hovered rows before list warming), has a worker slot left free for a hovered row, and keys its completed lookups by video quality/format so changing quality does not block a new lookup.

## 0.53.32 - 2026-12-18

### Fixed
- The Google device sign-in connection check now shows Google-specific steps ("Google sign-in found", "Google token accepted", "Subscription feed reachable") instead of browser-cookie wording.

## 0.53.31 - 2026-12-18

### Added
- Sign in with Google using YouTube's TV device-code flow: Settings → Account (and the welcome screen) shows a code to approve at youtube.com/activate, stores tokens privately in `oauth.json`, supports adding and switching saved accounts, and uses the TV client for subscriptions, playlists, history, recommendations and account actions. Browser cookies and `cookies.txt` remain under **Use browser cookies instead**.
- Playback still uses anonymous streams (yt-dlp has no OAuth support); YouTube watch-history reporting from playback with the TV token is not wired yet.

## 0.53.30 - 2026-12-18

### Fixed
- Playback with the mpv backend no longer falls back to a separate mpv process with "mpv_create failed" after the Shaka webview has run: GTK's `setlocale(LC_ALL, "")` changes LC_NUMERIC from C on non-C locales (e.g. `ru_RU.UTF-8`), and libmpv requires C. Reset LC_NUMERIC to C before creating each libmpv player.

## 0.53.29 - 2026-12-17

### Fixed
- Nix: `gputube-shaka` now includes GStreamer's coreelements plugin output in `GST_PLUGIN_SYSTEM_PATH_1_0` (and its libraries in `LD_LIBRARY_PATH`). The wrapper previously pointed at the `-bin` output, which has no plugins, so WebKitWebProcess crashed creating the video sink (`gstObjectHasProperty` in `createVideoSink`) and Shaka playback stayed loading forever. AppImage/source builds were unaffected.

## 0.53.28 - 2026-12-17

### Fixed
- Nix: pass `--features shaka` to crane when building `gputube-shaka` (it was setting crane's ignored `cargoBuildFlags`, so the Nix package compiled the mpv-only binary despite bundling the WebKitGTK/GStreamer wrapper libraries), and fail the build if the Shaka feature is missing.

## 0.53.27 - 2026-12-17

### Fixed
- Nix: include the app's branding assets in the flake source so `gputube` and `gputube-shaka` build (the play-overlay logo is embedded at compile time).

## 0.53.26 - 2026-12-17

### Fixed
- Shaka/SABR: keep Shaka's HTTP(S) networking plugins registered after disposing a SABR adapter, fixing `Shaka Error 1000` (unsupported scheme) on videos loaded after a SABR video.
- Shaka/SABR: mint a fresh BotGuard WebPo token per video through the Google JNN endpoints (fixes stream-protection stalls after about a minute) and apply server-requested stream reloads in place instead of restarting the player.
- Shaka/SABR: choosing a quality in the player menu now switches the video track immediately without reloading the stream; a specific quality pins the highest track at or below it while Auto keeps adaptive ABR up to the settings maximum.
- Shaka/SABR: retry a stalled or failed stream from the current playback position instead of the beginning.
- UI: the startup/restored-video play overlay now dims the thumbnail and shows the GPUTube logo in a dark translucent circle, improving contrast against bright thumbnails.
- Shaka on Linux: show the play overlay again on the startup/restored video when hover controls are on (the click hint wrapper was overriding its absolute position).
- Shaka on Linux: shut down the webview before the app's window is destroyed, avoiding X11 `BadDrawable` / GDK `GdkWindow unexpectedly destroyed` crashes when closing the window.
- History: marking a video watched no longer fails with yt-dlp's `Requested format is not available` when signed in.

### Added
- Shaka/SABR is now an optional Cargo feature (`--features shaka`): plain `cargo build` and `cargo run`, the default Nix package and the mpv AppImage are mpv-only and no longer link GTK/WebKitGTK; the Linux release archive and Windows builds still include it, and Nix exposes `gputube-shaka`. The mpv AppImage no longer bundles WebKitGTK/GStreamer (much smaller); releases also publish a separate `gputube-shaka-X.Y.Z-x86_64.AppImage` that enables both backends and uses the system WebKitGTK 4.1/GTK 3/GStreamer codecs instead of bundling them. Settings → Player explains when Shaka is unavailable, the system-library requirement, and the `cargo build --release --features shaka` rebuild command.
- Experimental Shaka/SABR playback backend (Settings → Player → Player backend): YouTube videos can play through Shaka Player and the SABR streaming protocol in an embedded WebKit webview instead of mpv, which stays the default. The player is now a backend facade (`backend/player.rs`) with mpv and Shaka implementations; Shaka has the same hover controls over the video (seek preview, play, volume, subtitles, speed and fullscreen), with the app's playback buttons under the video when hover controls are off. Picture-in-picture, SponsorBlock, hardware decoding and extra mpv options stay with mpv, and the mpv-only settings are hidden while Shaka is selected. On Linux the Shaka backend embeds on X11/XWayland and needs WebKitGTK and GStreamer plugins (the Nix/devenv environments include them); Windows uses WebView2.

## 0.53.25 - 2026-12-16

### Added
- AppImage: embed GitHub Releases zsync update information (`appimagetool -u`) and publish the `.zsync` file with each release, so AppImageUpdate can update it.

## 0.53.24 - 2026-12-16

### Fixed
- X11: vendor gpui 0.2.2 with a one-line patch to pick the opaque visual instead of the ARGB one; on Mesa 23 lavapipe software Vulkan the ARGB window stayed black (PutImage depth mismatch). AppImage catalog test now renders.

## 0.53.23 - 2026-12-16

### Fixed
- X11: focus the window shortly after startup so GPUI 0.2.2's event loop drains its buffered map events and presents the first frame (was a blank window until an input event).
- X11: skip the unimplemented `window_handle()` call in `set_window` (Wayland-only), removing a startup panic.
- Default to the light theme on a fresh config; dark stays a Settings choice (`Light theme`) and existing settings keep theirs.

## 0.53.22 - 2026-12-16

### Fixed
- AppImage: build on Ubuntu 22.04 (glibc 2.35) so bundled libraries run on older LTS systems; drop libpipewire-0.3 (not available on 22.04) from bundled libs; check-clean.sh runs on ubuntu:22.04 too.

## 0.53.14 - 2026-12-16

### Fixed
- Windows: disable mpv `window-dragging`/`input-builtin-dragging` for the embedded video window.
  mpv's default left-drag moved its `--wid` child HWND (the video square) inside the popup.

## 0.53.13 - 2026-12-15

### Fixed
- Windows: subclass mpv's child HWND and force its window pos to the popup rect, blocking
  touchpad/mouse drag gestures that moved the video square inside the popup.

## 0.53.12 - 2026-12-15

### Fixed
- Windows: block video popup drag/move by enforcing the desired screen rect on
  `WM_WINDOWPOSCHANGING` (touchpad/right-drag no longer moves the video square).
- Windows: size the embedded video rect from rounded edges (avoids 1px gaps showing the
  thumbnail behind on scaled displays).

## 0.53.11 - 2026-12-15

### Fixed
- Windows: keep the mpv popup and its child snapped to the video rect (prevents the video
  square drifting/cropping if moved).

## 0.53.10 - 2026-12-15

### Fixed
- Windows: spawn mpv/yt-dlp/helper/update/cast commands with `CREATE_NO_WINDOW` so GUI
  launch doesn't flash/leave console windows (yt-dlp's own grandchildren like deno may
  still flash briefly).

## 0.53.9 - 2026-12-15

### Fixed
- Windows: no extra console window on launch (GUI subsystem in release builds); video pane
  also ignores system-move so it can't be dragged.

## 0.53.8 - 2026-12-15

### Fixed
- Windows: the embedded mpv popup stays above GPUI's DirectComposition surface, its child
  window is kept enabled so hover/click controls work, and the video pane no longer drags.

## 0.53.7 - 2026-12-15

### Fixed
- Windows: fix the 0.53.6 build (dropped an unavailable `PeekNamedPipe` import); the
  pipe-busy retry from 0.53.6 remains.

## 0.53.6 - 2026-12-15

### Fixed
- Windows: playback works again. mpv's control pipe allows one client at a time, and the
  state poll could hold it (with no read timeout), so play/load commands failed with
  "All pipe instances are busy" and the video never started or switched. Commands now wait
  for the pipe, and a stuck read times out so the pipe is released.

## 0.53.5 - 2026-12-14

### Fixed
- Signing in works again: the check's last step (the subscriptions feed) now hands the browser's
  cookies to yt-dlp. It ran without them since 0.47, so yt-dlp always answered "Login details are
  needed to download this content" and every Connect attempt failed at the last step.
- Windows: switching videos no longer leaves the previous video's sound playing while the new
  one loads. Playback of the old video is stopped as the switch starts, and mpv is pointed at the
  app's own yt-dlp, so the streams the app looked up ahead of time are reused instead of looking
  every video up again from scratch.
- Windows: a switch whose load never reaches mpv, or a first start that never begins, is no
  longer an endless spinner. After 10 s the player is started over once; if that does not help,
  the notice says the player is stuck instead of loading forever.
- A player that refuses a video now says so in the notice, instead of only in a console Windows
  builds do not have.
- Signed out, the Subscribe / Save / Like buttons under the video stay visible (greyed out)
  instead of disappearing.
- Sign-in messages: cookies that are encrypted by App-Bound Encryption (Brave, Edge, Chrome) now
  point to a cookies.txt import in Settings → Connect → Advanced, or signing in with Firefox.
  "No YouTube login cookies" now says that signing in at accounts.google.com alone is not enough.

## 0.53.4 - 2026-12-13

### Fixed
- A video switched to no longer sits on its thumbnail forever. A stream that buffers for 10 s
  without showing a frame is loaded once more from the same place; if the next one also never
  starts, the notice says the video server isn't sending it instead of waiting silently.
- Windows: signing in with Brave works with its beta, dev and nightly builds. The cookie
  database is looked up in every channel's folder, not only the stable one, and the sign-in
  opens the build that is installed. The stable build is unchanged.
- Windows: a failed sign-in now says to close the browser first when it holds the cookie
  database open (it cannot be read while running), and cookies that cannot be decrypted
  suggest importing a cookies.txt file.

## 0.53.3 - 2026-12-12

### Fixed
- Seeking in a video watched for hours works again. mpv keeps playing on the connection it
  opened, but the signed stream URL expires: a seek needs a new one, YouTube answers 403, and
  playback dropped to the last frame. Such a stream that ends early is now reloaded at the same
  position with fresh URLs.
- Seeking says what it is doing: "Seeking…" and "Buffering…" show over the video, and the seek
  bar shows where a seek is headed while mpv fetches it, instead of staying at the old time.
- A seek no longer trips the stall watchdog, which could restart the video mid-seek and throw
  the seek away.

## 0.53.2 - 2026-12-12

### Fixed
- Number keys pick the tab that is shown. The header row is drawn in the same order the keys
  count (Home comes first when signed out), and the lower pane's tabs no longer stop at the
  fifth: numbers run through the header tabs and then the lower pane's, up to nine.

## 0.53.1 - 2026-12-11

### Fixed
- Windows: the video and its controls show in the player again. mpv drew into a child window that
  GPUI's DirectComposition surface always covered, so only the thumbnail and sound were there; it
  now draws into an owned window kept over the player pane, and the mouse reaches it again.

## 0.53.0 - 2026-12-09

### Added
- History works without signing in: the tab shows what was watched on this device. Signed in,
  Settings → SHOW → Local history switches between YouTube history and this device's.
- History shows the actual day each video was watched, with a heading per day, and the video's
  upload date. Scrolling to the bottom loads older pages.
- Settings can hide the counts next to the Subscriptions, Playlists and History tabs.
- The player's refresh button reloads the current video where it was; the list's refresh reloads
  the list.

### Changed
- Subscriptions, Playlists and History counts come from the saved lists as soon as the app starts,
  instead of appearing only after a tab is opened.

### Fixed
- The Subscriptions list shows every subscription again. YouTube's "A-Z" channel order now answers
  with a random slice of the list and pages no further, so the app asks for its other order
  ("Most relevant"), which returns the whole list in one answer.
- History no longer keeps stale "Today"/"Yesterday" headings on this device's entries.
- A video that fails to load after a retry stops the player and says it may have been removed,
  made private, or its live stream ended, instead of leaving a black window.

## 0.52.3 - 2026-12-02

### Fixed
- "Test connection" uses the proxy address as typed even if the field was never left with
  Enter/Esc, instead of reporting the previous proxy as unreachable.

## 0.52.2 - 2026-12-01

### Fixed
- Clicking a search suggestion now runs the search even if the click would otherwise close the
  dropdown first.

## 0.52.1 - 2026-12-01

### Fixed
- Search suggestions show their text instead of only an ellipsis.

## 0.52.0 - 2026-12-01

### Added
- Search suggestions: the search field offers YouTube's suggestions as you type. Click one, or
  use Up/Down and Enter.

## 0.51.2 - 2026-12-01

### Changed
- Search filter chips are more compact.

## 0.51.1 - 2026-12-01

### Fixed
- Search results no longer draw over the new filter chips: the search header now sizes to both rows.

## 0.51.0 - 2026-12-01

### Added
- **Search filters and sorting.** Chips under the search field cycle sort (relevance, upload date,
  views, rating), upload date, length and type (videos, any, Shorts only). YouTube's search API
  gets them as InnerTube params; the yt-dlp fallback still filters length and Shorts.

## 0.50.1 - 2026-11-30

### Fixed
- Windows playback now shows video in the app's player pane: the child HWND is visible before mpv
  starts and is raised above the app's rendering surface instead of leaving a static thumbnail.
- The hover bar loads over Windows playback again (mpv's own controls are no longer treated as the
  only option just because the platform is Windows).
- The extra row of minimize / maximize / close buttons is hidden on Windows, where the title bar
  already has those controls; the matching Settings toggle is gone there too.

## 0.50.0 - 2026-11-30

### Added
- On Windows, normal playback now renders inside GPUTube's window through a child HWND, as on
  Linux/X11. “Play in separate window” and the fallback to mpv's own window are unchanged.

## 0.49.0 - 2026-11-30

### Added
- A startup check shows a banner when `yt-dlp` (or `mpv` on Windows) is missing, with an install
  hint. A missing `deno` is called out as optional.
- Windows releases now include a single `gputube-X.Y.Z-setup-x86_64.exe` installer with mpv,
  yt-dlp, ffmpeg and deno inside. The portable zip carries the same runtime. The app finds these
  private copies first and keeps its yt-dlp copy current in the user's data folder.

### Changed
- **Renamed to GPUTube.** The repository is `antlis/gputube` (old links redirect), the command and
  Cargo package are `gputube`, the AUR package is `gputube-bin`, and release files use the
  `gputube-` prefix. `ubt`, `unbloatedtube` and `unbloated-youtube` remain as command links, the
  Nix flake keeps its old outputs, and settings, history, downloads and caches move from
  `~/.config/unbloatedtube` (and the data and cache folders) to `…/gputube` on first start. The
  `unbloatedtube-bin` AUR package becomes transitional and depends on `gputube-bin`.

### Fixed
- The Windows staging script fetches mpv's `Copyright` file with the right case, so both the
  installer and the portable zip build in CI.

## 0.48.1 - 2026-11-29

### Fixed
- **Windows browser detection.** Brave and the other supported browsers are now found in their
  normal Windows install locations, not only on `PATH`, so they show as detected and "Sign in
  again" opens the right one.
- **Manual cookie import.** Paths quoted by Windows Explorer's "Copy as path" are accepted.
- A missing `yt-dlp` now says to install it and put it on `PATH`.

## 0.48.0 - 2026-11-29

### Added
- **Windows x86_64 build.** The release has a `.zip` alongside the Linux archive and AppImage.
  Video opens in mpv's own window there (the X11/Wayland embedding is Linux-only); mpv IPC uses a
  named pipe, and `mpv` and `yt-dlp` need to be installed and on `PATH`. No media keys, CLI
  single-instance forwarding or Unix yt-dlp prefetch on Windows yet.

## 0.47.4 - 2026-11-29

### Changed
- **Clearer group tooltip wording.** It now says how many channels in a group are in your subscription
  list, without calling them "hidden members".

### Fixed
- **Videos reach YouTube history.** Playing a video now sends the same watch ping casting already
  used, when signed in; local history is unchanged.
- **"Play in separate window" saves history.** It now records the video locally and on YouTube like
  normal playback, instead of only opening an mpv window.

## 0.47.3 - 2026-11-29

### Added
- **Group chips explain their count.** Hovering one says how many saved channels are in your current
  subscription list, so saved channels outside it no longer look like missing subscriptions.
- **Subscriptions show a "Refreshing…" note** while YouTube's channel list reloads.

## 0.47.2 - 2026-11-29

### Fixed
- **Pasted links play again.** The app still passed account cookies to its own yt-dlp lookup, where
  YouTube answers with no formats; every video lookup now runs without them. Account features still
  use the browser login.
- **Refresh restarts the video.** The refresh button reloads the current video at the same position,
  so a stuck picture or audio-only playback recovers without restarting the app.
- **All your subscriptions load again.** YouTube moved the "more" page token ahead of its filter
  chips; the app was following a chip and showed only the first ~100 channels, so groups looked empty.
- **Group counts match the channels the group opens.** Stale saved memberships no longer inflate a
  group's badge.

## 0.47.1 - 2026-11-29

### Fixed
- **Videos play while you're signed in through the browser.** Passing the account cookies to yt-dlp
  made YouTube report no formats at all, so mpv went idle with a black picture after a long load.
  Playback no longer passes those cookies; the app still uses them for account features. Videos that
  strictly need the signed-in cookies (members-only, some age-gated ones) may not play.
- **The video comes back after the next one loads** when mpv keeps running: the embedded window is
  shown again once loading finishes, instead of staying hidden for the rest of the session (audio
  played with a black picture).

### Changed
- **The AppImage can be built on hosts that hand AppImages to a binfmt_misc helper** (NixOS, containers):
  the build tools no longer need that helper to run.
- **The AppImage is assembled on Ubuntu 24.04** (libmpv from mpv 0.37; the 22.04 one, mpv 0.34,
  crashed on Wayland when a video started), so it needs glibc 2.39. It also carries the libraries
  libmpv needs that a clean machine may lack, and CI checks that in a clean container.
- **X11 plays through libmpv too**, inside the app, like Wayland, instead of starting the `mpv`
  program (which stays as a fallback when libmpv can't be loaded). The AppImage bundles libmpv, so
  it needs no `mpv` installed.
- **The AppImage keeps its yt-dlp up to date.** Without a yt-dlp of your own it copies the bundled
  one to the data folder (`~/.local/share/unbloatedtube/bin/`) and runs `yt-dlp -U` on it at most
  once a day, so it no longer goes stale after the release. A yt-dlp on your `PATH` still wins.

## 0.47.0 - 2026-10-28

### Added
- **Save the Up next queue as a playlist**: a "Save as playlist" chip in Up next; type a name, Enter
  (the new playlist is private).
- **Remove watched from Watch later**: one chip in Watch later takes out every video you finished or
  have in your YouTube history (asks for a second click).
- **Playlists show who can see them** in the Playlists list: a lock (private), link (unlisted) or
  globe (public) icon. **Mine** and **Saved** chips show only your own playlists or the ones you saved.
- **Playlist privacy and description**: a playlist's right-click menu has Edit description and
  Make public / unlisted / private. Watch later and Liked videos no longer show Rename and Delete.

## 0.46.0 - 2026-10-28

### Added
- **Manage your YouTube playlists**: Playlists has a "+ Playlist" chip (makes a private playlist), and
  a playlist's right-click menu has Rename and Delete (asks for a second click).

### Changed
- **Nix: the binary cache now has every push to master**, not only release tags, so updating the
  flake input to an untagged commit downloads the app instead of compiling it.

## 0.45.2 - 2026-10-18

### Fixed
- **X11: startup crash with gpui 0.2.2.** gpui 0.2.2 doesn't implement `HasWindowHandle` for X11
  windows, causing a panic ("not implemented") on startup. The window handle call is now wrapped
  in `catch_unwind` to handle this gracefully; on X11 video embedding uses `_NET_CLIENT_LIST`
  instead.

## 0.45.1 - 2026-10-18

### Fixed
- **Wayland: clicks on the player menu at fractional display scales.** With a display scale that
  is not a whole number (e.g. 1.25), the buttons under the video (fullscreen, subtitles, speed,
  quality, sleep, ...) were not clickable: the buffer was scaled to the next whole number and the
  pointer coordinates did not match it. The video surface now uses `wp_viewporter`, so the buffer
  is the video area in exact device pixels and the compositor scales it to its logical size; the
  pointer maps 1:1.

## 0.45.0 - 2026-10-18

### Added
- **Wayland.** The video now plays inside the app's window under Wayland (niri, sway, GNOME,
  KDE...). Before, the app could only embed mpv on X11 and under Wayland you got sound and a
  still thumbnail while mpv opened in a window of its own. Now the app runs mpv as a library
  (`libmpv`) and draws into a subsurface of its window; the hover bar, click to pause, double
  click for fullscreen and resizing work as on X11. Needs `libmpv`, EGL and `libwayland-egl`
  (the Nix package and the AUR package bring them); without them mpv opens in its own window as
  before. Your own `mpv.conf` is not read in this mode. Tested in a headless sway only; see
  README → Running → Wayland for what is not checked.

- **A Nix binary cache.** Releases are built by CI and pushed to a public Cachix cache (`antlis`),
  so a NixOS rebuild downloads the app instead of compiling it. README → NixOS → *Prebuilt binary*
  says how to add the cache to your Nix config.

## 0.44.0 - 2026-10-18

### Added
- **Previews on the seek bar.** Pointing at the seek bar shows a small picture of the video at that
  moment above the time, like YouTube's: on the bar over the video (the video controls) as well as
  on the one under it (there with the chapter's name too). They come from YouTube's storyboards,
  which the lookup of the video already has, so nothing extra is asked; its sheets (about 30 KB
  each) are downloaded when the video starts, and turned into pixels mpv can draw for the bar over
  the video. Videos without storyboards (live streams, very short videos) show the time as before.
  A sheet YouTube refuses through the network route of Settings → Network (HTTP 403, seen with the
  bypass route) is fetched once more directly.

## 0.43.4 - 2026-10-18

### Fixed
- **Playlists disappearing.** The playlist list was the one list still read by yt-dlp, so it could
  be refused while the rest worked. It now goes through the app's login like Subscriptions and
  History (yt-dlp stays as the fallback). Watch later and Liked videos were added before the
  answer came, so a refused load looked like a list of two and replaced your real playlists with
  no error (Save to playlist then offered only Watch later); they now come with the answer, and a
  refused login keeps the lists you had and shows the error in Settings → Account.
- **A login that went stale while the app ran.** The app kept a copy of the browser's cookies that
  yt-dlp used for lists, captions and the rest; YouTube rotates cookies, so the copy stopped being
  accepted and only logging out and in helped. The app now reads the browser's cookies again every
  15 minutes, and a yt-dlp run that the copy failed drops it, so the next run reads the browser.
- **Captions (HTTP 429).** More patient: four tries, waiting 4, 12 and 30 seconds between them,
  and a caption file left by a run that failed halfway is thrown away instead of kept. The CC
  button says "Loading subtitles…" while it works, and the error says to press CC to try again.

## 0.43.3 - 2026-10-15

### Added
- **Sign in again** in Settings → Account, next to Try again when the login has failed: it drops
  the app's own copies of the login and opens YouTube's sign-in page in the browser the login is
  read from (the system's default when that can't be told, such as a Firefox profile by path).
  Sign in there, then press Try again. A hint under the buttons says how to clear a browser's
  youtube.com and google.com cookies when signing in keeps failing; the app can't clear a
  browser's cookies itself.

## 0.43.2 - 2026-10-15

### Fixed
- **A login YouTube no longer accepts is now recognised and explained.** When the cookies the app
  reads from your browser have been rotated or signed out, YouTube still answers, as for a
  signed-out visitor: lists came back *empty* (so subscriptions, playlists or history seemed to
  vanish) and Like, Save and the like failed with a bare "YouTube refused (401)". Now those
  requests fail with "YouTube no longer accepts your saved login. Open youtube.com in your browser
  (log in again if it asks), then press Try again in Settings → Account", the Settings page shows
  the failed step, and yt-dlp's "cookies are no longer
  valid" gets the same message. Public pages (videos, channels, search) are unaffected.
- **A running app tries what restarting did.** The cookies were read once at start and kept for
  the whole run, so once YouTube rotated them the lists and Like kept using dead ones until you
  restarted. When YouTube now refuses the login, the app re-reads the browser's cookies itself,
  once, for the lists and the actions alike (before, only cookies kept from an earlier start
  were re-read, and Like refreshed only its own copy).

## 0.43.1 - 2026-10-15

### Fixed
- **Next** (the key, the player's button), **autoplay** and the lookup ahead of the next video
  play what they did before 0.43.0 again: Up next first, then the next video of the list the
  video came from. 0.43.0's refactor had changed that to the back / forward history, so Next did
  nothing in a list.

### Changed
- **Code structure**, no behaviour change: `main.rs` (9000 lines) is split into `app/` (the state
  and one file per feature, `app/view/` for the drawing), `ui/` (theme, tables, widgets), `backend/`
  (no GPUI) and `platform/`, which now holds all the OS-specific code (sockets, process control,
  private files and locks, opening links, X11, MPRIS). `libc`, `x11rb` and `zbus` are
  target-gated in `Cargo.toml`. This replaces 0.43.0's partial split, which left duplicate copies
  of the UI helpers behind.

## 0.43.0 - 2026-10-14

### Changed
- **Code refactoring**: extracted UI components and navigation logic into separate modules
  - `src/ui/components.rs`: Caret, edit_text, clear_failed, looks_like_login_error, session_hint, tab_button, live_badge, chip
  - `src/ui/render.rs`: skeleton_thumb, skeleton_line, skeleton_group, spinner (fixed animation)
  - `src/ui/hints.rs`: HintReg, hint_label_list, hint_labels, OnClickHinted trait
  - `src/nav.rs`: next_video, nav_neighbor, nav_push, resume_pos, prefetch_next, play_next, enqueue_all, enqueue, dequeue

### Fixed
- Text selection was broken after the initial drag: releasing the mouse button didn't stop
  the selection from growing on subsequent mouse moves. The root `on_mouse_down` handler
  consumed the `text_press` flag meant to track whether a drag was in progress.
- Videos with stale stream URLs in the prefetch cache (403 Forbidden) now automatically
  clear the cache and retry. Previously they showed 0:00 duration and wouldn't play.

### Changed
- **Prefetch TTL** reduced from 1 hour to 20 minutes, avoiding most 403s from expired
  stream URLs.
- **mpv error handling** detects HTTP 403 (and other errors) from stale cached URLs and
  automatically clears the cache and retries, without waiting for a stall.

## 0.42.0 - 2026-10-14

### Added
- **Per-video quality**: pick a quality for a video and it's remembered across restarts
  (Settings → Quality or right-click video → Quality).

### Fixed
- Text selection was broken after the initial drag: releasing the mouse button didn't stop
  the selection from growing on subsequent mouse moves. The root `on_mouse_down` handler
  consumed the `text_press` flag meant to track whether a drag was in progress.
- Videos with stale stream URLs in the prefetch cache (403 Forbidden) now automatically
  clear the cache and retry. Previously they showed 0:00 duration and wouldn't play.

### Changed
- **Prefetch TTL** reduced from 1 hour to 20 minutes, avoiding most 403s from expired
  stream URLs.
- **mpv error handling** detects HTTP 403 (and other errors) from stale cached URLs and
  automatically clears the cache and retries, without waiting for a stall.

## 0.41.1 - 2026-10-13

### Added
- **Text selection**: drag the mouse over the video's title, its description, a comment or a
  transcript line to highlight the text it covers, then Ctrl+C to copy it. Escape, a press
  elsewhere or starting another video lets go of it. Dragging over a transcript line selects
  rather than seeks (a plain click still seeks), and a drag over a link selects it instead of
  opening it.

## 0.41.0 - 2026-10-10

### Added
- **Settings → Network**, for where YouTube is blocked or slowed down:
  - **Bypass slowdown**: one switch, nothing to install. The first packet of each connection
    goes out split, so filters that slow YouTube down by recognising it in the traffic (as in
    Russia) let it through at full speed. Three methods, as providers differ; *TLS split*, the
    default, is the one that got through on a Russian provider in testing. Connections try IPv4
    first (IPv6 to YouTube goes nowhere on some networks).
  - **Proxy**: everything through Tor, ByeDPI, a V2Ray/Xray/VPN client's local port or any
    SOCKS5/HTTP proxy, with presets for Tor and ByeDPI.
  - **Test connection** checks that YouTube answers and how fast, or says what failed, within 12 s.

  Lists, thumbnails, yt-dlp and the video stream all follow it, over OpenSSL (on a Russian
  network, filters stopped mpv's and the app's other TLS even when split); cast receivers on your
  network stay direct.

## 0.40.1 - 2026-10-10

### Fixed
- Subtitles YouTube refuses with HTTP 429 (it limits caption requests, often only for a moment)
  are asked for once more a few seconds later, which usually gets them. If that fails too, the
  message says YouTube is limiting caption requests and to try again in a minute, instead of
  "signing in helps", which was wrong when you were signed in (still said when you're not).

## 0.40.0 - 2026-10-10

### Added
- **Play in separate window** (right click on a video): plays it in an mpv window of its own,
  from where you left it, while the app's player keeps going. mpv's own controls; the same
  quality, login and SponsorBlock settings; it closes with the app.

## 0.39.1 - 2026-10-10

### Fixed
- Shorts from your YouTube history had no channel: playing one now looks it up (from the
  same request as the like and subscribe buttons), so the channel button shows under it, and its
  row in History names the channel from then on.

## 0.39.0 - 2026-10-10

### Added
- **CC button on the hover bar** over the video, between ±10 s and the speed: subtitles on or off
  for the video, like V (filled while they show). It replaces the CC button under the player,
  which now shows only where the bar can't be used: with hover controls off, in
  picture-in-picture and while casting. Both go with Settings → Player buttons → Subtitles.

## 0.38.0 - 2026-10-10

### Changed
- **Faster Description and Comments tabs.** Both come straight from YouTube's API instead of
  a yt-dlp run each (seconds before): the description as its uploader typed it, the comments in
  YouTube's "Top comments" order, a page at a time. yt-dlp remains the fallback.

### Fixed
- History showed the list saved at the last start (or from earlier in the session) until you
  pressed refresh: opening it now asks YouTube again when the list wasn't fetched in the last
  minute, keeping the old one on screen until the new one arrives.

## 0.37.0 - 2026-10-10

### Changed
- **Faster channels.** A channel's Videos, Shorts and Live tabs and the list of channels you're
  subscribed to come straight from YouTube's API, a page at a time, instead of through yt-dlp
  (seconds per channel before); yt-dlp remains the fallback when that fails or finds nothing.

### Fixed
- A video stuck on a black picture at 0:00 (YouTube's video server dropped the connection), or
  stopped mid-video because the server stopped sending, is loaded again by itself after 10
  seconds, at the same place and with a fresh lookup, which usually gets another server. If
  that one doesn't play either, a notice says so instead of the player just sitting there.

## 0.36.0 - 2026-10-10

### Fixed
- Opening Settings closed the app (since 0.31.0): the "Hide videos with words" field had no
  input focus of its own.

### Added
- **DeArrow**: titles and thumbnails the community wrote to replace clickbait ones, from the
  SponsorBlock authors' DeArrow project. Off by default; Settings → DeArrow turns titles and
  thumbnails on separately. A replaced title shows YouTube's own on hover in lists, and under
  it on the player. Videos are asked for by a hash prefix of their id, so DeArrow doesn't learn
  which one; without a submission (or when DeArrow can't be reached) YouTube's stay.

## 0.35.1 - 2026-10-10

### Fixed
- Lists and account actions start seconds sooner when logged in through the browser: reading
  its cookies no longer makes a request to YouTube first, and lists asked for at the same
  time (feed and recommendations at start) share one read instead of each doing their own.
- The browser's cookies are kept between starts (up to 12 hours, in the private runtime folder,
  readable only by you), so lists don't wait for the browser at every start. They are read again
  in the background right away (a running browser renews them, and YouTube soon stops taking the
  old ones), and a list they were refused for waits for that read. Logging out or a login change deletes them.
- Videos start about two seconds sooner (and are looked up ahead sooner): yt-dlp gets the kept
  cookies instead of reading the browser's on every lookup. If YouTube refuses them, the lookup
  runs again with the browser's own.
- **Videos start seconds sooner with SponsorBlock on**: its setting replaced the option that
  makes mpv use the app as its yt-dlp, so mpv ran yt-dlp itself for every video and never used
  what was looked up ahead of time (pointer resting on a row, Next, the list's first rows).
- Video lookups skip work yt-dlp repeated every time: YouTube's player script is kept on disk
  instead of downloaded again for each video, and so is deno's preprocessing of it, which the
  challenge solving otherwise redoes from scratch (with yt-dlp installed as a Python program, as
  on Nix, pip and most distributions). Old player versions are cleaned up after two weeks.
- Playing a video that is still being looked up ahead of time waits for that lookup instead of
  starting a second one that takes as long again.
- A video whose lookup ahead of time fails (upcoming, members only, removed…) is no longer looked
  up again every few seconds while it stays on screen.
- The timing log also shows when a list's first videos appeared, how long reading the
  browser's cookies took, and each video lookup (from a kept answer, the quick or the full one).

## 0.35.0 - 2026-10-10

### Changed
- **Faster lists.** The subscriptions feed, playlists (Watch later and Liked included),
  recommendations and search come straight from YouTube's API, a page at a time, instead of
  through yt-dlp; yt-dlp remains the fallback when that fails or finds nothing.
- HTTP requests (account actions, thumbnails, dislike counts, cast receivers) share one
  connection pool, so they skip a new connection each; at most 8 thumbnails download at once,
  so the visible ones come first.
- Background work that waits (yt-dlp, files, network) runs on its own thread pool and no
  longer slows the player's polling or other loads.
- `UNBLOATEDTUBE_TIMING=1` logs how long each list and video start took.

## 0.34.0 - 2026-10-10

### Changed
- **Renamed to UnbloatedTube** (the repository already was): the command is `unbloatedtube`, with
  `ubt` as a short name and `unbloated-youtube` kept as an alias in the AUR and Nix packages.
  Settings, history, downloads and caches move from `~/.config/unbloated-youtube` (and the data
  and cache folders) to `…/unbloatedtube` on first start. The AUR package is now
  `unbloatedtube-bin` (`unbloated-youtube-bin` becomes a transitional package that installs it),
  the Nix flake output `unbloatedtube` (`unbloated-youtube` stays as an alias), the release
  archives `unbloatedtube-X.Y.Z-…`, the media-player (MPRIS) name `unbloatedtube`.

## 0.33.0 - 2026-10-10

### Added
- **Subtitle language picker**: right-click the video → Subtitles lists the video's caption
  tracks, its auto-generated one and auto-translations into your subtitle languages. A pick
  shows them right away, for that video only; the Transcript tab follows it.

## 0.32.0 - 2026-10-10

### Added
- **Sleep timer**: right-click the video → Sleep: end of this video, or 15 / 30 / 45 / 60 / 90
  minutes. The video pauses when the time is up (also while casting); "End of this video" lets
  it finish without autoplay or Up next going on. A line in the corner counts down.

## 0.31.0 - 2026-10-10

### Added
- **Likes and dislikes** of the playing video under its title, from the Return YouTube Dislike
  API (dislikes are its estimate), also logged out. Settings → Likes and dislikes turns it off.

## 0.30.0 - 2026-10-10

### Added
- **Quality picker** for the playing video: right-click it → Quality shows what plays (e.g.
  "1080p") and lets you pick Auto, 2160p … 144p or Audio only. The video reloads at once from
  the same spot, paused or playing as it was; the pick is for that video only.

## 0.29.0 - 2026-10-10

### Added
- **Hide videos by keyword**: Settings → Hide videos with words (comma-separated, e.g.
  `reaction, prank, #shorts`). Videos whose title says one, as a whole word, disappear from
  feeds, channels, recommendations, Live and search, and send no upload notification; your own
  lists (History, Up next, Watch later, Downloads, playlists) keep them.

## 0.28.0 - 2026-10-10

### Added
- **Transcript tab**: the video's captions as a list of timed lines, the current one highlighted.
  Its search field finds every moment a word is said (marked, with a count); a click jumps
  there, also while casting. It shares the subtitles' captions and cache; Settings → Transcript
  hides it.

## 0.27.1 - 2026-10-10

### Fixed
- **Rebuilding while the app is open** no longer breaks it: subtitles, comments, the description,
  marking watched and pasted links failed with "cannot run yt-dlp: No such file or directory"
  until a restart, because the app runs itself as yt-dlp and the file was replaced. It now runs
  the copy that is running (`/proc/<pid>/exe`), and so does mpv.

## 0.27.0 - 2026-10-10

### Added
- **Media keys (MPRIS)**: the app shows up as a media player on D-Bus, so media keys, the
  desktop's player widget, headphone buttons, KDE Connect and `playerctl` show the playing video
  (title, channel, thumbnail, position) and control it, without any setup; while casting they
  drive the receiver.

## 0.26.0 - 2026-10-10

### Added
- **Clickable timestamps, links, #tags and @handles** in the Description tab and in comments:
  `12:34` (or `1:02:03`) jumps the video there, also while casting, and starts it if it is paused
  or not loaded; a `#tag` runs a search for it; an `@handle` opens that channel; YouTube links
  (videos, channels, playlists) open in the app, other links in the browser.

## 0.25.0 - 2026-10-10

### Added
- **Downloads tab**: the videos you saved with the Download button, newest first, with a filter.
  They play from the file, so also offline and logged out; right-click → "Delete downloaded file"
  deletes one. It appears once something is downloaded; Settings → Downloads tab hides it.
  Videos downloaded before this version aren't listed.

## 0.24.0 - 2026-10-10

### Added
- **Description tab** under the player, next to Recommended: the video's description, fetched
  (with yt-dlp, so no login needed) when you open the tab. Settings → Description turns it off.

## 0.23.1 - 2026-10-10

### Changed
- The README marks the project as **alpha**: a status badge and a short note at the top.

### Fixed
- **Switching videos while casting**: picking another video in the cast view played it here and
  dropped the cast controls (and an age-restricted video asked for cookies). It now goes to the
  receiver, which plays it with its own login, and the cast view stays.
  While the receiver loads it, the view no longer flips back to the old video or closes as
  "Cast ended".

## 0.23.0 - 2026-10-09

### Added
- **Live indicator**: live streams get a red LIVE badge on their thumbnail in every list and a LIVE
  chip beside the playing video, and show "N watching" instead of a view count.
- **Live tab**: Subscriptions has **Channels | Live (N)** at the top; Live lists the streams that
  are on now from all your subscriptions (the group chips narrow it). Channels also get a **Live**
  tab (their streams) next to Videos and Shorts.
- **Back / forward buttons** first in the row under the progress bar (and Alt+← / Alt+→): go to
  the video you played before, and return, like a browser's. The player's own previous / next
  still follow the list. They can be turned off in Settings → Player buttons ("Back / forward").

## 0.22.0 - 2026-10-08

### Changed
- **License**: new releases are under the GNU AGPLv3 (`AGPL-3.0-only`) instead of MIT, in
  `LICENSE`, `Cargo.toml`, the Nix package and the AUR package. Versions up to 0.21.3 stay MIT.

## 0.21.3 - 2026-10-08

### Fixed
- Playlists failing to load in the right-click menu ("No playlists"), and adding to a playlist
  failing, after the app had been open for a while: the login is kept for the whole run and can
  stop being accepted, so a failed account request is now tried once more with the cookies as the
  browser has them at that moment.

## 0.21.2 - 2026-10-07

### Fixed
- Removing a video from a playlist removes that one entry. It used to remove every copy of the
  video, so deleting one of three duplicates deleted all three.
- When YouTube refuses to add or remove a video, the notice says what YouTube answered (its
  status and message) instead of always blaming playlists that aren't yours.

## 0.21.1 - 2026-10-07

### Fixed
- The Save button's playlist list no longer offers playlists you only saved from other people,
  which YouTube refuses to add to ("You did not add it"). It shows what YouTube's own Save menu
  does: your playlists, and Watch later.

## 0.21.0 - 2026-10-07

### Changed
- **Videos start sooner, again**: besides the row under the pointer, the app now looks up the
  first rows of the list on screen, the head of Up next and the next video, and reacts to the
  pointer after 0.15 s instead of 0.35 s.
- **yt-dlp stays running**: when it is a Python script (Nix, pip, pipx, distro packages), one
  helper process keeps it loaded and serves lists, search, comments, subtitles and mpv, saving
  about a second per request. Without that (the standalone binary, the AppImage) nothing changes.
- **A faster lookup for ordinary videos** (the manifests it doesn't need are skipped). Live
  streams, premieres and anything unusual always get the full lookup, and are never kept.

## 0.20.0 - 2026-10-07

### Changed
- **Videos start sooner**: the app looks a video's streams up ahead of time, for the row the
  pointer rests on (or the Vim cursor) and for the video Next would play, and mpv uses that answer
  instead of waiting for yt-dlp (about 3 s saved per video). Settings → Player → "Load videos
  ahead" turns it off.

## 0.19.1 - 2026-10-07

### Changed
- Vim mode: click hints moved from `f` to `Shift+F`, so `f` is fullscreen in every mode (Vim mode used `Shift+F` for it before). The in-app key list and the README say so.

### Fixed
- Starting with a link (`unbloated-youtube <link>`) no longer loads the last-watched video first.
- The group buttons in a channel's header show their channel counts, like the group bar of the list.

## 0.19.0 - 2026-10-07

### Added
- **Command line**: `unbloated-youtube <link>` plays a link, in the running app if there is one
  (a small socket in `$XDG_RUNTIME_DIR`, no second window) or in a new one. Commands control the
  running app: `open`, `queue`, `pause`, `play`, `toggle`, `next`, `prev`, `seek`, `status`,
  `raise`, `quit`; `--help` and `--version` too.

## 0.18.0 - 2026-10-07

### Added
- **AppImage**: each release also has an `.AppImage` (with a checksum): one file with yt-dlp
  and deno as fallbacks (your own on `PATH` win). `mpv`, libxkbcommon, the Vulkan loader and a GPU
  driver still come from the system. Built by the release workflow's new
  `appimage` job (`packaging/appimage/build.sh`).

## 0.17.0 - 2026-10-07

### Changed
- **Faster Nix builds**: the flake builds the Rust dependencies as a derivation of their own
  (crane), so a new release recompiles only this app, not all ~730 crates. The flake gains a
  `crane` input.

### Added
- **Nix binary cache job**: the release workflow can build the package and push it to a Cachix
  cache (needs the repository variable `CACHIX_CACHE` and the secret `CACHIX_AUTH_TOKEN`; without
  them it only prints a notice). See the README's *Nix packaging*.

### Added
- **Long lists are cast in full** (up to 2000 videos, was 200): the first 200 go out at once and
  the next chunk is sent when the receiver's queue is within 50 of its end. Needs tg-mpv-bot 1.15
  (`POST /queue`); with an older bot the cast plays the first 200 and says it couldn't add more.
- **Next says where it goes**: when Next (N, the buttons) takes a video from Up next, a notice
  shows "Next from Up next: ..." and the button's tooltip names it, so a playlist that jumps to
  something queued earlier is no longer a mystery.

## 0.16.0 - 2026-10-07

### Added
- **Cast a whole list**: to a receiver with a `url` target (tg-mpv-bot 1.14 or newer) you can send
  an open playlist (the Cast icon in its header), the Up next queue (**Cast all** on the Up next
  tab), or any video and the ones after it in its list (right-click, **Cast from here**). The
  receiver plays them one after another by itself; the cast view shows "3 of 12" and the current
  title, with Previous / Next (also N and P) driving its queue. A playlist can also be cast
  without opening it: right-click it in the Playlists list, then Cast.
- **Right-click a playlist** in the Playlists list: **Play** plays the whole playlist here as the
  queue (no need to open it), **Cast** casts it. An open playlist's header has the same two as
  icons, next to "Add all to Up next". Playing a playlist this way empties Up next first, so Next
  follows the playlist instead of jumping to something queued earlier.
- **Casts go to your YouTube history** (logged in): each video that starts on the receiver is marked
  watched, like watching it here; before, a cast left no trace.
- While casting a list, the **main video area follows the receiver**: picture, title, channel and
  details switch to the video playing on the TV. Stopping the cast leaves that video ready to play here. Up to 200 videos at once. A
  `command` target casts the first video only.

## 0.15.0 - 2026-10-06

### Added
- **Right-click menu on every video**: Copy link, Add to (or Remove from) Up next, Save to Watch
  later, and your playlists in a scrolling list at the bottom, for videos in any list
  (Recommended, History, channel videos, New uploads, Up next, Watch later, search). Logged out it
  has Copy link and Up next.
- **Right-click on the playing video** opens the same menu at the pointer, with extra rows: copy link
  at the current time, loop, speed, subtitles, stats for nerds, open in browser. mpv's window hides
  while it is open, so the thumbnail shows behind the menu.
- The menu's playlists are only the ones you can edit, and a tick marks those that already hold the
  video (click a ticked one to remove it).

### Fixed
- The right-click menus (videos and subscriptions) scroll as a whole when the window is too short
  to show every row; before, only their lists shrank.

## 0.14.0 - 2026-10-06

### Added
- **Version and GitHub link**: the bottom of Settings shows the installed version and a GitHub button that opens the project's page.
- **Cast**: a button next to the player buttons (and **T**) sends the playing video to another
  device by running a command from `config.toml`: one `[cast.<name>]` table with a `command`
  argument list per target, using `{url}`, `{start}`, `{id}` and `{title}`. The command runs in the
  background (60 s limit, never through a shell); on success the local video pauses and the
  notice says "Sent to <name>", on failure it shows the receiver's own reason. The button shows
  only when a target exists, and Settings → Player buttons → Cast turns it off. Built with
  [tg-mpv-bot](https://github.com/antlis/tg-mpv-bot)'s new remote play API in mind (a `curl`
  target), but it works with anything that takes a link (`catt`, `ssh` plus a script, …). One
  video per cast; playlists aren't sent yet.
- **Cast command setting**: Settings → Cast command takes a command line (e.g.
  `catt -d "Living Room" cast {url}`, no token needed) and, when filled, replaces the `[cast.*]`
  targets of config.toml. Arguments split at spaces and quotes, never through a shell.
- **Cast control**: a target with `url` and `token` (a tg-mpv-bot with its remote API on) is also
  controlled from the app. The video area becomes "Casting to <name>" with the receiver's real
  position; Space, J/L, the arrow keys, the progress bar and the play, back and forward buttons
  drive the receiver, **Stop** stops it, and the view closes by itself when the receiver stops
  (finished, or stopped on the TV). Closing the window while casting asks whether to stop the
  receiver too, keep it playing, or cancel. Targets with only a `command` stay fire and forget.

## 0.13.0 - 2026-10-06

### Added
- **Settings → Subtitles**: a switch, the language (or several, `en,ru`; empty uses the system
  language), whether auto-generated and auto-translated captions count, and the size. Settings
  that had a subtitle language keep subtitles on. The CC button's first click turns the
  switch on.

### Fixed
- **Subtitles were missing for many videos**, such as the ones with only auto-generated captions
  or those YouTube serves only to browser-like requests: it answers mpv's own request for the
  caption file with HTTP 429. The app now downloads the captions with yt-dlp (cached for two
  weeks) and gives mpv the file. Without a login YouTube still refuses some videos; the
  subtitle notice says so.
- **Auto-generated captions were out of sync and hard to read.** YouTube writes them as "rolling"
  captions: two scrolling lines, with each new line showing before its words are spoken. They
  are now rewritten from the word times into short two-line phrases, each shown while it is
  spoken.
- Subtitles turned off with the CC button (or V) stayed off for every later video, though the
  language setting was still on. Each new video now starts with subtitles on again.

## 0.12.0 - 2026-10-06

### Added
- **Subtitles**: a CC button next to the player buttons (and the V key) turns subtitles on and
  off. The first use picks your system language; Settings → Other → Subtitles changes it, and
  several languages work (`en,ru`). The language setting now also makes yt-dlp fetch
  auto-generated and auto-translated captions, which mpv ignored before, so most videos have
  subtitles. A Settings → Player buttons toggle hides the button.
- **Pasted channel and playlist links open in the app**: `/@handle`, `/channel/UC…`, `/c/…`,
  `/user/…` and `/playlist?list=` links (in search, or with Ctrl+V) open that channel or
  playlist in the left column; video links play as before.

### Changed
- With nothing playing and logged out, the Recommendations pane shows the channel of the
  video waiting in the player, instead of repeating the home list.
- When the saved login stops working (the browser profile is gone, or YouTube no longer accepts
  the cookies), the account lists say so, and Settings → Account shows the Connection problem
  state with *Try again* and *Choose another browser*, instead of only failed lists.

## 0.11.0 - 2026-10-05

### Added
- **Play a YouTube link**: paste it into search and press Enter, or press Ctrl+V outside a
  text field to play the link on the clipboard (`watch?v=`, `youtu.be/`, `/shorts/`,
  `/live/`, `/embed/`; a start time from `t=` is honored, e.g. `t=1m30s`). The shortcut
  help lists it.
- **The repository is a Nix flake**: `nix profile install github:antlis/unbloated-youtube`,
  `nix run github:antlis/unbloated-youtube`, or the package / overlay as an input of a
  flake-based NixOS or home-manager config. It uses the same package and the same pinned
  nixpkgs as `default.nix`.

## 0.10.0 - 2026-10-05

### Added
- **Connect YouTube** (offered on first run, then in Settings → Account): pick a browser and
  the app reads that browser's own YouTube session — you sign in in your own browser, no
  password is ever asked or stored — then checks it in three steps (browser profile found,
  YouTube session valid, subscription feed reachable) and shows the account. **Log out**
  forgets the app's copy — and for a `config.toml` login comments those lines out instead
  (uncomment them to return). An exported `cookies.txt` can be imported under Advanced
  instead; a hand-written `config.toml` login still wins over the app's choice.
- Chromium's cookies live in the system keyring, which yt-dlp sometimes can't read on its
  first try (`cannot decrypt v11 cookies`): the login now retries with an explicit keyring
  suffix (`brave+gnomekeyring`) and remembers the spec that worked in `auth.json`.
- **An anonymous home feed** while logged out: YouTube's own home, trending and popular
  pages need a login, so instead the app shuffles random topic searches (music, gaming,
  documentaries, cooking, …) into a mixed video list — a new mix with each refresh, cached
  for the next logged-out launch.

### Changed
- Account lists that need a login now say "This list needs your YouTube account. Connect it
  in Settings → Connect YouTube." instead of showing the `config.toml` path to edit by hand.
- **Logged out, the app starts on the Connect YouTube screen** (dismissable with "Continue
  without account") and the account lists — subscriptions, feed, history, playlists,
  recommendations, Watch later — are not offered. Local data (groups, searches, resume
  positions) stays; the caches return with the next login.
- **Logged out, the header's account tabs are replaced by a Home pill and a Sign in button**
  (which opens Settings). Settings hides the
  toggles that do nothing without a login. The left column and the Recommendations pane show the
  anonymous feed instead, and the previously watched video is no longer restored — a
  logged-out launch starts with a clean player.
- **A video waits in the player without playing**: logged out, a random one from the
  anonymous feed; right after the first Connect, the latest one from your YouTube history.
- Settings → Account is always the first section (it used to move to the bottom once
  connected).
- **The History tab shows when you watched**: each YouTube history entry has its day
  ("Today", "Yesterday", "Saturday", …) in its details line, and the list follows YouTube's
  own order, then what only this app has seen. It is read from YouTube directly (with
  yt-dlp as the fallback), so it now includes Shorts (shown with the Shorts setting) and the
  most recent days, which yt-dlp's history missed. With Shorts on, History has Videos and
  Shorts tabs, so Shorts don't bury the videos.

### Fixed
- Videos that were only shown in the player (the random one logged out, the latest history
  video after Connect) are no longer loaded into mpv, whose `mark-watched` would have added
  them to your YouTube history without you playing them.
- Recommendations never loaded after connecting from Settings (the pane stayed a skeleton
  until a restart); the home feed now loads as soon as the connection is verified.
- A first Connect that fails is rolled back, so the account tabs no longer appear empty; the
  error now says what went wrong (no browser profile, browser not signed in to YouTube) and
  the panel says the check can take up to half a minute.
- Concurrent cookie exports (the Connect check next to a like/subscribe lookup) shared one
  temp file and failed with "couldn't read browser cookies"; each export has its own now.
- When the keyring retry fails, the first export's cookies are used instead of failing.
- A slow cookie export can no longer write a login back after logging out, and account
  fetches still running at log out no longer refill the cleared lists.
- An imported `cookies.txt` is created private (0600) from the start.
- The embedded video no longer floats above the Connect YouTube screen as a black rectangle
  (the mpv child window stacked over the overlay).
- Logging out stops the playing video and clears it from the player and lower pane, instead
  of leaving it running behind the connect screen.

## 0.9.0 - 2026-10-03

### Added
- **Watch later button** (and `W` / `w` in Vim mode) next to Save to playlist: adds the playing
  video to Watch later in one click. Every video in every list also gets a Watch later button on
  hover, so you don't have to open a video first. One Settings toggle, on by default.
- **Watch later tab** under the player (Settings → Watch later tab, off by default, needs your
  login): your Watch later list, fetched when you open the tab, with a remove button on each row.
  The lower-pane number keys now run 5–9.
- **Remove from history**: hover a video in History or Continue watching and click the trash icon.
  It forgets the entry (and its resume position) here; YouTube's own history is not changed.
- **Groups in the right-click menu**: right-click a subscribed channel to see every group with a
  tick on the ones it is in, and click one to add or remove it. Unsubscribe stays at the top; a
  long list of groups scrolls, and the menu stays inside the window. A folder icon in the channel
  list marks channels that are in a group (hover for the names).
- **A count badge on a channel's folder button** shows how many groups it is in; hover for names.
- The Open in browser tooltip shows its hotkey.
- The comments list ends with "All N comments shown" when there are no more to load, and its
  loading placeholder no longer shows thumbnails.

### Fixed
- The header's Search, Refresh and Settings tooltips open to the left, so the video no longer
  covers them.
- The window opens no bigger than the screen (at 1280×800 it could be taller than a scaled
  display, putting the bottom of the right column, such as Load more comments, off-screen).
- The channel right-click menu stays inside the left column, so the video no longer covers it.

## 0.8.2 - 2026-10-03

### Added
- **Automatic AUR publishing**: each release tag now updates the `unbloated-youtube-bin` package
  on the AUR (`packaging/aur/publish.sh`, run by the release workflow).

## 0.8.1 - 2026-10-03

### Added
- **MIT license** (`LICENSE`), also included in the release archive.
- **AUR package files** (`packaging/aur`, `unbloated-youtube-bin`), installing the prebuilt binary.

## 0.8.0 - 2026-10-03

### Added
- **`O` opens the video in your browser** (`o` in Vim mode), like the Open in browser button.
- **Prebuilt Linux binary** on each GitHub release (x86_64, glibc 2.35 or newer), with a desktop
  entry and icon, so you don't have to compile it.
- **Nix package** (`default.nix`, `package.nix`): installs the app with mpv, yt-dlp and deno on
  its `PATH`, plus the desktop entry and icon.

## 0.7.0 - 2026-10-03

### Added
- **Comments tab** under the player, off by default (Settings → Comments). The top 40 comments
  are fetched only when you open the tab, once per video; "Load more comments" at the bottom
  fetches 40 more.

## 0.6.0 - 2026-10-03

### Added
- **Hover controls on the video**: a YouTube-style bar appears when the pointer is over the video
  and hides after a moment: a seek line, play/pause, previous/next, mute and volume, the time,
  ±10 s, speed, picture-in-picture and fullscreen. While it is on, the playback row under the video
  is gone (the account/action buttons stay); turn it off to get the two button rows back.
  Settings > Player > *Hover controls on the video* (on by default), independent of mpv's own
  controls. It is a small Lua script, `src/controls.lua`, run by mpv, because the video is a native
  window that the app can't draw over.

### Changed
- **mpv's own controls and key bindings are off over the video by default**: no on-screen
  controller on hover, no mpv hotkeys, and the app's shortcuts now also work while the pointer is
  over the video. Settings > Player > *mpv controls and hotkeys* brings them back. The
  picture-in-picture window always keeps them, since it has nothing else.
- `f` and `Esc` leave fullscreen from the app, and a double click still toggles it.

## 0.5.0 - 2026-10-03

### Changed
- One tab scheme for both columns: numbers `1`–`4` pick the header tabs and `5`–`7` the lower
  pane's (Recommended, Chapters, Up next), and `[` / `]` cycle through all seven in that order,
  wrapping around, in regular and Vim mode. **`[` / `]` used to step only the lower pane's tabs.**

## 0.4.0 - 2026-10-03

### Added
- **Keyboard focus ring**: `Tab` / `⇧Tab` move a visible ring through every clickable thing, the
  left column first and then the right one; `Enter` or `Space` presses what has the ring, `Esc`
  or a click clears it. Works in regular and Vim mode; the click targets are the same ones hint
  mode uses, so they are now collected in regular mode too.

## 0.3.0 - 2026-10-03

### Added
- **Copy link at the current time**: a clock button after Share, `⇧C` (`y t` in Vim mode); the
  link opens the video at the current position (`?t=`). Switch in Settings > Player buttons.
- Right-click a channel in Subscriptions for a menu with **Unsubscribe** (asks for a second click
  to confirm). The menu closes by itself 2 seconds after the pointer leaves it, or on Esc or a click elsewhere.
- **Lower pane tab keys**: `[` and `]` switch between Recommended, Chapters and Up next (both modes).
- **Tab keys**: `1`–`4` jump to Subscriptions, Playlists, History and Settings (as shown), in
  both regular and Vim mode.
- **Player full height** with `⇧E`: hides the lower pane, the counterpart of `E`.
- **Collapse the right column** with `⇧B`, or by dragging the divider to the right edge. Only one
  column is hidden at a time.
- **Collapse the left column** with `B` (`b` in Vim mode) or by dragging its divider to the window
  edge; drag it back out to restore your width. Search, filter and tab keys bring it back.

### Changed
- The divider between the player and the lower pane (Recommended, Chapters, Up next) can be
  dragged all the way up, and `E` (`e` in Vim mode) toggles the lower pane to the full height of the
  right column. The video window hides itself when there is no room for it.
- Player buttons are in two rows again: playback and volume on top, account and other actions
  (subscribe, save, like, download, share, share at time, open in browser) below. The time stays
  beside the views and date.

### Fixed
- `j`/`k` in Vim mode: going up now scrolls the list back, so the selected row can no longer
  end up out of view.

## 0.2.0 - 2026-10-03

### Added
- **Volume**: mute button and a ten-step volume bar next to the speed button (hide it in
  Settings > Player buttons > Volume), `↑`/`↓` keys (`+`/`-` in Vim mode) that also work with
  the pointer over the video, listed in the `?` cheat sheets. The volume is remembered.
- **Open in browser** button: opens the video's page in your default browser
  (Settings > Player buttons > Open in browser).
- **Chapters tab** under the player (Settings > Show > Chapters): a clickable list of the
  video's chapters that highlights the current one. It appears only for videos with chapters.

### Changed
- The playback time moved to the right end of the views and date line, which keeps all
  player buttons in one row. The "Loading…" text next to it is gone; the red bar shows loading.
- The player pane has a minimum height so the controls always fit under the video.

## 0.1.0 - 2026-10-03

First tagged release. It includes everything under "Development history" below, plus:

### Added
- **Light theme**: Settings > Show > Light theme. Applies immediately and is remembered.
- **Video info**: views, upload date and channel subscriber count, each with its own switch in
  Settings > Video info. The playing video shows `views · date` under its title and the
  subscriber count on its channel chip (needs the login). Lists show view counts where yt-dlp
  provides them (search, playlists); the channel list shows subscriber counts.

### Fixed
- View count missing for videos uploaded in the last day or so (YouTube omits the short form).

## Development history before 0.1.0

### 2026-10-03

#### Added
- Filter any list as you type (Ctrl+F): channels, playlists, a channel's or playlist's videos,
  history. Local and instant.
- Resizable *Continue watching* in History (drag bar).
- Remove a video from a playlist (trash icon on hover; in Liked videos it unlikes).
- Add a whole playlist to Up next.
- Notices as toasts in the bottom-right corner, fading after a few seconds.
- Text fields: real cursor, Home/End, word jumps, Shift selection, Ctrl+A/C/X/V.
- Picture-in-picture: play in a small always-on-top mpv window.
- Channel groups: filter Subscriptions and New uploads by group.
- Mute a channel in New uploads; desktop notifications for uploads of channels with the bell on.
- Shorts tab, keyboard control, Up next queue, watched state, Vim mode with click hints.
- Copy-link hotkeys: `C`, or `yy` in Vim mode.
- Clickable channel chip under the player.
- `./run` launcher that caches the nix-shell environment.
- Full title on hover for truncated titles.
- README: motivation, features, settings, keys, architecture.

#### Changed
- Search is a mode instead of a tab.
- Compact channel header with icon buttons.
- Group bar: full-width filter on top, group chips with dim counts below.
- Left and right headers have the same height when window buttons are on.
- Shortcuts sheet scrolls when it doesn't fit the window.
- Clearer like/dislike/save feedback; refused playlist edits say why.

#### Fixed
- Playlists now load in full and saving to one confirms with a notice.
- "N new" tooltip no longer cropped by the video.
- Black video after changing player settings.

### 2026-10-02

First version: yt-dlp listings with settings, history and caches; a single mpv embedded in the
window over IPC; account actions (subscribe, like, dislike, save to playlist) through
InnerTube; built-in SVG icons; the GPUI interface.
