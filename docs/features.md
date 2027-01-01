# Features

Everything the app can do today. For installing it see [install.md](install.md); for logging in, [login.md](login.md).

## Custom recommendations

Pick the subjects you want to explore in the **Recommended** tab in the left menu.
You can build a feed without signing in.

1. Open **Settings → Recommendations** and select **Custom topics**.
2. Enter topics separated by commas, such as `woodworking, jazz guitar, space documentaries`.
3. Press **Enter** to see your mix.

GPUTube searches YouTube for up to five of your topics on each refresh and removes duplicate
videos. If you enter more than five, it picks a random set each time.

- **Mix topics evenly** alternates between topics so you see a little of each before scrolling.
  Turn it off to group results by topic.
- **Hide watched videos** skips videos you've finished on this device and videos in the
  YouTube history GPUTube has loaded.

Switch to **YouTube** for your home feed or **Disabled** to hide the tab. When signed out,
choose **Default** for uploads from the current channel or the anonymous mix. Your topics
stay saved on this device whichever mode you choose.

- **Remove or block recommendations**: right-click a video in **Recommended** (or use its **More** button) and choose **Remove from recommended** or **Don't recommend this channel**. The change applies immediately across YouTube home, custom topics and the anonymous mix, survives restarts, and offers **Undo** in a toast. When signed in and YouTube provides feedback tokens, the same action is sent to YouTube once the Undo window expires unless undone. **Settings → Recommendations** lists removed videos and blocked channels with **Restore**, **Unblock**, **Restore all** and **Unblock all** so choices can be reversed.
- **Filter Recommended**: the **Filter recommended** box above the list (Ctrl+F) narrows the feed by title or channel as you type; Escape clears it. When signed in, YouTube's own filter chips (for example **All**, **From this series**, **From a channel**, **Related**) appear under the box from the home-feed response, with **All** active by default. Choosing a chip replaces the list with that chip's feed and its own pagination; slow answers from an earlier chip are discarded, and **All** restores the normal feed. Chips are not shown for custom topics, the signed-out anonymous feed or fallbacks. Chips are direct-selection and work with the mouse or Tab/Shift+Tab and Enter/Space.

## Browsing

- **Left menu tabs**: the menu column's tab row (on the right by default) holds **Recommended**, **Subscriptions**,
  **Playlists**, **History**, **Downloads**, **Watch later** and **Up next** in that order
  (each shown when enabled and available; **Recommended** leads and is the default). **Up next**
  is always in the menu; **Watch later** needs a login or Local only and is off by default
  (Settings → Browsing). **Description** and **Comments** stay under the player.
  **Settings → General → Startup tab** chooses which left-menu tab is selected at launch; a
  hidden or unavailable choice falls back to the first visible tab.

- **Workspace tabs**: open a second tab with **Ctrl+T** (opens a fresh Home / Subscriptions page) or **Open in new tab** in any video's right-click/More menu, or hold Ctrl/Cmd and click a video row. The tab strip appears as soon as a second default-top tab exists, is always visible when placed on another side, stays visible after changing tab placement even back to Top with one tab, and can be hidden entirely with **Tab position → Hidden** (shortcuts and Ctrl+K switching still work). **Ctrl+W** closes the active tab (in Vim mode use **Ctrl+Shift+W** to keep Ctrl+W for resizing), **Ctrl+Shift+T** reopens recently closed tabs, and **Ctrl+Tab / Ctrl+Shift+Tab** or **Ctrl+1–9** switch. Each tab remembers its left page, channel/playlist, search, filter, scroll position, lower-pane tab and open video; the shared embedded player resumes that tab's video at its saved position, while account, Up next, downloads and caches stay app-wide. Settings → Appearance → **Tab position** places the strip at **Top**, **Bottom**, **Left** or **Right**; **Vertical tabs** switches between **Icons** (narrow initials rail), **Expanded** (wide names) and **Reveal on hover** (a slim edge that opens on hover). Truncated tab titles show the full video/page name on hover, close with the × in
  horizontal/expanded strips or middle-click in compact mode, horizontal strips add an **All tabs** popover for many tabs, and
  Ctrl+K includes open workspace tabs and New/Close/Reopen/Next/Previous tab commands. The
  **Reveal on hover** vertical rail expands and collapses smoothly when **Animations** is on.

