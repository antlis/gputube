import shaka from 'shaka-player';
import { Constants, Innertube, Platform, UniversalCache, Utils, YT } from 'youtubei.js/web';
import { SabrStreamingAdapter } from 'googlevideo/sabr-streaming-adapter';
import { buildSabrFormat } from 'googlevideo/utils';
import { ShakaPlayerAdapter } from './ShakaPlayerAdapter';
import { botguardService } from './BotguardService';
import { fetchFunction, viaProxy } from './helpers';

type Chapter = [number, string];

let video: HTMLVideoElement;
let statsEl: HTMLPreElement;
let player: shaka.Player | null = null;
let sabrAdapter: SabrStreamingAdapter | null = null;
let innertube: Innertube | null = null;
let innertubePromise: Promise<Innertube> | null = null;
let anonymousInnertube: Innertube | null = null;
let anonymousInnertubePromise: Promise<Innertube> | null = null;
let anonymousVisitor = '';
let liveRefreshTimer: number | null = null;
type WebAuthClient = { client_id: string; client_secret: string };
type WebAuth = { access_token: string; refresh_token: string; expires_at?: number; client?: WebAuthClient };
let authTokens: WebAuth | null = null;
let authKey = '';

function parseAuth(raw: unknown): WebAuth | null {
  if (!raw || typeof raw !== 'object') return null;
  if (!('access_token' in raw) || !('refresh_token' in raw)) return null;
  if (typeof raw.access_token !== 'string' || typeof raw.refresh_token !== 'string') return null;
  let client: WebAuthClient | undefined;
  if ('client' in raw && raw.client && typeof raw.client === 'object' && 'client_id' in raw.client && 'client_secret' in raw.client
    && typeof raw.client.client_id === 'string' && typeof raw.client.client_secret === 'string') {
    client = { client_id: raw.client.client_id, client_secret: raw.client.client_secret };
  }
  return {
    access_token: raw.access_token,
    refresh_token: raw.refresh_token,
    expires_at: 'expires_at' in raw && typeof raw.expires_at === 'number' ? raw.expires_at : undefined,
    client,
  };
}

function setAuth(raw: unknown) {
  const tokens = parseAuth(raw);
  const key = tokens ? `${tokens.refresh_token}\0${tokens.access_token}` : '';
  if (key === authKey) return;
  authKey = key;
  authTokens = tokens;
  innertube = null;
  innertubePromise = null;
}

let mode: 'none' | 'youtube' | 'file' = 'none';
let generation = 0;
let loading = false;
let coldStartToken: string | undefined;
let loadFailed = false;
let lastError: string | null = null;
let currentVideoId = '';
let currentIsLive = false;
let chapters: Chapter[] = [];
let loop = false;
let statsOn = false;
let subTrackEl: HTMLTrackElement | null = null;
let subUrl: string | null = null;
let subOn = false;
let subPending = false;
let volume = 1;
let muted = false;
let speed = 1;
let wantsPlay = false;
let videoControls = true;
let subtitlesButton = true;
let storyboardData: any = null;
let sheetGen = 0;
let sheetCache = new Map<number, any>();
let prefetchedResponses = new Map<string, { resp: any; authKey: string; at: number }>();
let prefetching = new Map<string, Promise<void>>();
let ctl: any = null;
let ctlVisible = false;
let ctlHideTimer: number | null = null;
let lastMouseX = -1;
let lastMouseY = -1;
let ctlSeekDrag = false;
let ctlVolDrag = false;
let statusTimer: number | null = null;
let statusShown = false;

function log(...args: any[]) {
  const text = args.map((a) => (typeof a === 'string' ? a : (() => { try { return JSON.stringify(a); } catch { return String(a); } })())).join(' ');
  console.log('[gputube-shaka]', text);
  post({ type: 'log', message: text });
}

function post(msg: any) {
  const s = JSON.stringify(msg);
  try {
    const ipc = (window as any).ipc;
    if (ipc?.postMessage) { ipc.postMessage(s); return; }
    const wk = (window as any).webkit?.messageHandlers?.ipc;
    if (wk?.postMessage) { wk.postMessage(s); return; }
    const fallback = (window as any).__gtPost;
    if (fallback) fallback(s);
  } catch {}
}

