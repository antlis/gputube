# Logging in

How the app uses your YouTube account, the Google (InnerTube TV) sign-in, browser cookies, and
importing your library without an account.

On first run the GPUTube welcome/login modal offers three ways to get your YouTube library into the
app, plus **Continue without account**. The same choices are in Settings → Account (the **Sign in**
tab when logged out):

- **Sign in with Google (InnerTube)** — the primary/default option: approve a short code at
  `youtube.com/activate` to use your YouTube account for subscriptions, playlists, history,
  recommendations and account actions.
- **Use browser cookies** — read a signed-in browser's YouTube session, or import a Netscape
  `cookies.txt`.
- **Import data** — bring subscriptions, playlists and history into the local stores without an
  account (FreeTube `.db`, YouTube Takeout `.csv`/`.json`/OPML, or NewPipe JSON).

Settings → Account marks the active login method: **Innertube · Google TV** for the TV device
sign-in, **Browser cookies · Brave** (or the chosen browser) for a browser session, or
**Cookies file** for an imported `cookies.txt`.

 Subscriptions, playlists, history, recommendations and the account buttons need your YouTube
 login, unless **Local only** is turned on in Settings → Advanced for subscriptions, playlists and
 history. **Posting comments, replies, likes and dislikes needs a browser-cookie or `cookies.txt`
 login**, not the TV device sign-in: those InnerTube write endpoints require the web session, so
 the comments tab hides its composer and reaction/reply controls under TV sign-in and explains
  the requirement. The primary way is **Sign in with Google**, on the welcome screen or in Settings
  → Account:

1. Press **Sign in with Google**. The app shows a short code and opens
   `youtube.com/activate` in your browser.
2. Choose the Google account and approve the code there (open the link on another device and
   enter the code by hand works too).
3. The app checks the connection and shows the account. **Add account** saves another account on
   this device; **Switch account** moves between saved accounts; **Sign out** removes all saved
   accounts. The token file `~/.config/gputube/oauth.json` is readable only by you.

Google sign-in uses YouTube's TV client, so it provides your subscriptions, playlists, watch
history, recommendations and account actions (like, subscribe, save to playlist, create/edit/delete
playlists). Playback still uses anonymous public streams through yt-dlp/mpv (yt-dlp has no OAuth
support): age-restricted and private videos are not unlocked by it, and YouTube watch-history
reporting from the player is not yet wired to the TV token. A `config.toml` login below still wins
over the app's login. Local history stays on this device; **Local only** (Settings → Advanced) makes
subscriptions, playlists and history use local stores and stops watch-history reporting.

## Import data

**Import data** needs no account. In the welcome/login modal or Settings → Account, paste the path
to an export file, press **Preview**, check what will be added, then **Import into local data**.
Supported formats:

- **FreeTube** `.db` exports (line-delimited JSON): subscriptions, playlists and history.
- **YouTube Takeout**: `subscriptions.csv`, `watch-history.json`, and OPML subscription lists.
- **NewPipe**: subscriptions `.json`.

Imports merge into the local stores without replacing existing data: subscriptions are matched by
canonical channel id or channel URL, playlists by title, and history/videos by video id; duplicates
and repeated imports are skipped. Imported subscriptions and playlists work like any other local
data (subscribe/unsubscribe, playlist edits, local history). Importing turns **Local only** on so
the tabs show the imported library; switch it off to return to a signed-in account. Export files
are read locally and are not uploaded anywhere.

## Browser cookies

If you prefer not to use Google sign-in, **Use browser cookies instead** reads the browser's own
YouTube session: pick a browser, the app checks it in three quick steps and shows your account
(you stay signed in in your browser; no password is ever asked or stored). An exported
`cookies.txt` can be imported under **Advanced**: export a Netscape `cookies.txt` from a browser
signed in to YouTube, paste its path into Settings → Account → Advanced (quotes copied from
Windows Explorer are accepted) and press **Import**. The app keeps its own private copy. **Log
out** forgets that copy; for a `config.toml` login it comments those lines out instead (uncomment
them to return).

Reading a browser's cookies takes a few seconds, so the app keeps the last read for the next
start, for up to 12 hours: in `$XDG_RUNTIME_DIR/gputube-cookies.txt` (a private folder
of your login session, emptied when it ends), readable only by you. When YouTube no longer
accepts them, whether the kept ones or the ones a running app started with, the app reads the
browser again, once; logging out or changing the login deletes the kept ones. A running app
also reads the browser again every 15 minutes, so its copy follows the cookies the browser
rotates, and a yt-dlp run that the kept copy failed (a list, captions, a video) drops it, so
the next run reads the browser. yt-dlp (the app's and mpv's) gets a copy of them too, made for
each run and deleted after it. Your playlists, like the other lists, are read with this login
(yt-dlp only as a fallback); if they can't be read, the lists you had stay on screen and
Settings → Account shows why.