- **Quick jump (Ctrl+K)**: a fuzzy command palette for moving around without hunting through tabs. Start typing a channel, playlist, recent or queued video, tab, Description or Comments panel, Settings page or command (Search, Filter, Cinematic, Autoplay, Keyboard shortcuts, Refresh, Hide/Show columns); arrow keys or Tab (also Ctrl+N/P or PgUp/PgDn) choose a row, Enter opens it, and Esc closes the palette back to where focus was. Results rank title matches above details, titles can match out of order (for example `hme` for Home), and multiple words all have to match. Prefix a query with `@` for channels, `#` for playlists, `:` for Settings, `>` for commands/actions, or `/` to search YouTube; typed aliases such as `wtl` (Watch later), `cy` (Cinematic) and `app` (Appearance) rank first, and an empty palette puts recent and frequent jumps first. When local matches are thin (or after `/`), quick jump searches YouTube in the background for matching channels, videos and playlists, grouped under Channels / Videos / Playlists with loading and error feedback; answers are cached briefly and selection stays put while results arrive. When a video is open, its actions are included: **Copy link**, **Copy link at current time**, **Open in browser**, **Save to Watch later**, **Save to playlist**, **Add/Remove from Up next**, **Download**, **Play in separate window**, and **Like/Dislike** (when account status is available). Paste a YouTube video, playlist or channel link (or `yt:<id>` / `id:<id>`) to show it at the top; video links also offer **Add to Up next**, **Save to Watch later**, **Save to a playlist…** and **Open in browser**. Settings → **Quick jump** controls which categories (tabs, channels, playlists, videos, player panels, Settings pages, current-video actions, commands, pasted links, live YouTube search) are included. Individual Settings toggles, choices, text fields and actions are also results: picking one opens its page, scrolls to the row and highlights it.

- **Scrollbars** under Settings → Appearance controls visibility across lists, panels, and menus.
  **On hover** (default) shows a bar while the pointer is over a scrollable area.
  **Always visible** keeps it visible whenever content overflows. **Hidden** leaves
  wheel, touchpad, and keyboard scrolling available. Drag the thumb or click the track to move.
- **Subscriptions as a channel list**: avatars, A–Z, with channels that have new uploads on
  top with an unseen count. Click a channel for its videos (**Videos | Shorts | Live |
  Playlists | About** tabs). **Playlists** lists the channel's playlists and opens them in the
  Playlists tab; **About** shows the channel profile card (banner, avatar, handle, counts,
  join date and the full responsive description) followed by its links.
- **Live tab in Subscriptions**: **Channels | Live (N)** at the top; Live lists the streams that are
  on now from your subscriptions (the group chips narrow it), each with a red LIVE badge.
- **Unsubscribe from the list**: right-click a channel, then confirm with a second click.
- **New uploads**: one feed of the latest videos from all your subscriptions.
- **Channel groups**: put channels into groups (e.g. *Music*, *Tech*) and filter the channel
  list and the New uploads feed by group. Right-click a channel to tick the groups it belongs to;
  a folder icon in the list marks channels that are in a group (hover for the names). Groups are
  kept only in this app (`groups.json` in the data folder), not on YouTube.
- **Mute a channel**: hide its uploads from New uploads without unsubscribing.
- **Hide videos by keyword**: Settings → Advanced → Hide videos with words takes comma-separated words or
  phrases (`reaction, prank, #shorts`); a video whose title says one, as a word of its own
  ("art" hides "Art school", not "start"; list "reactions" too if you want both), is hidden from
  feeds, channels, recommendations, Live and search, and gets no upload notification. Your own
  lists (History, Up next, Watch later, Downloads, your playlists) are left alone.
- **Upload notifications**: turn the bell on in a channel's header to get a desktop
  notification when it uploads (checked every 5–60 minutes, configurable).
- **Playlists**: Watch later, Liked videos and your own playlists, loaded in full.
- **History**: *Continue watching* (started but not finished, with remaining time, a count and
  **Hide/Show**, resizable with a drag bar), then your YouTube history in YouTube's own order,
  each entry with the day you watched it ("Today", "Saturday", …), then what only this app has
  seen. Local history rows show when they were watched ("Today, 14:32", "Dec 20, 14:32"). With
  Shorts on, Videos and Shorts have their own tabs. **Remove from history** hides the row with
  an **Undo (Ctrl+Z)** toast that restores its exact position, finished state, watched time and
  local progress; the toast says when YouTube's own history may sync the entry back on refresh.
- **Local only mode**: Settings → Advanced → **Local only** uses subscriptions, playlists and history
  stored on this device instead of your YouTube account's, even while you are signed in. Local
  subscriptions can be added/removed from channels and videos; local playlists can be created,
  renamed, deleted and filled from the Save menu, with a built-in **Watch later**; history and
  continue-watching use the local store. Nothing is written to YouTube while it is on (likes and
  dislikes are YouTube-only and hidden; signing in still works for account-only playback).
  Switching Local only off restores your account lists; the local lists stay on disk in
  `local_subscriptions.json` and `local_playlists.json`. Signed out, Local only also makes the
  Subscriptions and Playlists tabs available without a login.