// Presentation time of the newest segment end in a DASH manifest (the manifest can run ahead
// of servable segments, so this is the safe edge to stay behind).
function manifestLiveEnd(xml: string): number | undefined {
  try {
    const doc = new DOMParser().parseFromString(xml, 'application/xml');
    const periods = doc.getElementsByTagNameNS('*', 'Period');
    if (!periods.length) return undefined;
    const period = periods[periods.length - 1];
    const st = period.getElementsByTagNameNS('*', 'SegmentTemplate')[0];
    if (!st) return undefined;
    const m = /^PT(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?$/.exec(period.getAttribute('start') || '');
    if (!m) return undefined;
    const start = Number(m[1] || 0) * 3600 + Number(m[2] || 0) * 60 + Number(m[3] || 0);
    const scale = Number(st.getAttribute('timescale') || '1') || 1;
    const pto = Number(st.getAttribute('presentationTimeOffset') || '0');
    let t = 0;
    for (const s of Array.from(st.getElementsByTagNameNS('*', 'S'))) {
      const at = s.getAttribute('t');
      if (at !== null) t = Number(at);
      t += Number(s.getAttribute('d') || '0') * (Number(s.getAttribute('r') || '0') + 1);
    }
    const end = start + (t - pto) / scale;
    return Number.isFinite(end) ? end : undefined;
  } catch {
    return undefined;
  }
}

function audioTrackKey(t: shaka.extern.AudioTrack): string {
  return [t.language, t.label || '', (t.roles || []).join(','), t.channelsCount || 0, !!t.spatialAudio].join('\u001f');
}

function audioTracks(): { id: string; label: string; track: shaka.extern.AudioTrack }[] {
  if (!player) return [];
  const seen = new Map<string, shaka.extern.AudioTrack>();
  for (const t of player.getAudioTracks()) {
    const id = audioTrackKey(t);
    const prev = seen.get(id);
    if (!prev || (t.active && !prev.active)) seen.set(id, t);
  }
  return Array.from(seen, ([id, track]) => ({ id, label: String(track.label || track.language || 'Track'), track }));
}

function postState() {
  if (!video) return;
  const activeTrack = player?.getVariantTracks().find((t) => t.active);
  const height = (activeTrack?.height || video.videoHeight || 0) || undefined;
  const buffering = loading || video.readyState < 3 || !!(player && (player as any).isBuffering?.());
  const ended = video.ended && !loop;
  const playing = mode !== 'none' && !loadFailed && (video.readyState >= 1 || video.currentTime > 0) && !ended;
  const tracks = audioTracks();
  const activeAudio = tracks.find((a) => a.track.active);
  post({
    type: 'state',
    idle: mode === 'none' || loadFailed,
    playing,
    paused: video.paused || (!wantsPlay && !loading && mode !== 'none'),
    ended,
    position: Number.isFinite(video.currentTime) ? video.currentTime : 0,
    duration: Number.isFinite(video.duration) ? video.duration : 0,
    volume: Math.round(video.volume * 100),
    muted: video.muted,
    height,
    audio_tracks: tracks.map(({ id, label }) => ({ id, label })),
    audio_track: activeAudio ? activeAudio.id : null,
    sub_tracks: subTrackEl ? 1 : 0,
    sub_on: subOn && !!subTrackEl,
    seeking: video.seeking,
    paused_for_cache: loading || (!video.paused && buffering && !video.ended),
    error: lastError,
    chapters,
  });
  updateControls();
}

function extractChapters(node: any, out: Chapter[] = []): Chapter[] {
  if (!node || typeof node !== 'object') return out;
  if (Array.isArray(node)) {
    for (const item of node) extractChapters(item, out);
    return out;
  }
  if (Array.isArray(node.chapters)) {
    for (const item of node.chapters) {
      const r = item?.chapterRenderer || item?.macroMarkersListItemRenderer || item;
      const ms = Number(r?.timeRangeStartMillis ?? r?.startTimeMs ?? r?.timeRangeStartMs);
      const title = r?.title?.simpleText || r?.title?.runs?.map((x: any) => x.text).join('') || (typeof r?.title === 'string' ? r.title : '');
      if (Number.isFinite(ms) && title) out.push([ms / 1000, title]);
    }
  }
  for (const k of Object.keys(node)) {
    if (k === 'chapters') continue;
    extractChapters(node[k], out);
  }
  return out;
}

function toBase64(bytes: Uint8Array): string {
  let bin = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  return btoa(bin);
}

function applyQualityChoice(quality: number, maxHeight: number) {
  if (!player) return;
  const p: any = player;
  const cap = maxHeight > 0 ? maxHeight : Infinity;
  const tracks: any[] = p.getVariantTracks();
  const heights: number[] = Array.from(new Set<number>(
    tracks.map((t: any) => Number(t.height) || 0).filter((h: number) => h > 0),
  ));
  if (quality > 0) {
    const below = heights.filter((h) => h <= quality);
    const target = below.length ? Math.max(...below) : (heights.length ? Math.min(...heights) : quality);
    // Manual quality: stop ABR from switching us back, and clear the old buffer so the new
    // variant starts now instead of after the buffered video has played through.
    p.configure({ abr: { enabled: false, restrictions: { minHeight: target, maxHeight: target } } });
    const active = tracks.find((t: any) => t.active);
    if (!active || Number(active.height) !== target) {
      const pick = tracks.find((t: any) => Number(t.height) === target && (!active || (t.videoCodec || '') === (active.videoCodec || '')))
        || tracks.find((t: any) => Number(t.height) === target);
      if (pick) p.selectVariantTrack(pick, true);
    }
  } else {
    p.configure({ abr: { enabled: true, restrictions: { minHeight: 0, maxHeight: cap } } });
  }
}

function filterDash(xml: string, audioOnly: boolean, skipAv1: boolean): string {
  if (!audioOnly && !skipAv1) return xml;
  try {
    const doc = new DOMParser().parseFromString(xml, 'application/xml');
    if (doc.querySelector('parsererror')) return xml;
    for (const set of Array.from(doc.querySelectorAll('AdaptationSet'))) {
      const mime = set.getAttribute('mimeType') || '';
      const codecs = set.getAttribute('codecs') || '';
      const contentType = set.getAttribute('contentType') || '';
      const reps = Array.from(set.querySelectorAll('Representation'));
      const isVideo = mime.startsWith('video/') || contentType === 'video' || reps.some((r) => r.hasAttribute('height'));
      if (audioOnly && isVideo) { set.remove(); continue; }
      if (skipAv1) {
        for (const r of reps) {
          if ((r.getAttribute('codecs') || codecs).includes('av01')) r.remove();
        }
        if (reps.length && !set.querySelector('Representation') && !set.querySelector('SegmentTemplate')?.hasAttribute('media') && Array.from(set.children).every((c) => (c as Element).tagName === 'Representation' || (c as Element).tagName === 'ContentProtection')) {
          set.remove();
        } else if (reps.length && Array.from(reps).every((r) => r.getAttribute('codecs')?.includes('av01')) && !set.querySelector('Representation')) {
          set.remove();
        }
      }
    }
    return new XMLSerializer().serializeToString(doc);
  } catch {
    return xml;
  }
}

async function getInnertube(): Promise<Innertube> {
  if (innertube) return innertube;
  if (!innertubePromise) {
    Platform.shim.eval = async (data: any) => new Function(data.output)();
    innertubePromise = Innertube.create({ cache: new UniversalCache(true), fetch: fetchFunction as any })
      .then(async (it) => {
        if (authTokens) {
          try {
            const expires = authTokens.expires_at ?? (Date.now() / 1000 + 3600);
            const tokens: { access_token: string; refresh_token: string; expiry_date: string; client?: WebAuthClient } = {
              access_token: authTokens.access_token,
              refresh_token: authTokens.refresh_token,
              expiry_date: new Date(expires * 1000).toISOString(),
            };
            if (authTokens.client) tokens.client = authTokens.client;
            await it.session.signIn(tokens);
          } catch (e) {
            log('sign-in failed:', String(e));
          }
        }
        innertube = it;
        return it;
      })
      .catch((e) => { innertubePromise = null; throw e; });
  }
  return innertubePromise;
}

async function fetchPlayerResponse(videoId: string, reloadPlaybackContext?: unknown) {
  const it = await getInnertube();
  // Signed in, the TV client accepts the account token and skips YouTube's anonymous
  // "confirm you're not a bot" wall (visionOS rejects the bearer token). Its response is
  // played through youtubei's DASH manifest instead of SABR.
  const context: Record<string, unknown> = { signatureTimestamp: it.session.player?.signature_timestamp };
  if (reloadPlaybackContext !== undefined) context.reloadPlaybackContext = reloadPlaybackContext;
  const params = {
    videoId,
    contentCheckOk: true,
    racyCheckOk: true,
    client: authTokens ? 'TV' : 'VISIONOS',
    playbackContext: { contentPlaybackContext: context },
  };
  return it.actions.execute('/player', params);
}

async function prefetchYoutube(videoId: string) {
  if (!videoId || prefetching.has(videoId)) return;
  const task = (async () => {
    try {
      const resp = await fetchPlayerResponse(videoId);
      const pr = resp?.data ?? resp;
      if (pr?.playabilityStatus?.status !== 'OK') return;
      if (prefetchedResponses.size >= 6) {
        const oldest = prefetchedResponses.keys().next().value;
        if (oldest !== undefined) prefetchedResponses.delete(oldest);
      }
      prefetchedResponses.set(videoId, { resp, authKey, at: Date.now() });
    } catch {}
  })();
  prefetching.set(videoId, task);
  try { await task; } finally { prefetching.delete(videoId); }
}

async function getAnonymousInnertube(): Promise<Innertube> {
  if (anonymousInnertube) return anonymousInnertube;
  if (!anonymousInnertubePromise) {
    Platform.shim.eval = async (data: any) => new Function(data.output)();
    anonymousInnertubePromise = Innertube.create({ cache: new UniversalCache(false), fetch: fetchFunction as any })
      .then((it) => { anonymousInnertube = it; return it; })
      .catch((e) => { anonymousInnertubePromise = null; throw e; });
  }
  return anonymousInnertubePromise;
}

async function androidLivePlayer(videoId: string): Promise<any> {
  if (!anonymousVisitor) {
    const visitorRes = await fetch(viaProxy('https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ context: { client: { clientName: 'WEB', clientVersion: '2.20251120.01.00', hl: 'en', gl: 'US' } } }),
    });
    anonymousVisitor = (await visitorRes.json())?.responseContext?.visitorData || '';
  }
  // Call the Android player endpoint directly: Youtubei.js's Android action request returns
  // a signed manifest variant whose segment URLs are rejected with 403.
  const client = {
    clientName: 'ANDROID',
    clientVersion: '20.10.38',
    androidSdkVersion: 35,
    osName: 'Android',
    osVersion: '15',
    hl: 'en',
    gl: 'US',
    userAgent: 'Mozilla/5.0 (Linux; Android 15; Pixel 9 Build/AP4A.250105.002; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/135.0.7049.79 Mobile Safari/537.36',
    visitorData: anonymousVisitor,
  };
  const res = await fetch(viaProxy('https://www.youtube.com/youtubei/v1/player?prettyPrint=false'), {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      'X-YouTube-Client-Name': '3',
      'X-YouTube-Client-Version': '20.10.38',
      'X-Goog-Visitor-Id': anonymousVisitor,
    },
    body: JSON.stringify({ context: { client }, videoId, contentCheckOk: true, racyCheckOk: true }),
  });
  return res.json();
}

