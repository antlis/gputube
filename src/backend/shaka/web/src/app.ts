import shaka from 'shaka-player';
import { Constants, Innertube, Platform, UniversalCache, Utils, YT } from 'youtubei.js/web';
import { SabrStreamingAdapter } from 'googlevideo/sabr-streaming-adapter';
import { buildSabrFormat } from 'googlevideo/utils';
import { ShakaPlayerAdapter } from './ShakaPlayerAdapter';
import { botguardService } from './BotguardService';
import { fetchFunction } from './helpers';

type Chapter = [number, string];

let video: HTMLVideoElement;
let statsEl: HTMLPreElement;
let player: shaka.Player | null = null;
let sabrAdapter: SabrStreamingAdapter | null = null;
let innertube: Innertube | null = null;
let innertubePromise: Promise<Innertube> | null = null;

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

function postState() {
  if (!video) return;
  const activeTrack = player?.getVariantTracks().find((t) => t.active);
  const height = (activeTrack?.height || video.videoHeight || 0) || undefined;
  const buffering = loading || video.readyState < 3 || !!(player && (player as any).isBuffering?.());
  const ended = video.ended && !loop;
  const playing = mode !== 'none' && !loadFailed && (video.readyState >= 1 || video.currentTime > 0) && !ended;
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
  const heights: number[] = Array.from(new Set<number>(
    p.getVariantTracks().map((t: any) => Number(t.height) || 0).filter((h: number) => h > 0),
  ));
  let min = 0;
  let max = cap;
  if (quality > 0) {
    const below = heights.filter((h) => h <= quality);
    const target = below.length ? Math.max(...below) : (heights.length ? Math.min(...heights) : quality);
    min = max = target;
  }
  p.configure({ abr: { enabled: true, restrictions: { minHeight: min, maxHeight: max } } });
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
      .then((it) => {
        innertube = it;
        return it;
      })
      .catch((e) => { innertubePromise = null; throw e; });
  }
  return innertubePromise;
}

async function fetchPlayerResponse(videoId: string, reloadPlaybackContext?: any) {
  const it = await getInnertube();
  const params: any = {
    videoId,
    contentCheckOk: true,
    racyCheckOk: true,
    client: 'VISIONOS',
    playbackContext: {
      contentPlaybackContext: { signatureTimestamp: it.session.player?.signature_timestamp },
    },
  };
  if (reloadPlaybackContext) params.playbackContext.reloadPlaybackContext = reloadPlaybackContext;
  return it.actions.execute('/player', params);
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
  player.addEventListener('error', (e: any) => {
    const detail = e?.detail;
    const msg = detail ? `${detail.message || 'Shaka error'} (${detail.category ?? ''}/${detail.code ?? ''})${Array.isArray(detail.data) && detail.data.length ? `: ${detail.data.filter((x: any) => typeof x === 'string' || typeof x === 'number').join(' ')}` : ''}` : String(e?.message || e);
    log('shaka error:', msg);
    lastError = msg;
    loadFailed = true;
    loading = false;
    postState();
  });
  await player.attach(video);
  return player;
}

async function cleanup() {
  loadFailed = false;
  lastError = null;
  loading = false;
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

  const it = await getInnertube();
  if (gen !== generation) return;
  const resp = await fetchPlayerResponse(videoId);
  if (gen !== generation) return;
  const playerResponse = resp.data ?? resp;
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

  const sabrUrl = sd.server_abr_streaming_url ? await it.session.player!.decipher(sd.server_abr_streaming_url) : undefined;
  if (gen !== generation) return;
  const useSabr = !!sabrUrl && !!sd.adaptive_formats?.length && !isPostLiveDVR;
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
    manifestUri = sd.dash_manifest_url ? `${sd.dash_manifest_url}/mpd_version/7` : sd.hls_manifest_url;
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

  const maxHeight = Number(cmd.maxHeight) || 0;
  const qualityPick = Number(cmd.quality) || 0;
  p.configure({
    abr: { enabled: true, switchInterval: 4, useNetworkInformation: false, restrictions: { minHeight: 0, maxHeight: maxHeight > 0 ? maxHeight : Infinity } },
  });
  await p.load(manifestUri, currentIsLive ? undefined : start);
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
    const d = e?.detail;
    const msg = d ? `${d.message || 'Shaka error'} (${d.category ?? ''}/${d.code ?? ''})${Array.isArray(d.data) && d.data.length ? `: ${d.data.filter((x: any) => typeof x === 'string' || typeof x === 'number').join(' ')}` : ''}` : String(e?.message || e);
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
  const sizes: Record<string, number> = { vol: Math.round(96 * u), time: Math.round(138 * u), speed: Math.round(60 * u) };
  const present: Record<string, boolean> = {
    play: true, prev: true, next: true, mute: true, vol: true, time: true,
    back10: true, fwd10: true, cc: subtitlesButton, speed: true, pip: true, full: true,
  };
  const size = (n: string) => sizes[n] ?? bar;
  let total = 0;
  for (const n of Object.keys(present)) if (present[n]) total += size(n);
  for (const n of ['back10', 'fwd10', 'pip', 'cc', 'prev', 'speed', 'time', 'vol']) {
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
  if (!ctlVisible || lastMouseX < 0) { hideTip(); return; }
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
  if (statusShown) {
    ctl.status.textContent = seeking ? 'Seeking…' : 'Buffering…';
    return;
  }
  if (statusTimer !== null) return;
  statusTimer = window.setTimeout(() => {
    statusTimer = null;
    if (!videoControls || mode === 'none' || loadFailed) return;
    const s = video.seeking;
    const b = loading || (!video.paused && video.readyState < 3 && !video.ended);
    if (!s && !b) return;
    statusShown = true;
    ctl.status.textContent = s ? 'Seeking…' : 'Buffering…';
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
  ctl.time.textContent = `${clock(pos)} / ${clock(dur)}`;
  ctl.fill.style.width = `${frac * 100}%`;
  ctl.knob.style.left = `${frac * 100}%`;
  ctl.knob.style.display = dur > 0 ? 'block' : 'none';
  ctl.playIcon.classList.toggle('ctl-off', !video.paused);
  ctl.pauseIcon.classList.toggle('ctl-off', video.paused);
  const silent = video.muted || video.volume <= 0;
  ctl.volIcon.classList.toggle('ctl-off', silent);
  ctl.mutedIcon.classList.toggle('ctl-off', !silent);
  const vf = video.muted ? 0 : Math.max(0, Math.min(1, video.volume));
  ctl.volFill.style.width = `${vf * 100}%`;
  ctl.volKnob.style.left = `${vf * 100}%`;
  ctl.speed.textContent = `${Number.isFinite(speed) ? String(Number(speed.toFixed(2))) : '1'}×`;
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
    case 'speed': postAction('speed'); break;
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
    speed: document.getElementById('ctl-speed'),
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