- **Import data**: the welcome/login modal and Settings → Account offer **Import data** alongside
  **Sign in with Google** (InnerTube TV device code) and **Use browser cookies**. Paste a FreeTube
  `.db`, YouTube Takeout (`subscriptions.csv`, `watch-history.json`, OPML) or NewPipe JSON file,
  preview the counts of new and already-present items, and import subscriptions, playlists and
  history into the local stores without an account. Existing local data is kept, duplicates are
  skipped, and importing turns Local only on.
- **Search**: a search mode with recent searches. Nothing is sent to YouTube until you press
  Enter. **Filters** opens a direct-selection panel for sort (relevance, upload date, views,
  rating), upload date, length and type (videos, any, Shorts only); the active count and
  **Reset filters** appear beside it, and Esc closes the panel before leaving search.
  YouTube's own search API gets the filters as InnerTube params; the yt-dlp fallback still
  filters length and Shorts.
- **Play a YouTube link**: paste it into search and press Enter, or press Ctrl+V anywhere
  outside a text field to play the link on the clipboard. Understands `watch?v=`, `youtu.be/`,
  `/shorts/`, `/live/` and `/embed/` links, with a start time from `t=` (`90`, `1m30s`). Channel
  links (`/@handle`, `/channel/UC…`, `/c/…`, `/user/…`) and playlist links (`/playlist?list=`)
  open that channel or playlist in the menu column.