// The signed-in TV client returns live streams with only a SABR URL, no DASH/HLS manifest
// URL. Ask an anonymous client for a DVR manifest so Shaka can play behind the live edge:
// Android's compact DASH manifest is a two-hour DVR and updates in ~10 KB, while its HLS
// master has only a three-segment live window. VisionOS HLS is the fallback.
async function anonymousLiveManifest(videoId: string): Promise<{ url: string; dvr: boolean } | undefined> {
  try {
    const pr = await androidLivePlayer(videoId);
    const sd = pr.streamingData;
    if (pr.playabilityStatus?.status === 'OK' && sd?.dashManifestUrl) {
      return { url: `${sd.dashManifestUrl}/mpd_version/7`, dvr: true };
    }
    if (pr.playabilityStatus?.status === 'OK' && sd?.hlsManifestUrl) {
      return { url: sd.hlsManifestUrl, dvr: false };
    }
    const anon = await getAnonymousInnertube();
    const resp = await anon.actions.execute('/player', {
      videoId,
      contentCheckOk: true,
      racyCheckOk: true,
      client: 'VISIONOS',
      playbackContext: { contentPlaybackContext: { signatureTimestamp: anon.session.player?.signature_timestamp } },
    });
    const vpr = resp.data ?? resp;
    const vsd = vpr.streamingData;
    if (vpr.playabilityStatus?.status === 'OK' && vsd?.hlsManifestUrl) {
      return { url: vsd.hlsManifestUrl, dvr: true };
    }
    if (vpr.playabilityStatus?.status === 'OK' && vsd?.dashManifestUrl) {
      return { url: `${vsd.dashManifestUrl}/mpd_version/7`, dvr: true };
    }
  } catch (e) {
    log('live manifest fallback:', String(e));
  }
  return undefined;
}

async function ensurePlayer(): Promise<shaka.Player> {
  if (player) return player;
  shaka.polyfill.installAll();
  if (!shaka.Player.isBrowserSupported()) throw new Error('Shaka Player is not supported by this webview');
  player = new shaka.Player();
  player.configure({
    abr: { enabled: true, switchInterval: 4, useNetworkInformation: false },
    streaming: {
      bufferingGoal: 120,
      rebufferingGoal: 0.5,
      bufferBehind: 300,
      retryParameters: { maxAttempts: 8, baseDelay: 500, backoffFactor: 2, timeout: 30000, fuzzFactor: 0.5 },
    },
  });
  player.addEventListener('variantchanged', () => postState());
  player.addEventListener('adaptation', () => postState());
  player.addEventListener('error', (e: any) => {
    const detail = e?.detail;
    const msg = detail ? `${detail.message || 'Shaka error'} (${detail.category ?? ''}/${detail.code ?? ''})${Array.isArray(detail.data) && detail.data.length ? `: ${detail.data.filter((x: any) => typeof x === 'string' || typeof x === 'number').join(' ')}` : ''}` : String(e?.message || e);
    log('shaka error:', msg);
    // Recoverable errors (for example a manifest refresh hiccup) are retried by Shaka; only
    // fatal ones should leave the player on the error screen.
    if (detail?.severity !== shaka.util.Error.Severity.RECOVERABLE) {
      lastError = msg;
      loadFailed = true;
      loading = false;
    }
    postState();
  });
  await player.attach(video);
  return player;
}

async function cleanup() {
  loadFailed = false;
  lastError = null;
  loading = false;
  currentIsLive = false;
  if (liveRefreshTimer !== null) {
    clearInterval(liveRefreshTimer);
    liveRefreshTimer = null;
  }
  if (subTrackEl) { subTrackEl.remove(); subTrackEl = null; }
  if (subUrl) { URL.revokeObjectURL(subUrl); subUrl = null; }
  subOn = false;
  subPending = false;
  if (sabrAdapter) {
    try { await player?.unload(); } catch {}
    try {
      const ne = player?.getNetworkingEngine();
      ne?.clearAllRequestFilters();
      ne?.clearAllResponseFilters();
    } catch {}
    try { sabrAdapter.dispose(); } catch {}
    sabrAdapter = null;
  } else if (player) {
    try { await player.unload(); } catch {}
    try { player.getNetworkingEngine()?.clearAllRequestFilters(); player.getNetworkingEngine()?.clearAllResponseFilters(); } catch {}
  }
  try { video.pause(); } catch {}
  video.removeAttribute('src');
  try { video.load(); } catch {}
}