If YouTube still refuses (lists don't load, Like says it no longer accepts your login), the
browser's own login has gone stale: open youtube.com in that browser (log in again if it asks),
then press **Try again** in Settings → Account. **Sign in again** next to it opens YouTube's
sign-in page in that browser for you. If signing in keeps failing, clear the cookies of
youtube.com and google.com in the browser (the app can't do that for it), then sign in again.

## Limits of the cookie login

The app has no login of its own: it reads your browser's YouTube session (with yt-dlp, from a
copy of the cookie file; it never writes to the browser) and presents it to YouTube. That is
convenient, nothing to type, and it has limits worth knowing:

- **YouTube rotates the cookies.** A copy that is some hours or days old can be refused, and
  YouTube then answers as if you were signed out: lists come back empty, Like, Save and the like
  fail. The app recognises this (it says "YouTube no longer accepts your saved login"), re-reads
  the browser once, and shows the failed step in Settings → Account. It also re-reads every 15
  minutes, and a list or caption request refused with the old copy still fails once before the
  next one succeeds. It can only read what the browser has written down.
- **The browser has to keep its session on disk.** A private window keeps its cookies in memory
  only, so they can't be read. A browser that doesn't write its cookies out (this happened once
  with Brave, for about a day, cause unknown) leaves the app with an old copy.
- **Using one session from two places may upset YouTube.** Suspected, not proven: if reading the
  browser's session while the browser uses it makes YouTube rotate it, either side can end up
  with a refused copy.
- **Chromium-based browsers need the system keyring** to decrypt their cookies (the app tries
  `gnomekeyring` when the plain read fails). If no keyring is running, the cookies can't be read.
- **One profile.** yt-dlp reads one profile of the browser (the default). Another profile, or a
  Firefox-based browser that isn't Firefox (Zen, LibreWolf), can be named in `config.toml` with
  yt-dlp's syntax, for example `cookies_from_browser = "firefox:/path/to/profile"`; the Settings
  list doesn't offer those.
- **Signing in to Google can fail in the browser itself** (a loop back to "There was an issue
  signing you in", Google showing you signed in while YouTube shows Sign in). That is the
  browser's or Google's side, not the app's. A private window that works while the normal one
  doesn't points at that profile's cookies; clearing the cookies of `youtube.com` and
  `google.com` fixed it once. A VPN exit Google distrusts is another possible cause. The app
  can't clear a browser's cookies for you: it is not its data to edit, and the browser keeps
  them in an encrypted database it holds open.
- **A login set in `config.toml` wins** over the one in Settings, and Log out comments it out
  there instead of forgetting it.
- **Windows:** `yt-dlp` must be installed and on `PATH` (for example
  `winget install yt-dlp.yt-dlp`). Brave's default profile is read from
  `%LOCALAPPDATA%\BraveSoftware\Brave-Browser\User Data`; a different profile can be named in
  `config.toml` with a single-quoted Windows path, e.g.
  `cookies_from_browser = 'brave:C:\Users\me\AppData\Local\BraveSoftware\Brave-Browser\User Data\Profile 1'`.
  macOS is untested; newer Chromium versions may encrypt cookies in a way yt-dlp cannot read.

The **Sign in with Google** login above avoids most of these browser-cookie limits (no cookie
file to decrypt, refreshed in the background, and multiple accounts can stay saved). Its own
limits: the token can be revoked from your Google account page, after which the app asks you to
sign in again; the TV client is YouTube's internal API and can change; and playback remains
anonymous because yt-dlp does not take OAuth tokens.

While logged out, the app shows the sign-in welcome (and **Sign in** opens Settings with Account
at the top), the header's account tabs are replaced by **Home** and **Sign in**, and the left
column and Recommendations pane show an
**anonymous feed** — YouTube's own home and trending
need a login, so the app shuffles random topic searches into a mixed video list instead (a
new mix per refresh, cached); a random video of it waits in the player, not playing. Search
and channels work without an account; groups, searches and resume positions are kept locally.
Right after the first sign-in, the latest video of your YouTube history waits there instead.

A `~/.config/gputube/config.toml` login still works and wins over the app's choice:

```toml
cookies_from_browser = "brave+gnomekeyring"   # yt-dlp syntax: "firefox", "chromium", …
# cookies_file = "/path/to/cookies.txt"       # or an exported Netscape cookies file
```

Without a login, search and playback still work; the account lists (subscriptions,
playlists, history, Watch later) stay hidden until you connect.
