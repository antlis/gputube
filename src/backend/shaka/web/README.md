# Shaka/SABR player page

The web page the Shaka playback backend loads inside its webview (`src/backend/shaka.rs`).
`player.html` and `player.js` next to this directory are the built page included in the binary.

Sources in `src/`:

- `app.ts`: the page's small command API (`window.__gputube.cmd`), state reporting over the
  webview IPC bridge, Shaka loading, SABR adapter and YouTube player response handling, plus the
  hover control bar (drawn in `player.html`) and its seek-bar storyboard previews.
- `ShakaPlayerAdapter.ts`: Shaka network adapter for `googlevideo`'s SABR streaming adapter.
- `BotguardService.ts`: YouTube WebPO token minting via `bgutils-js`.
- `helpers.ts`: requests through the backend's local CORS proxy and Shaka response helpers.

Rebuild after changing anything:

```sh
cd src/backend/shaka/web
npm install
npm run build
```

Bundled dependencies (see `package.json`; license texts in `licenses/`):

- [Shaka Player](https://github.com/shaka-project/shaka-player) 5.3.8 — Apache-2.0
- [googlevideo](https://github.com/LuanRT/googlevideo) 5.2.0 — MIT
- [youtubei.js](https://github.com/LuanRT/YouTube.js) 18.3.0 — MIT
- [bgutils-js](https://github.com/LuanRT/BgUtils) 4.0.3 — MIT