- **Cast**: a button (and **T**) sends the playing video to another device by running a command you
  set up per target in `config.toml`, for example a TV box running mpv ([see below](integrations.md#cast-targets)).
- **Subtitles**: subtitles are off by default. A CC button next to the player's other buttons
  (or **V**) turns them on or off and keeps that choice for later videos. Settings → Playback → Subtitles has the
  on/off switch, the language (or several, `en,ru`; empty uses your system language), whether
  YouTube's auto-generated and auto-translated captions count, and the size. The captions are
  downloaded with yt-dlp (and cached for two weeks), because YouTube refuses to serve them to mpv
  itself. Auto-generated captions are rewritten into short phrases that follow the speech
  (YouTube's own file scrolls two lines and shows words early). When YouTube rate-limits
  auto-translated captions (HTTP 429), the original-language auto-captions are used instead. For
  some videos YouTube also refuses yt-dlp without a login: Connect YouTube for those.
- **Filter any list as you type** (Ctrl+F): channels, playlists, a channel's or playlist's
  videos, history. This is local and instant, with no request to YouTube.
- **Video info**: views, upload date and subscriber count for the playing video (needs your login),
  view counts in lists that provide them, subscriber counts in the channel list. Each is a Settings toggle.
- **Video rows**: **Compact** (64 px, default) and **Comfortable** (84 px, two-line titles)
  densities under Settings → Appearance → *Compact video rows*. Duration sits on the thumbnail with
  partial progress; watched thumbnails dim while titles, metadata and progress stay readable.
  The playing row shows a speaker marker and accent bar, selected rows keep their own
  background, and Tab draws a separate focus ring. Every row has a visible **⋯ More** button,
  reachable with Tab/Enter (or Vim hints), opening the same contextual menu as right-click:
  queue, Watch later, playlist actions, History removal, download and copy actions. Hovering a
  row also shows quick Add to Up next / Watch later buttons without reserving a hidden rail.
- **Recommendations continue as you scroll**: reaching the bottom of the signed-in home feed
  fetches YouTube's next continuation page and appends only new videos, showing a loading footer
  like History while it runs.
- Lists appear instantly from a local cache and refresh in the background; long lists stream
  in as yt-dlp produces them. History stays virtualized with thousands of entries (rolling
  1,000-entry local history), and visible rows share one history lookup for progress, finished
  state and watched time. Failed loads offer **Retry** (and **Open Settings** when the login
  needs reconnecting); a filter with no matches offers **Clear filter**, and an empty Shorts
  History offers **Show Videos**. Closing a menu or picker returns the Tab focus ring to the
  control that opened it.

## Playlists done right

- **Save to playlist** opens a picker **with search**: type a few letters, press
  Enter. On wide windows it takes the menu column's place on whichever side it sits (left or
  right according to **Column layout**), keeping the player column's width and position
  unchanged, so the video and its description/comments stay put; its × button or Escape
  restores the menu. On narrow windows it overlays the player column. It lists the playlists you can add to (what
  YouTube's own Save menu offers) and Watch later, not the ones you only saved from other
  people; those stay in the Playlists tab. In Local only mode it lists your local playlists and
  Watch later instead.
- **Remove from playlist**: right-click a video in an open playlist or use its **⋯ More**
  button, then **Remove from …** (in Liked videos this unlikes it). It removes that one entry;
  if the video is in the playlist several times, the first copy goes.
- **Create, rename and delete your playlists**: **+ Playlist** in the Playlists tab makes a new
  private one; right-click a playlist for **Rename** and **Delete** (asks for a second click;
  the videos themselves stay on YouTube). In Local only mode these edit local playlists and the
  videos stay on disk.
- **Save the Up next queue as a playlist**: the **Save as playlist** chip in Up next asks for a
  name and makes a private playlist of the queue.
- **Remove watched from Watch later**: one chip takes out everything you have finished or have in
  your YouTube history (asks for a second click).
- **Playlist settings**: right-click one of your playlists for **Edit description** and
  **Make public / unlisted / private** (the one it already has is left out).
- **Who can see a playlist** shows as an icon in the Playlists list: a lock (private), a link
  (unlisted) or a globe (public). The **Mine** and **Saved** chips show only your own playlists or
  only the ones you saved from other people.
- **Add a whole playlist to Up next** with one button in the playlist header.
- **Right-click any video or use its ⋯ More button** (Recommended, History, a channel's videos,
  New uploads, up next, Watch later, search results): **Cast** targets (when configured), **Open
  in new tab** and **Play in separate window**, **Open in browser**, **Download** (or **Delete
  downloaded file** once saved), **Copy link** and **Copy link at current time** together, **Add
  to Up next** (or remove it),
  **Remove from recommended** and **Don't recommend this channel** on Recommended rows, **Save to Watch later**, and below a divider your own playlists in a scrolling list (the ones
  YouTube's Save menu offers), ticked where the video already is; a filter field narrows the
  playlists, and clicking one adds the video or a ticked one removes it. History rows also offer
  **Remove from history**; open playlists offer **Remove from …**. Cast, Open in browser, Download,
  Copy link and Copy link at current time follow their toggles under Settings → Controls (all
  on by default). Escape or a click elsewhere closes the menu, and while it is open Tab moves the
  focus ring through its actions.
- **Player menus**: the hover-bar gear (also in fullscreen) opens the settings panel anchored to
  the video's bottom-right: quality, playback speed, audio track (when there are several), Audio
  only, loop and sleep timer. Right-clicking the playing video opens the same video context menu
  at the pointer with Loop and **Stats** first, then Cast, Open in new tab, Play in separate
  window, Open in browser, Download, Copy link, Copy link at current time, Up next, history and
  Watch later actions. On
  X11 the menus open over the still-playing video; they stay open until an outside click or Escape
  (which closes the menu first, then leaves fullscreen on mpv). Right-clicking the player
  surface also opens the menu before playback starts (thumbnail, loading or idle), so Copy link
  and the other video actions remain reachable.
- A notice confirms every action (or says why YouTube refused it, e.g. for playlists you
  saved from someone else, which you can't edit). Notice toasts, including error messages,
  carry copy and dismiss buttons: copy puts the full message on the clipboard without
  selecting it, and dismissing closes the toast immediately.

## Player

- mpv **embedded in the window**, with chapters, time display, prev/next, ±10 s, fullscreen and speed.
  Hover over the seek bar on the video for a preview when available, including chapter boundaries,
  the hovered chapter title and colored SponsorBlock segment blocks with category labels and
  swatches when SponsorBlock is enabled. With hover controls disabled, click the seek bar below the
  video to jump to a position; chapter ticks and segment colors still show there.
- **Player action row**: the channel avatar, name, subscriber count and **Subscribe** pill sit beside one
  wrapping toolbar: Like / Dislike counts, icon-only **Save** and **Watch later**, **Refresh**, the
  previous/next arrows, and any shown player settings, subtitles or **In this video** buttons. Views,
  date and DeArrow source stay under the title; the elapsed/total time line and empty metadata row
  are omitted there. Controls wrap to the left edge in a narrow pane. Hovering the channel shows its
  name above "Show this channel's videos". The seek bar shows progress, and with hover controls on
  the hover bar also shows elapsed and total time.
- **Playback errors** show inside the video square with a plain-language explanation of what
  failed and likely causes — anonymous-playback or verification blocks, repeated 403/429
  rejections, unavailable/private/removed videos, network failures, or a stuck/stalled player —
  plus the underlying player detail when available. **Retry** starts a fresh lookup at the saved
  position, **Open in browser** opens the video on YouTube, and **Copy error** copies a plain-text
  report with the explanation, player detail and video URL for filing a bug. Long details scroll
  inside the square while the actions stay pinned at the bottom.
- **mpv source** appears under Settings → Playback.
  Direct is the default. Native SABR (experimental) uses a separate
  [helper](../tools/sabr-probe/README.md) with no WebView. It can add up to
  eight seconds of startup delay before falling back to Direct if the helper
  cannot open the stream. Real YouTube compatibility remains unverified.
- **Hardware decoding** uses copy-back for embedded Linux X11 video to avoid
  black frames with some VAAPI/EGL drivers. This adds a frame copy. Custom
  mpv arguments take precedence, including `--hwdec=auto-safe` to try zero-copy.
- Opens on **the last video you watched, at the position you left it**; every video resumes
   where you stopped.
- **Fast startup** paints and accepts keyboard input before local stores and browser detection
  finish loading off the UI thread; `GPUTUBE_TIMING=1` logs process start, first paint, first
  keyboard input and first usable list. The player script and JavaScript runtime warm at launch,
  and hovering a video or queueing Up next prefetches its player response, so the first frame
  appears sooner.
- **Up next** queue (add with the `+` on any row); otherwise Next/autoplay continues through the
  list you picked the video from. When Next takes a video from Up next, a notice says so (and
  the Next button's tooltip names it).
  Playing a whole playlist (the **Play** icon in its header, or right-click, **Play**) when
  Up next is non-empty asks first: **Keep Up next and play (K)** lets the playlist play through
  first while leaving Up next intact for afterward, **Replace Up next and play (R)** clears the
  old queue, and **Esc** cancels without changing anything.
- **Picture-in-picture**: move playback into a small always-on-top mpv window and keep
  browsing.
- **Play in separate window** (right click on a video, in a list or on the player): the video
  in an mpv window of its own, from where you left it, while the app's player keeps what it
  plays: two videos at once, or one kept on another screen. mpv's own controls and keys; the same
  quality, login and SponsorBlock settings; it closes with the app.
- **Volume**: mute button and a volume bar in the player controls, or `↑`/`↓` (`+`/`-` in Vim
  mode), also while the pointer is over the video. Remembered between runs.
- **In this video** in the player controls is a picker with **Chapters** and **Transcript** tabs
   for videos that have chapters: click one to jump there while keeping the picker open; the
   current chapter is highlighted and kept in view. On wide windows it takes the menu column's
   place on whichever side it sits without changing the player column's width or position (narrow
   windows overlay the player column); its × button or Escape restores the menu. Chapter rows show the title above its time. Chapter titles and times can be selected
   and copied with Ctrl+C.
- **Description tab** under the player (Settings → Browsing turns it off): the video's
  description, fetched when you open the tab. Timestamps in it (`12:34`, `1:02:03`) jump the
  video there, `#tags` are searched for, `@handles` and YouTube links open in the app, and other
  links in the browser; the same works in comments.
- **Likes and dislikes** of the playing video, from the
  [Return YouTube Dislike](https://returnyoutubedislike.com) project: YouTube hides dislikes, so
  the number is the project's estimate. When the Like and Dislike buttons are on they form one
  YouTube-style segmented pill with the counts beside each icon (hidden while loading or when
  zero); without those buttons the counts stay in the line under the title ("412 likes · 23
  dislikes"). Works logged out too. The request tells the project which video you watch;
  Settings → Browsing turns it off.
- **Better titles and thumbnails (DeArrow)**, off by default: titles and thumbnails the
  community wrote to replace clickbait ones, from the [DeArrow](https://dearrow.ajay.app) project
  (by the SponsorBlock authors). Settings → Advanced → DeArrow turns titles and thumbnails on separately. A
  replaced title shows YouTube's own when you hover it in a list, and under it on the player.
  Only what is on screen is asked for, by the first 4 hex digits of the SHA-256 of the video id
  (as the browser extension does), so DeArrow doesn't learn which video; without a submission,
  or when DeArrow can't be reached, YouTube's title and thumbnail stay.
- **Subtitles**: the CC button or **V** toggles subtitles on or off and remembers the choice
  for later videos; subtitles start off. Settings → Playback → Subtitles sets the language(s), automatic
  captions and size; the Transcript tab follows the same language setting.
- **Sleep timer**: the hover-bar gear → Sleep timer: Off, End of this video, or 15 to 90 minutes.
  When the time is up the video pauses (the receiver too while casting); "End of this video"
  lets it finish without autoplay or Up next starting another. The corner shows what it waits
  for ("Sleep in 23 min"); the same menu turns it off.
- **Quality picker**: the hover-bar gear → Quality shows the playing quality and a
  list (Auto, 2160p … 144p, Audio only); a pick reloads the video at once from where it was, for
  this video only (the next one plays at Settings → Playback → Max quality again). A height is a maximum:
  a video without it plays the best below. Not for downloaded files or while casting.
- **Transcript tab** in the In this video menu: the video's captions grouped into wrapped,
  multiline paragraphs like YouTube's, with a time badge; the paragraph being said is
  highlighted; drag over text to select it and Ctrl+C to copy. Type a word in the search field
  to see every moment it is said (the word is marked, with a count); click a paragraph or press
  Enter to jump there. A **Sync to video time** button scrolls back to the paragraph being
  said. Captions are fetched when the video starts (translated and original auto tracks at
  once), so the tab usually opens instantly. It uses the same captions as the subtitles
  (Settings → Playback → Subtitles: languages, auto-generated captions) and the same cache. Settings →
  Browsing hides it.
- **Download queue and manager**: each Download action queues a job instead of starting yt-dlp
  immediately; up to two jobs run at a time and the rest wait in FIFO order. The **Downloads**
  tab opens as the manager: active/queued jobs and failed/cancelled jobs appear at the top with
  a progress bar, percentage, size/speed/ETA when yt-dlp reports them, and Cancel / Retry /
  Remove actions; completed files stay below, newest first, with a filter and Play/Delete (Delete
  asks Yes/No before removing the file; Ctrl/Cmd-click selects multiple rows without playing
  them; **Clear list** and **Remove from list** forget list entries while files stay on disk,
  while **Delete N file(s)** / **Delete all files** ask for confirmation before removing selected
  or every completed file; right-clicking any row in a multi-selection offers **Remove N from
  list** / **Delete N downloaded files** for the whole selection) plus **Open download folder**
  in the right-click menu. A draggable separator under the queue resizes the queue and completed
  panes, and **Retry N failed** retries every failed job at once; yt-dlp's visionOS client
  downloads first, and when YouTube bot-checks or rejects it the job retries through InnerTube
  (the app's login), then `android_producer`; transient network, timeout and 5xx errors retry
  with short bounded backoff. Fallback metadata is written to a private temporary file.
  Rows in other lists show a **LOCAL** badge on the thumbnail of downloaded videos, while
  queued/active rows show **QUEUED** or a percentage beside the title. Downloaded videos play
  from the file, so also offline
  (and logged out). Playlist and channel headers have **Download all** (the active Videos,
  Shorts or Live tab) and a music button for audio-only downloads; video right-click menus,
  the playlist right-click menu and Ctrl+K offer **Download audio only** as well; the full
  list resolves in the background without a 5,000-video cap, skips videos already downloaded or queued, keeps
  playlist/channel batch progress in the manager, and reports a summary. Audio-only jobs use
  the same queue and folders but save only the audio stream (m4a when available). Batch downloads for a playlist or channel go into a folder named after it. Queued,
  active and cancelled jobs are kept for the current session; failed jobs are saved in
  `failed_downloads.json` and restored on next launch with their error and batch, and completed
  files remain in `downloads.json`, both loaded from disk in the background at startup. The tab shows once there is a job or completed download (Settings → Downloads
  hides it). Videos with a downloaded file play from that file even
  when opened from History, a playlist or recommendations. A deleted or moved-outside file drops
  off the list.
- **Comments tab** under the player, off by default (Settings → Browsing): fetched only when you
  open the tab, showing the total comment count, author avatars or monogram fallbacks, pinned
  labels, creator/verified markers, creator hearts, liked/disliked state and like counts.
  **Top** / **Newest** sort controls appear when YouTube offers them. **View N replies** expands
  nested replies under their parent with thread branches from the author avatars; answers that
  start with an `@handle` sit under the reply they answer (up to three levels), and **Hide replies**
  collapses the thread without losing loaded replies. **Load more comments** and **Load more
  replies** append pages through continuation tokens. Long comments clamp to five lines / 400
  characters with **Read more** and **Show less**. Links, timestamps and @handles in comment and
  reply text stay clickable/selectable. With a **browser-cookie** or `cookies.txt` sign-in, the
  composer posts a top-level comment (or **Reply** opens an inline box and posts a reply), and
  like/dislike toggle with optimistic updates and rollback on failure. Posting and reacting use
  InnerTube's comment write endpoints; the TV **Sign in with Google** session cannot call them,
  so without cookie login those controls are hidden and the tab notes that cookie login is needed.
  Signed-out and yt-dlp fallback cases show top-level comments where available, and failed
  pages/replies offer Retry.
- **Column layout**: the video player and its Description/Comments pane are on the left, and the
  menu tabs and lists on the right, by default. **Settings → Appearance → Column layout** switches
  between **Video left** (default) and **Video right** (the previous menu-left layout) and saves
  the choice for later launches.
- **Responsive layout**: header tabs that don't fit move behind a `⋯` **More** chooser while
  the active tab stays visible; narrow headers shorten counts and hide secondary icons. The
  selected row, tabs and lower-pane controls wrap instead of clipping. Collapsing the physical
  left or right column leaves a 24 px restore rail with a chevron (`B` / `⇧B` also restores it);
  window buttons stay at the top-right in either column layout.
- **Cinematic viewing mode**: press `z` or the film button in the header to narrow the menu
  column to 28%, give the player the larger share and fold the lower pane into an **Expand panel**
  strip at the bottom; `E` expands or collapses it while in Cinematic. **Restore layout**
  (or `z` again) returns the previous split, tab, focus ring and list scroll position. It never
  writes the Cinematic sizes to settings or interrupts playback.
- **Player actions**: the channel details and **Subscribe** pill sit on the left of one wrapping
  action toolbar, with the Like / Dislike count pill, icon-only **Save** and **Watch later**,
  refresh, history previous/next and other enabled tools (player settings, subtitles, chapters)
  on the same level. The elapsed/total time readout under the title is gone; the seek bar and
  hover controls show position. Cast, Download, Open in browser, Copy link and Copy link at
  current time live in the video's right-click menu instead. Controls wrap as units in a narrow
  player column, and the title scales up in Cinematic.
- **Resizable player**: drag the divider between the video and the lower pane anywhere, up to
  the top; `E` gives the lower pane the whole player column and back; `⇧E` does the same for the
  player. Either column can be collapsed (`B` hides the physical left column, `⇧B` the right one,
  or drag the divider to its edge) and restored from its chevron rail.
- **Hover controls**: move the pointer over the video and a YouTube-style bar appears: a seek
  line, then play/pause, previous/next, mute and volume and the time on the left, and ±10 s,
  subtitles (CC: filled while they show, like V), settings gear, picture-in-picture and
  fullscreen on the right. An **Autoplay** switch sits in the top-right corner while the bar is
  shown (YouTube's position); it toggles the same setting as Settings → Playback → *Autoplay next*
  without reloading, and turning it off stops at the end of the video. The gear opens the settings panel (quality, speed, audio track, audio
  only, loop, sleep timer); right-clicking the video opens the context menu instead. The CC button under the player then
  only shows where the bar can't be used (hover controls off, picture-in-picture, casting);
  both follow Settings → Controls → Subtitles. A player-settings button under the video
  opens the gear menu where the hover bar can't be used (hover controls off, audio only,
  picture-in-picture, casting). The gear menu also works in fullscreen. Seeking or buffering shows a spinner over
  the video. It hides itself after a moment. With it on, the
  row of playback buttons under the video is gone and only the account/action buttons remain; with
  it off (Settings, *Hover controls on the video*) you get the two button rows instead, with the
  same controls including the elapsed / total time readout and the **Autoplay** switch. The bar is
  drawn by mpv from a small bundled script, since the video is a separate native window the app
  can't draw over.
- **No mpv chrome by default**: mpv's own on-screen controls and key bindings are switched off
  over the video, so the app's shortcuts work there too. Turn them back on in Settings (*mpv
  controls and hotkeys*) if you want mpv's `osc`, wheel volume, `s` for screenshots and so on.
- Click the video to pause, double-click for fullscreen. The app's own shortcuts work with the
  pointer over the video too, since mpv's key bindings are off by default.
- **Watch later** (left menu, off by default, Settings → Browsing): your Watch later list,
  loaded when you open the tab; **Remove from history / playlist** and **Watch later** actions
  stay in each row's **⋯ More** menu.

## Account actions

The player row beside the title shows the avatar, channel name and subscriber count, with the
**Subscribe** pill spaced beside them (inverted fill like YouTube; "Subscribed" with a quiet
outline after subscribing). Subscribe/unsubscribe, save to playlist, Watch later (one click,
`W`; also on every video row), like, dislike, copy link (also at the current time), open in
browser and download remain configurable controls with tooltips. Each one can be hidden in Settings (like
and dislike are hidden by default; vote counts move onto the segmented Like/Dislike pill when
those buttons are shown). In Local only mode, subscribe, save and Watch later work on local data (also without a
login); like and dislike stay YouTube-only.

## Settings

The Settings page is split into subpages with a search box that still searches every page and
shows matching settings directly. **Reduce motion** (Appearance) skips the short 170 ms fades on
optional menus, panels, confirmations and toasts; seeking, dragging, selection and playback stay
immediate either way. **Accent color** (Appearance) recolors active controls, highlights, progress
and seek bars from a row of presets (Red, Pink, Purple, Blue, Teal, Green or Amber) with readable
contrast in both themes. Affected pages note whether changes apply right away or restart playback in place:
app settings apply without an app restart, while changing the mpv source or player options
restarts the current video in place. The footer repeats that no app restart is needed.

| Page | Options |
| --- | --- |
| General | Subscriptions, Playlists, History, **Startup tab** (Recommended, Subscriptions, Playlists, History, Downloads, Watch later, Up next), **Tab counters**, **Shorts** |
| Appearance | **Accent color** (Red, Pink, Purple, Blue, Teal, Green, Amber), **Scrollbars** (Hidden, On hover, Always visible), **Compact video rows** (off gives 84 px Comfortable rows), **Window buttons** (Linux), **Light theme**, **Reduce motion** |
| Playback | Max quality (480p–4K), autoplay, **audio only**, prefer hardware-friendly codecs (skip AV1), hardware decoding, Load videos ahead, hover controls on the video, mpv's own controls and hotkeys, **Skip sponsored segments** and its categories, **mpv source**, extra mpv options, default speed, subtitles (on/off, languages, auto-generated captions, size) |
| Controls | Back / forward, Subscribe, Save to playlist, Watch later, Like, Dislike, Volume, Subtitles (under-player button), plus Cast, Share, Share at current time, Open in browser and Download as entries in the video's right-click menu, and the Cast command |
| Browsing | Chapters, Description, Transcript, Comments and Watch later tabs, and **Views**, **upload date**, **likes and dislikes** (playing video), **subscriber counts** (channels) |
| Recommendations | Source, comma-separated topics, **Mix topics evenly**, **Hide watched videos**, and lists of removed recommended videos and blocked recommendation channels with Restore / Unblock actions |
| Downloads | **Downloads tab** and download folder |
| Notifications | Upload notifications and their check interval |
| Shortcuts | Vim mode and the full keyboard shortcut list |
| Account | **Sign in with Google** (TV device-code sign-in; add or switch saved accounts), **Use browser cookies instead**, import a `cookies.txt` (see [Login](login.md)), and **Import data** |
| Advanced | **Local only**, words to hide videos by, **Better titles / thumbnails (DeArrow)**, and **Network** (**Connection**: Direct, **Bypass slowdown** (three methods) or **Proxy** (Tor and ByeDPI presets, or any address), **Test connection**; see [network.md](network.md)) |

At the very bottom of the page, a **GitHub** button opens the project's page and the installed version is shown next to it. Labels, descriptions, status lines and shortcuts on the Settings page (and the welcome/login screens) can be selected with the mouse and copied with Ctrl+C.

Window layout (column width and side, player height, Continue watching height) is set by
dragging or Settings → Appearance → Column layout, and remembered.


## Keyboard

`?` shows every shortcut. Defaults:

| Key | Action |
| --- | --- |
| Space / K | Play / pause |
| ← / → | Back / forward 5 s |
| J / L | Back / forward 10 s |
| F | Fullscreen |
| M | Mute |
| V | Subtitles on / off (`v` in Vim mode) |
| ↑ / ↓ | Volume up / down 5% (`+` / `-` in Vim mode) |
| N / P | Next / previous (in the list, Up next first) |
| Alt+← / Alt+→ | Back / forward through the videos you played (also the arrows at the start of the button row) |
| C | Copy the video's link |
| ⇧C | Copy the link at the current time (`y t` in Vim mode) |
| O | Open the video in your browser (`o` in Vim mode) |
| W | Add the video to Watch later (`w` in Vim mode) |
| E | Lower pane (Recommended, Description, Watch later, Comments, Up next) full height, and back (`e` in Vim mode) |
| ⇧E | Player full height (hide the lower pane), and back |
| z | Cinematic viewing mode: fold the queue, widen the player and back to the previous layout |
| Tab / ⇧Tab | Move a focus ring through every clickable thing (tabs, rows, buttons, switches); Enter or Space presses it, Esc clears it |
| 1 – 4 | Switch tab: Subscriptions, Playlists, History, Settings (with the Downloads tab: 1 – 5, and the lower pane's tabs start at 6) |
| 5 – 9 | Switch lower pane tab: Recommended, Description, Watch later, Comments, Up next (as shown) |
| [ / ] | Previous / next tab: through 1–4, then 5–9, wrapping around |
| B | Hide or show the left column (`b` in Vim mode) |
| ⇧B | Hide or show the right column |
| / | Search |
| Ctrl+K | Quick jump to a channel, playlist, video, tab, Settings page, command or action for the current video |
| Ctrl+F | Filter the list |
| Ctrl+V | Play the YouTube link on the clipboard |
| T | Cast the video to the first cast target (`t` in Vim mode) |
| Esc | Close / back |

Text fields support Home/End, arrows (Ctrl: by word), Shift to select, Ctrl+A/C/X/V.

### Vim mode

Turn it on in Settings. It adds `j`/`k`, `gg`/`G`, `Ctrl-d`/`Ctrl-u` to move through lists,
`Enter`/`l` to open, `h` to go back, `H`/`L` to switch tabs, `x` to queue a video, `yy` to copy
the link (`yt` at the current time), and the rest of the keys marked "Vim mode" above.
`f` stays fullscreen, as without Vim mode; `Shift+F` shows the click hints.

**Hint mode.** Press `Shift+F` and every clickable thing on screen (tabs, rows, buttons, chips, switches)
gets a short letter label; type the label to click it, `Esc` to cancel. It is the same idea as
the link hints in browser extensions like [Vimium](https://github.com/philc/vimium),
[Tridactyl](https://github.com/tridactyl/tridactyl) and
[Surfingkeys](https://github.com/brookhong/Surfingkeys): you never need the mouse, even for
things that have no shortcut of their own. See
[Vimium's description of link hints](https://github.com/philc/vimium#keyboard-bindings)
(the `f` command there) if you haven't used one.