async function loadYoutube(cmd: any, gen: number) {
  const videoId: string = cmd.videoId;
  setAuth(cmd.auth);
  currentVideoId = videoId;
  coldStartToken = undefined;
  const start = Math.max(0, Number(cmd.start) || 0);
  volume = Math.min(1, Math.max(0, (Number(cmd.volume) ?? 100) / 100));
  speed = Number(cmd.speed) || 1;
  video.volume = volume;
  video.muted = muted;
  video.playbackRate = speed;
  video.loop = loop;
  wantsPlay = !cmd.paused;
  loading = true;
  postState();

  let it = await getInnertube();
  if (gen !== generation) return;
  const cached = prefetchedResponses.get(videoId);
  prefetchedResponses.delete(videoId);
  let resp = cached && cached.authKey === authKey && Date.now() - cached.at < 120000
    ? cached.resp
    : await fetchPlayerResponse(videoId);
  if (gen !== generation) return;
  let playerResponse = resp.data ?? resp;
  if (playerResponse?.playabilityStatus?.status !== 'OK'
    && /page needs to be reloaded/i.test(String(playerResponse?.playabilityStatus?.reason || ''))) {
    // YouTube sometimes asks for a fresh player script; start over with a new Innertube session.
    innertube = null;
    innertubePromise = null;
    resp = await fetchPlayerResponse(videoId);
    if (gen !== generation) return;
    it = await getInnertube();
    if (gen !== generation) return;
    playerResponse = resp.data ?? resp;
  }
  const cpn = Utils.generateRandomString(16);
  const videoInfo = new YT.VideoInfo([resp], it.actions, cpn);
  const status = videoInfo.playability_status?.status || playerResponse?.playabilityStatus?.status;
  if (status !== 'OK') {
    throw new Error(videoInfo.playability_status?.reason || playerResponse?.playabilityStatus?.reason || `unplayable (${status})`);
  }
  currentIsLive = !!videoInfo.basic_info.is_live;
  const isPostLiveDVR = !!videoInfo.basic_info.is_post_live_dvr || (videoInfo.basic_info.is_live_content && !!(videoInfo.streaming_data?.dash_manifest_url || videoInfo.streaming_data?.hls_manifest_url));
  const sd = videoInfo.streaming_data;
  if (!sd) throw new Error('no streaming data');
  // SABR workaround (googlevideo#42): this xtags audio track and HE-AAC (mp4a.40.5, itag 139) make
  // YouTube demand a player reload and then reject audio selection with sabr.no_audio_selected.
  if (sd.adaptive_formats) {
    sd.adaptive_formats = sd.adaptive_formats.filter((f: any) => f.xtags !== 'CgcKAnZiEgEx' && !String(f.mime_type || '').includes('mp4a.40.5'));
  }

  chapters = extractChapters(playerResponse).sort((a, b) => a[0] - b[0]);
  if (!chapters.length) {
    it.actions.execute('/next', { videoId }).then((next: any) => {
      const ch = extractChapters(next?.data ?? next).sort((a, b) => a[0] - b[0]);
      if (ch.length && currentVideoId === videoId) { chapters = ch; postState(); }
    }).catch(() => {});
  }

  const p = await ensurePlayer();
  if (gen !== generation) return;

  let liveManifest: string | undefined;
  let liveDvr = false;
  if (currentIsLive) {
    liveManifest = sd.hls_manifest_url;
    if (!liveManifest) {
      const anon = await anonymousLiveManifest(videoId);
      liveManifest = anon?.url;
      liveDvr = !!anon?.dvr;
    }
    if (!liveManifest && sd.dash_manifest_url) {
      liveManifest = `${sd.dash_manifest_url}/mpd_version/7`;
      liveDvr = true;
    }
    if (gen !== generation) return;
  }
  const sabrUrl = sd.server_abr_streaming_url ? await it.session.player!.decipher(sd.server_abr_streaming_url) : undefined;
  if (gen !== generation) return;
  const useSabr = !!sabrUrl && !!sd.adaptive_formats?.length && !isPostLiveDVR && !currentIsLive;
  let manifestUri: string | undefined;
  if (useSabr) {
    const adapter = new SabrStreamingAdapter({
      playerAdapter: new ShakaPlayerAdapter(),
      clientInfo: {
        osName: it.session.context.client.osName,
        osVersion: it.session.context.client.osVersion,
        clientName: parseInt(Constants.CLIENT_NAME_IDS[it.session.context.client.clientName as keyof typeof Constants.CLIENT_NAME_IDS] as any),
        clientVersion: it.session.context.client.clientVersion,
      },
    });
    sabrAdapter = adapter;
    let usedColdToken = false;
    let webPoToken: string | undefined;
    let webPoPromise: Promise<string> | null = null;
    let webPoFailedAt = 0;
    const mintWebPo = (): Promise<string> => {
      if (!webPoPromise) {
        webPoPromise = botguardService.mintWebPoToken(videoId).then((token) => {
          webPoToken = token;
          return token;
        }).catch((e) => {
          webPoPromise = null;
          webPoFailedAt = Date.now();
          log('botguard:', String(e));
          throw e;
        });
      }
      return webPoPromise;
    };
    adapter.onMintPoToken(async () => {
      if (!coldStartToken) coldStartToken = botguardService.mintColdStartToken(videoId);
      if (webPoToken) return webPoToken;
      if (!usedColdToken) {
        usedColdToken = true;
        void mintWebPo().catch(() => {});
        return coldStartToken;
      }
      if (webPoPromise) {
        try { return await webPoPromise; } catch { return coldStartToken; }
      }
      if (Date.now() - webPoFailedAt < 5000) return coldStartToken;
      try { return await mintWebPo(); } catch { return coldStartToken; }
    });
    adapter.onReloadPlayerResponse(async (reloadPlaybackContext: any) => {
      const reloaded = await fetchPlayerResponse(videoId, reloadPlaybackContext);
      const reloadedInfo = new YT.VideoInfo([reloaded], it.actions, Utils.generateRandomString(16));
      const rsd = reloadedInfo.streaming_data;
      if (!rsd) throw new Error('reload requested with no streaming data');
      if (rsd.adaptive_formats) {
        rsd.adaptive_formats = rsd.adaptive_formats.filter((f: any) => f.xtags !== 'CgcKAnZiEgEx' && !String(f.mime_type || '').includes('mp4a.40.5'));
      }
      const reloadedUrl = rsd.server_abr_streaming_url ? await it.session.player!.decipher(rsd.server_abr_streaming_url) : undefined;
      if (!reloadedUrl) throw new Error('reload requested with no SABR streaming URL');
      adapter.setStreamingURL(reloadedUrl);
      adapter.setUstreamerConfig(reloadedInfo.player_config?.media_common_config.media_ustreamer_request_config?.video_playback_ustreamer_config);
      if (rsd.adaptive_formats?.length) adapter.setServerAbrFormats(rsd.adaptive_formats.map(buildSabrFormat));
    });
    adapter.attach(p);
    adapter.setStreamingURL(sabrUrl);
    adapter.setUstreamerConfig(videoInfo.player_config?.media_common_config.media_ustreamer_request_config?.video_playback_ustreamer_config);
    adapter.setServerAbrFormats(sd.adaptive_formats.map(buildSabrFormat));
  }

  if (currentIsLive) {
    manifestUri = liveManifest;
  } else if (isPostLiveDVR) {
    manifestUri = sd.hls_manifest_url || (sd.dash_manifest_url ? `${sd.dash_manifest_url}/mpd_version/7` : undefined);
  } else {
    const xml = await videoInfo.toDash({
      manifest_options: { is_sabr: useSabr, captions_format: 'vtt', include_thumbnails: false },
    } as any);
    if (gen !== generation) return;
    const filtered = filterDash(xml, !!cmd.audioOnly, !!cmd.preferHwCodecs);
    const b64 = toBase64(new TextEncoder().encode(filtered));
    manifestUri = `data:application/dash+xml;base64,${b64}`;
  }
  if (!manifestUri) throw new Error('could not find a manifest URI');

  // YouTube's live DASH segment signatures are tied to a player response and stop working
  // after about 30 seconds; refresh the player response periodically and route manifest
  // updates through the latest one. Also reuse the latest BaseURL for each segment request.
  const isDashLive = currentIsLive && liveDvr && manifestUri.includes('/api/manifest/dash/');
  const liveBaseUrls = new Map<string, string>();
  let currentManifest = manifestUri;
  let manifestAt = Date.now();
  let manifestRefreshing = false;
  const refreshManifest = async () => {
    if (!isDashLive || manifestRefreshing) return;
    manifestRefreshing = true;
    try {
      const pr = await androidLivePlayer(videoId);
      const nsd = pr?.streamingData;
      if (pr?.playabilityStatus?.status === 'OK' && nsd?.dashManifestUrl) {
        currentManifest = `${nsd.dashManifestUrl}/mpd_version/7`;
      }
    } catch {
    } finally {
      manifestAt = Date.now();
      manifestRefreshing = false;
    }
  };
  if (currentIsLive || isPostLiveDVR) {
    const ne = p.getNetworkingEngine();
    ne?.registerRequestFilter(async (type, request) => {
      if (isDashLive && Date.now() - manifestAt > 10000) await refreshManifest();
      if (isDashLive && type === shaka.net.NetworkingEngine.RequestType.MANIFEST) {
        request.uris = [viaProxy(currentManifest)];
        return;
      }
      if (isDashLive && type === shaka.net.NetworkingEngine.RequestType.SEGMENT) {
        request.uris = request.uris.map((uri) => {
          let path = '';
          try {
            const u = new URL(uri);
            path = u.pathname === '/__proxy' ? (u.searchParams.get('__path') || '') : u.pathname + u.search;
          } catch {}
          const itag = path.match(/\/itag\/(\d+)\//)?.[1];
          const seq = path.match(/\/sq\/(\d+)$/)?.[1];
          const base = itag ? liveBaseUrls.get(itag) : undefined;
          return viaProxy(base && seq ? `${base}sq/${seq}` : uri, currentManifest);
        });
        return;
      }
      request.uris = request.uris.map((uri) => viaProxy(uri));
    });
    if (isDashLive) {
      ne?.registerResponseFilter((type, response) => {
        if (type !== shaka.net.NetworkingEngine.RequestType.MANIFEST) return;
        try {
          const xml = shaka.util.StringUtils.fromBytesAutoDetect(response.data);
          for (const m of xml.matchAll(/<BaseURL>([^<]+)<\/BaseURL>/g)) {
            const base = m[1];
            const itag = base.match(/\/itag\/(\d+)\//)?.[1];
            if (itag) liveBaseUrls.set(itag, base.endsWith('/') ? base : `${base}/`);
          }
        } catch {}
      });
      if (liveRefreshTimer !== null) {
        clearInterval(liveRefreshTimer);
        liveRefreshTimer = null;
      }
      liveRefreshTimer = setInterval(() => { void refreshManifest(); }, 10000);
    }
  }

  // Shaka starts live at the manifest edge unless load() gets an explicit start time; seek
  // behind the edge from a pre-fetched manifest copy so the first segment is safely servable.
  let liveStart: number | undefined;
  if (currentIsLive && liveDvr && manifestUri && manifestUri.includes('/api/manifest/dash/')) {
    try {
      const res = await fetch(viaProxy(manifestUri));
      if (res.ok) {
        const end = manifestLiveEnd(await res.text());
        if (end !== undefined) liveStart = end - 35;
      }
    } catch {}
  }
  if (gen !== generation) return;
  const maxHeight = Number(cmd.maxHeight) || 0;
  const qualityPick = Number(cmd.quality) || 0;
  // Live streams have 1-second segments; demanding a large buffer or switching variants
  // quickly makes them stall and jump. Buffer a couple of seconds before resuming and only
  // step up when there is real headroom.
  p.configure({
    abr: {
      enabled: true,
      switchInterval: currentIsLive ? 8 : 4,
      useNetworkInformation: false,
      bandwidthUpgradeTarget: currentIsLive ? 0.8 : 0.85,
      restrictions: { minHeight: 0, maxHeight: maxHeight > 0 ? maxHeight : Infinity },
    },
    streaming: {
      bufferingGoal: currentIsLive ? 15 : 120,
      rebufferingGoal: currentIsLive ? 2 : 0.5,
      bufferBehind: currentIsLive ? 30 : 300,
      liveSync: currentIsLive && liveDvr
        ? {
            enabled: true,
            targetLatency: 35,
            targetLatencyTolerance: 10,
            maxPlaybackRate: 1.05,
            minPlaybackRate: 0.95,
            panicMode: true,
            panicThreshold: 20,
          }
        : { enabled: false, panicMode: false },
    },
  });
  await p.load(manifestUri, currentIsLive ? liveStart : start);
  if (gen !== generation) return;
  if (qualityPick > 0) applyQualityChoice(qualityPick, maxHeight);
  // A SABR player reload can leave the fresh load at 0:00 despite the start argument.
  if (!currentIsLive && start > 0 && Math.abs(video.currentTime - start) > 2) video.currentTime = start;
  video.playbackRate = speed;
  video.volume = volume;
  video.muted = muted;
  video.loop = loop;
  loading = false;
  if (!wantsPlay) {
    video.pause();
  } else {
    try { await video.play(); } catch (e) { log('play() rejected:', String(e)); }
  }
  if (currentIsLive && liveDvr && liveStart === undefined) {
    const r = p.seekRange();
    const seek = Math.max(r.start, r.end - 35);
    if (Number.isFinite(seek)) video.currentTime = seek;
  }
  postState();
}

async function loadFile(cmd: any) {
  wantsPlay = !cmd.paused;
  volume = Math.min(1, Math.max(0, (Number(cmd.volume) ?? 100) / 100));
  speed = Number(cmd.speed) || 1;
  video.volume = volume;
  video.muted = muted;
  video.playbackRate = speed;
  video.loop = loop;
  loading = true;
  postState();
  const loaded = new Promise<void>((resolve, reject) => {
    const onMeta = () => { cleanupListeners(); resolve(); };
    const onErr = () => { cleanupListeners(); reject(new Error(video.error?.message || 'cannot play file')); };
    const cleanupListeners = () => { video.removeEventListener('loadedmetadata', onMeta); video.removeEventListener('error', onErr); };
    video.addEventListener('loadedmetadata', onMeta);
    video.addEventListener('error', onErr);
  });
  video.src = cmd.url;
  video.load();
  await loaded;
  const start = Math.max(0, Number(cmd.start) || 0);
  if (start > 0 && Number.isFinite(video.duration)) video.currentTime = Math.min(start, Math.max(0, video.duration - 0.5));
  loading = false;
  if (wantsPlay) {
    try { await video.play(); } catch (e) { log('play() rejected:', String(e)); }
  } else {
    video.pause();
  }
  postState();
}

async function load(cmd: any) {
  if (cmd.videoControls !== undefined) videoControls = !!cmd.videoControls;
  if (cmd.subtitlesButton !== undefined) subtitlesButton = !!cmd.subtitlesButton;
  const gen = ++generation;
  await cleanup();
  if (gen !== generation) return;
  mode = cmd.kind === 'file' ? 'file' : 'youtube';
  chapters = [];
  try {
    if (mode === 'file') await loadFile(cmd);
    else await loadYoutube(cmd, gen);
  } catch (e: any) {
    if (gen !== generation) return;
    const d = e?.detail ?? (e?.data ? e : undefined);
    const detail = Array.isArray(d?.data)
      ? d.data.map((x: any) => (typeof x === 'string' || typeof x === 'number' ? String(x) : x?.message ? String(x.message) : '')).filter(Boolean).join(' ')
      : '';
    const msg = d ? `${d.message || 'Shaka error'} (${d.category ?? ''}/${d.code ?? ''})${detail ? `: ${detail}` : ''}` : String(e?.message || e);
    log('load error:', msg);
    lastError = msg;
    loadFailed = true;
    loading = false;
    mode = 'none';
    try { video.pause(); } catch {}
    postState();
  }
}

function addSubtitle(vtt: string) {
  if (subTrackEl) {
    subTrackEl.remove();
    subTrackEl = null;
  }
  if (subUrl) { URL.revokeObjectURL(subUrl); subUrl = null; }
  const blob = new Blob([vtt], { type: 'text/vtt' });
  subUrl = URL.createObjectURL(blob);
  const track = document.createElement('track');
  track.kind = 'subtitles';
  track.label = 'Subtitles';
  track.srclang = 'en';
  track.src = subUrl;
  track.default = true;
  video.appendChild(track);
  subTrackEl = track;
  subOn = true;
  subPending = true;
  const apply = () => {
    if (track.track) {
      track.track.mode = subOn ? 'showing' : 'disabled';
      subPending = false;
    }
  };
  track.addEventListener('load', apply);
  setTimeout(apply, 100);
  postState();
}

function showSubtitle(on: boolean) {
  subOn = on;
  if (subTrackEl?.track) subTrackEl.track.mode = on ? 'showing' : 'disabled';
  postState();
}

function updateStats() {
  if (!statsEl) return;
  statsEl.style.display = statsOn ? 'block' : 'none';
  if (!statsOn) return;
  const p: any = player;
  const stats = p?.getStats?.();
  const active = p?.getVariantTracks?.().find((t: any) => t.active);
  const lines = [
    `pos ${video.currentTime.toFixed(2)} / ${(Number.isFinite(video.duration) ? video.duration : 0).toFixed(2)}`,
    `res ${active?.width ?? video.videoWidth}x${active?.height ?? video.videoHeight} (${active?.height ?? video.videoHeight}p)`,
    `track ${active?.videoCodecs || ''} / ${active?.audioCodecs || ''}`,
    `buffered ${video.buffered.length ? (video.buffered.end(video.buffered.length - 1) - video.currentTime).toFixed(2) : '0'}s`,
    `bandwidth ${stats?.estimatedBandwidth ? Math.round(stats.estimatedBandwidth / 1000) + ' kbps' : '-'}`,
  ];
  statsEl.textContent = lines.join('\n');
}

function togglePauseNow() {
  if (video.paused) {
    wantsPlay = true;
    return video.play().catch((e) => log('play failed', String(e)));
  }
  wantsPlay = false;
  video.pause();
}

function seekToNow(t: number) {
  const dur = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : Infinity;
  video.currentTime = Math.max(0, Math.min(t, dur));
  updateControls();
}

function seekByNow(delta: number) {
  seekToNow((Number.isFinite(video.currentTime) ? video.currentTime : 0) + delta);
}

function setVolumeNow(pct: number, unmute: boolean) {
  const v = Math.max(0, Math.min(100, Number(pct) || 0));
  volume = v / 100;
  video.volume = volume;
  if (unmute) {
    muted = false;
    video.muted = false;
  }
  updateControls();
}

function toggleMuteNow() {
  muted = !video.muted;
  video.muted = muted;
  updateControls();
}

function clock(sec: number): string {
  sec = Math.max(0, Math.floor(Number(sec) || 0));
  const h = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}` : `${m}:${String(s).padStart(2, '0')}`;
}

function controlsActive(): boolean {
  return !!video && videoControls && mode !== 'none' && !loadFailed;
}

function setU(): number {
  const u = Math.max(1, window.innerHeight / 540);
  document.documentElement.style.setProperty('--u', String(u));
  return u;
}

function layoutControls() {
  if (!ctl) return;
  const u = setU();
  const width = window.innerWidth;
  const bar = Math.round(46 * u), m = Math.round(12 * u);
  const sizes: Record<string, number> = { vol: Math.round(96 * u), time: Math.round(138 * u) };
  const present: Record<string, boolean> = {
    play: true, prev: true, next: true, mute: true, vol: true, time: true,
    back10: true, fwd10: true, cc: subtitlesButton, settings: true, pip: true, full: true,
  };
  const size = (n: string) => sizes[n] ?? bar;
  let total = 0;
  for (const n of Object.keys(present)) if (present[n]) total += size(n);
  for (const n of ['back10', 'fwd10', 'pip', 'cc', 'prev', 'time', 'vol', 'settings']) {
    if (total <= width - 2 * m) break;
    if (present[n]) { present[n] = false; total -= size(n); }
  }
  for (const n of Object.keys(present)) {
    const el = document.querySelector(`[data-ctl="${n}"]`) as HTMLElement | null;
    if (el) el.classList.toggle('ctl-off', !present[n]);
  }
}

function hideTip() {
  if (!ctl) return;
  ctl.tip.style.display = 'none';
  ctl.preview.style.display = 'none';
}

function hideControls() {
  if (ctlHideTimer !== null) { clearTimeout(ctlHideTimer); ctlHideTimer = null; }
  ctlVisible = false;
  if (ctl) {
    ctl.root.classList.remove('on');
    hideTip();
  }
}

function inPanel(x: number, y: number): boolean {
  if (!ctl) return false;
  const r = ctl.root.getBoundingClientRect();
  return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}

function scheduleHide(delay?: number) {
  if (ctlHideTimer !== null) { clearTimeout(ctlHideTimer); ctlHideTimer = null; }
  if (!ctlVisible || !ctl) return;
  if (delay === undefined && lastMouseX >= 0 && inPanel(lastMouseX, lastMouseY)) return;
  ctlHideTimer = window.setTimeout(() => {
    ctlHideTimer = null;
    hideControls();
  }, delay ?? 2500);
}

function frameForTime(t: number): { sheet: number; x: number; y: number; frameW: number; frameH: number } | null {
  const sd = storyboardData;
  if (!sd || !sd.interval || sd.interval <= 0 || !sd.sheets || !sd.sheets.length || !sd.cols || !sd.rows) return null;
  const n = sd.n || sd.sheets.length;
  const per = sd.cols * sd.rows;
  const index = Math.floor(Math.max(0, t) / sd.interval);
  const sheet = Math.min(Math.floor(index / per), n - 1);
  const onSheet = sheet === n - 1 ? (sd.last_frames || per) : per;
  let cell = Math.min(index - sheet * per, onSheet - 1);
  if (Math.floor(index / per) > n - 1) cell = onSheet - 1;
  const frameW = Number(sd.w) || 0, frameH = Number(sd.h) || 0;
  if (!frameW || !frameH) return null;
  return { sheet, x: (cell % sd.cols) * frameW, y: Math.floor(cell / sd.cols) * frameH, frameW, frameH };
}

function sheetCanvas(i: number): HTMLCanvasElement | null {
  const sd = storyboardData;
  const raw = sd?.sheets?.[i];
  if (!raw || !raw.file) return null;
  const cached = sheetCache.get(i);
  if (cached instanceof HTMLCanvasElement) return cached;
  if (cached) return null;
  const gen = sheetGen;
  const p = fetch(raw.file).then((r) => r.arrayBuffer()).then((buf) => {
    const w = Number(raw.w) || 0, h = Number(raw.h) || 0;
    if (!w || !h) return null;
    const src = new Uint8ClampedArray(buf);
    if (src.length < w * h * 4) return null;
    const dst = new Uint8ClampedArray(w * h * 4);
    for (let k = 0; k < dst.length; k += 4) {
      dst[k] = src[k + 2];
      dst[k + 1] = src[k + 1];
      dst[k + 2] = src[k];
      dst[k + 3] = src[k + 3];
    }
    const c = document.createElement('canvas');
    c.width = w;
    c.height = h;
    const g = c.getContext('2d');
    if (!g) return null;
    g.putImageData(new ImageData(dst, w, h), 0, 0);
    return c;
  }).catch(() => null);
  sheetCache.set(i, p);
  p.then((c) => {
    if (gen !== sheetGen) return;
    sheetCache.set(i, c);
    if (ctlVisible) updateTip();
  });
  return null;
}

function updateTip() {
  if (!ctl) return;
  if (currentIsLive || !ctlVisible || lastMouseX < 0) { hideTip(); return; }
  const r = ctl.seek.getBoundingClientRect();
  if (lastMouseX < r.left || lastMouseX > r.right || lastMouseY < r.top || lastMouseY > r.bottom) { hideTip(); return; }
  const dur = Number.isFinite(video.duration) ? video.duration : 0;
  const frac = r.width > 0 ? Math.min(1, Math.max(0, (lastMouseX - r.left) / r.width)) : 0;
  const t = frac * dur;
  const u = Math.max(1, window.innerHeight / 540);
  const lw = Math.round(54 * u);
  ctl.tip.style.display = 'flex';
  ctl.tipTime.textContent = clock(t);
  let frameW = 0;
  let drawn = false;
  if (storyboardData) {
    const frame = frameForTime(t);
    if (frame) {
      frameW = frame.frameW;
      const sheet = sheetCanvas(frame.sheet);
      if (sheet) {
        const pw = Math.round(frame.frameW), ph = Math.round(frame.frameH);
        if (ctl.preview.width !== pw || ctl.preview.height !== ph) { ctl.preview.width = pw; ctl.preview.height = ph; }
        const g = ctl.preview.getContext('2d');
        if (g) {
          g.clearRect(0, 0, pw, ph);
          g.drawImage(sheet, frame.x, frame.y, frame.frameW, frame.frameH, 0, 0, pw, ph);
          ctl.preview.style.display = 'block';
          ctl.preview.style.width = `${pw}px`;
          ctl.preview.style.height = `${ph}px`;
          drawn = true;
        }
      }
    }
  }
  if (!drawn) ctl.preview.style.display = 'none';
  const half = Math.max(drawn ? frameW : 0, lw) / 2 + Math.round(6 * u);
  const hx = Math.max(half, Math.min(window.innerWidth - half, lastMouseX));
  ctl.tip.style.left = `${hx}px`;
}

function updateStatus() {
  if (!ctl) return;
  const active = videoControls && mode !== 'none' && !loadFailed;
  const seeking = active && video.seeking;
  const buffering = active && (loading || (!video.paused && video.readyState < 3 && !video.ended));
  if (!seeking && !buffering) {
    if (statusTimer !== null) { clearTimeout(statusTimer); statusTimer = null; }
    if (statusShown) { statusShown = false; ctl.status.style.display = 'none'; }
    return;
  }
  if (statusShown) return;
  if (statusTimer !== null) return;
  statusTimer = window.setTimeout(() => {
    statusTimer = null;
    if (!videoControls || mode === 'none' || loadFailed) return;
    const s = video.seeking;
    const b = loading || (!video.paused && video.readyState < 3 && !video.ended);
    if (!s && !b) return;
    statusShown = true;
    ctl.status.style.display = 'block';
  }, 300);
}

function updateControls() {
  if (!ctl) return;
  if (!controlsActive()) {
    if (ctlVisible) hideControls();
    ctl.root.classList.remove('on');
    updateStatus();
    return;
  }
  layoutControls();
  if (ctlVisible) ctl.root.classList.add('on');
  const dur = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : 0;
  const pos = Number.isFinite(video.currentTime) ? Math.max(0, video.currentTime) : 0;
  const frac = dur > 0 ? Math.min(1, Math.max(0, pos / dur)) : 0;
  ctl.time.textContent = currentIsLive ? 'LIVE' : `${clock(pos)} / ${clock(dur)}`;
  ctl.fill.style.width = `${currentIsLive ? 100 : frac * 100}%`;
  ctl.knob.style.left = `${frac * 100}%`;
  ctl.knob.style.display = !currentIsLive && dur > 0 ? 'block' : 'none';
  ctl.playIcon.classList.toggle('ctl-off', !video.paused);
  ctl.pauseIcon.classList.toggle('ctl-off', video.paused);
  const silent = video.muted || video.volume <= 0;
  ctl.volIcon.classList.toggle('ctl-off', silent);
  ctl.mutedIcon.classList.toggle('ctl-off', !silent);
  const vf = video.muted ? 0 : Math.max(0, Math.min(1, video.volume));
  ctl.volFill.style.width = `${vf * 100}%`;
  ctl.volKnob.style.left = `${vf * 100}%`;
  ctl.cc.classList.toggle('on', subOn && !!subTrackEl);
  updateStatus();
}

function postAction(action: string) {
  post({ type: 'action', action });
}

function onMouseMove(e: MouseEvent) {
  lastMouseX = e.clientX;
  lastMouseY = e.clientY;
  if (!controlsActive()) {
    if (ctlVisible) hideControls();
    return;
  }
  if (!ctlVisible && ctl) {
    ctlVisible = true;
    ctl.root.classList.add('on');
  }
  updateControls();
  updateTip();
  scheduleHide();
}

function onMouseLeave() {
  lastMouseX = -1;
  lastMouseY = -1;
  hideTip();
  if (ctlVisible) scheduleHide(400);
}

function seekFromClientX(x: number) {
  if (!ctl) return;
  const r = ctl.seek.getBoundingClientRect();
  const frac = r.width > 0 ? Math.min(1, Math.max(0, (x - r.left) / r.width)) : 0;
  const dur = Number.isFinite(video.duration) && video.duration > 0 ? video.duration : 0;
  if (dur > 0) video.currentTime = frac * dur;
  updateControls();
}

function volumeFromClientX(x: number) {
  if (!ctl) return;
  const r = ctl.vol.getBoundingClientRect();
  const u = Math.max(1, window.innerHeight / 540);
  const vx1 = r.left + 10 * u, vx2 = r.right - 10 * u;
  setVolumeNow(((x - vx1) / Math.max(1, vx2 - vx1)) * 100, true);
}

function setStoryboard(data: any) {
  if (!data || !data.sheets || !data.sheets.length) {
    storyboardData = null;
    sheetCache.clear();
    sheetGen++;
    hideTip();
    return;
  }
  if (storyboardData && (storyboardData.n !== data.n || storyboardData.interval !== data.interval)) {
    sheetCache.clear();
    sheetGen++;
  }
  storyboardData = data;
  if (ctlVisible) updateTip();
}

function runControlAction(act: string | null) {
  switch (act) {
    case 'play': togglePauseNow(); break;
    case 'prev': postAction('prev'); break;
    case 'next': postAction('next'); break;
    case 'mute': toggleMuteNow(); break;
    case 'back10': seekByNow(-10); break;
    case 'fwd10': seekByNow(10); break;
    case 'subtitles': postAction('subtitles'); break;
    case 'menu': {
      const el = document.getElementById('ctl-settings');
      const r = el ? el.getBoundingClientRect() : null;
      const dpr = window.devicePixelRatio || 1;
      if (r && r.width > 0) postAction(`gear ${Math.round((r.left + r.width / 2) * dpr)} ${Math.round((r.top + r.height / 2) * dpr)}`);
      break;
    }
    case 'pip': postAction('pip'); break;
    case 'full': postAction('fullscreen'); break;
  }
}

function refreshAfterAction() {
  if (!ctlVisible && ctl) {
    ctlVisible = true;
    ctl.root.classList.add('on');
  }
  updateControls();
  scheduleHide();
}

function handlePointer(arg: any) {
  if (!ctl) return;
  const kind = String(arg?.kind || '');
  if (kind === 'leave') { onMouseLeave(); return; }
  const rawX = Number(arg?.x), rawY = Number(arg?.y);
  if (!Number.isFinite(rawX) || !Number.isFinite(rawY)) return;
  const dpr = (window as any).devicePixelRatio || 1;
  const x = rawX / dpr, y = rawY / dpr;
  if (kind === 'right') {
    if (mode !== 'none' && !loadFailed) postAction(`menu ${Math.round(rawX)} ${Math.round(rawY)}`);
    return;
  }
  if (kind === 'move') {
    lastMouseX = x;
    lastMouseY = y;
    if (!controlsActive()) {
      if (ctlVisible) hideControls();
      return;
    }
    if (!ctlVisible) {
      ctlVisible = true;
      ctl.root.classList.add('on');
    }
    updateControls();
    updateTip();
    scheduleHide();
    return;
  }
  if (kind === 'left') {
    if (mode === 'none' || loadFailed) return;
    if (controlsActive() && ctlVisible) {
      const target = document.elementFromPoint(x, y) as Element | null;
      if (target && target.closest) {
        const btn = target.closest('button[data-act]') as HTMLElement | null;
        if (btn) { runControlAction(btn.getAttribute('data-act')); refreshAfterAction(); return; }
        if (target.closest('#ctl-seek')) { seekFromClientX(x); refreshAfterAction(); return; }
        if (target.closest('#ctl-vol')) { volumeFromClientX(x); refreshAfterAction(); return; }
        if (target.closest('#ctl-panel')) { scheduleHide(); return; }
      }
    }
    togglePauseNow();
    if (arg?.double) postAction('fullscreen');
  }
}

const commands: Record<string, (arg?: any) => any> = {
  load: (arg: any) => load(arg),
  warm: () => {
    ensurePlayer().catch((e) => log('warm player:', String(e)));
    getInnertube().catch((e) => log('warm innertube:', String(e)));
  },
  prefetch: (arg: any) => {
    setAuth(arg?.auth);
    return prefetchYoutube(String(arg?.videoId || ''));
  },
  play: () => { wantsPlay = true; return video.play().catch((e) => log('play failed', String(e))); },
  pause: () => { wantsPlay = false; video.pause(); },
  togglePause: () => togglePauseNow(),
  seekTo: (arg: any) => seekToNow(Number(arg?.time) || 0),
  seekBy: (arg: any) => seekByNow(Number(arg?.delta) || 0),
  setVolume: (arg: any) => setVolumeNow(Number(arg?.volume) || 0, false),
  toggleMute: () => toggleMuteNow(),
  setSpeed: (arg: any) => { speed = Number(arg?.speed) || 1; video.playbackRate = speed; updateControls(); },
  setQuality: (arg: any) => {
    applyQualityChoice(Number(arg?.quality) || 0, Number(arg?.maxHeight) || 0);
    postState();
  },
  setControls: (arg: any) => {
    if (arg?.videoControls !== undefined) videoControls = !!arg.videoControls;
    if (arg?.subtitlesButton !== undefined) subtitlesButton = !!arg.subtitlesButton;
    updateControls();
    if (!controlsActive()) hideControls();
  },
  showControls: () => {
    if (mode === 'none' || loadFailed || !controlsActive()) return;
    refreshAfterAction();
  },
  selectAudioTrack: (arg: unknown) => {
    if (!player) return;
    if (!arg || typeof arg !== 'object' || !('id' in arg)) return;
    const picked = audioTracks().find((a) => a.id === String(arg.id));
    // No safe margin: any kept audio buffer still holds the old track, which would play again
    // when seeking back into the part already watched.
    if (picked) player.selectAudioTrack(picked.track, 0);
    updateControls();
    postState();
  },
  setStoryboard: (arg: any) => setStoryboard(arg?.storyboard),
  pointer: (arg: any) => handlePointer(arg),
  toggleLoop: () => { loop = !loop; video.loop = loop; },
  toggleStats: () => { statsOn = !statsOn; updateStats(); },
  addSubtitle: (arg: any) => addSubtitle(String(arg?.vtt || '')),
  showSubtitles: (arg: any) => showSubtitle(!!arg?.on),
  stop: async () => {
    generation++;
    await cleanup();
    mode = 'none';
    loading = false;
    loadFailed = false;
    wantsPlay = false;
    chapters = [];
    postState();
  },
};

(window as any).__gputube = {
  cmd(arg: any) {
    const fn = commands[arg?.cmd];
    if (!fn) return;
    try {
      const r = fn(arg);
      if (r && typeof r.catch === 'function') r.catch((e: any) => log('cmd error:', String(e)));
      return r;
    } catch (e) {
      log('cmd error:', String(e));
    }
  },
  state: () => ({
    mode, loading, loadFailed, lastError, currentVideoId, currentIsLive,
    position: video?.currentTime, duration: video?.duration, paused: video?.paused,
    tracks: player?.getVariantTracks().filter((t) => t.active).map((t) => ({ w: t.width, h: t.height, v: t.videoCodecs, a: t.audioCodecs })),
    chapters,
  }),
};

function initControls() {
  ctl = {
    root: document.getElementById('controls'),
    seek: document.getElementById('ctl-seek'),
    fill: document.getElementById('ctl-seek-fill'),
    knob: document.getElementById('ctl-seek-knob'),
    tip: document.getElementById('ctl-tip'),
    tipTime: document.getElementById('ctl-tip-time'),
    preview: document.getElementById('ctl-tip-img'),
    playIcon: document.getElementById('ctl-play-icon'),
    pauseIcon: document.getElementById('ctl-pause-icon'),
    volIcon: document.getElementById('ctl-vol-icon'),
    mutedIcon: document.getElementById('ctl-muted-icon'),
    cc: document.getElementById('ctl-cc'),
    time: document.getElementById('ctl-time'),
    vol: document.getElementById('ctl-vol'),
    volFill: document.getElementById('ctl-vol-fill'),
    volKnob: document.getElementById('ctl-vol-knob'),
    status: document.getElementById('status'),
  };
  document.addEventListener('mousemove', onMouseMove);
  document.documentElement.addEventListener('mouseleave', onMouseLeave);
  window.addEventListener('mouseout', (e) => { if (!e.relatedTarget) onMouseLeave(); });
  window.addEventListener('resize', () => { layoutControls(); updateTip(); });
  document.addEventListener('click', (e) => {
    if (!controlsActive()) return;
    const target = e.target as Element | null;
    if (target && target.closest && target.closest('#ctl-panel')) return;
    if (e.button === 0) togglePauseNow();
  });
  document.addEventListener('dblclick', (e) => {
    if (!controlsActive()) return;
    const target = e.target as Element | null;
    if (target && target.closest && target.closest('#ctl-panel')) return;
    postAction('fullscreen');
  });
  document.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    if (!controlsActive()) return;
    const dpr = (window as any).devicePixelRatio || 1;
    postAction(`menu ${Math.round(e.clientX * dpr)} ${Math.round(e.clientY * dpr)}`);
  });
  ctl.root.addEventListener('click', (e: MouseEvent) => {
    const target = e.target as Element | null;
    const b = target && target.closest ? target.closest('button[data-act]') as HTMLElement | null : null;
    if (!b) return;
    e.stopPropagation();
    e.preventDefault();
    runControlAction(b.getAttribute('data-act'));
    refreshAfterAction();
  });
  ctl.seek.addEventListener('pointerdown', (e: PointerEvent) => {
    if (!controlsActive()) return;
    e.preventDefault();
    e.stopPropagation();
    ctlSeekDrag = true;
    lastMouseX = e.clientX;
    lastMouseY = e.clientY;
    try { ctl.seek.setPointerCapture(e.pointerId); } catch {}
    seekFromClientX(e.clientX);
  });
  ctl.seek.addEventListener('pointermove', (e: PointerEvent) => {
    if (!ctlSeekDrag) return;
    e.preventDefault();
    lastMouseX = e.clientX;
    lastMouseY = e.clientY;
    seekFromClientX(e.clientX);
  });
  const endSeek = (e: PointerEvent) => {
    if (!ctlSeekDrag) return;
    ctlSeekDrag = false;
    try { ctl.seek.releasePointerCapture(e.pointerId); } catch {}
    seekFromClientX(e.clientX);
  };
  ctl.seek.addEventListener('pointerup', endSeek);
  ctl.seek.addEventListener('pointercancel', (e: PointerEvent) => {
    ctlSeekDrag = false;
    try { ctl.seek.releasePointerCapture(e.pointerId); } catch {}
  });
  ctl.vol.addEventListener('pointerdown', (e: PointerEvent) => {
    if (!controlsActive()) return;
    e.preventDefault();
    e.stopPropagation();
    ctlVolDrag = true;
    lastMouseX = e.clientX;
    lastMouseY = e.clientY;
    try { ctl.vol.setPointerCapture(e.pointerId); } catch {}
    volumeFromClientX(e.clientX);
  });
  ctl.vol.addEventListener('pointermove', (e: PointerEvent) => {
    if (!ctlVolDrag) return;
    e.preventDefault();
    volumeFromClientX(e.clientX);
  });
  const endVol = (e: PointerEvent) => {
    if (!ctlVolDrag) return;
    ctlVolDrag = false;
    try { ctl.vol.releasePointerCapture(e.pointerId); } catch {}
    volumeFromClientX(e.clientX);
  };
  ctl.vol.addEventListener('pointerup', endVol);
  ctl.vol.addEventListener('pointercancel', (e: PointerEvent) => {
    ctlVolDrag = false;
    try { ctl.vol.releasePointerCapture(e.pointerId); } catch {}
  });
  layoutControls();
  updateControls();
}

function init() {
  video = document.getElementById('video') as HTMLVideoElement;
  statsEl = document.getElementById('stats') as HTMLPreElement;
  video.autoplay = false;
  video.playsInline = true;
  video.preload = 'auto';
  const events = ['loadedmetadata', 'durationchange', 'play', 'playing', 'pause', 'ended', 'volumechange', 'waiting', 'seeking', 'seeked', 'error'];
  for (const name of events) video.addEventListener(name, () => postState());
  initControls();
  setInterval(() => { postState(); updateStats(); }, 250);
  post({ type: 'ready' });
  postState();
  const queued = (window as any).__gtQueue as any[] | undefined;
  if (queued) { for (const c of queued.splice(0)) (window as any).__gputube.cmd(c); }
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
else init();
