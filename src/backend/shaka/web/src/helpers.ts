import shaka from 'shaka-player';

export function viaProxy(url: string, manifest?: string): string {
  const u = new URL(url);
  if (!/^https?:$/.test(u.protocol)) return url;
  // Shaka request filters see rewritten retries and manifest updates built from response.uri.
  if (u.origin === location.origin && u.pathname === '/__proxy') return url;
  const p = new URL('/__proxy', location.href);
  p.searchParams.set('__host', u.host);
  p.searchParams.set('__path', u.pathname + u.search);
  if (manifest) p.searchParams.set('__manifest', manifest);
  return p.toString();
}

export function checkExtension(): boolean { return false; }
export function getInjectedProxyFunction() { return undefined; }

export async function fetchFunction(input: string | Request | URL, init?: RequestInit): Promise<Response> {
  const url = input instanceof URL ? new URL(input.toString()) : new URL(typeof input === 'string' ? input : input.url);
  if (url.pathname.includes('v1/player')) {
    url.searchParams.set('$fields', 'playerConfig,storyboards,captions,playabilityStatus,streamingData,responseContext.mainAppWebResponseContext.datasyncId,videoDetails.isLive,videoDetails.isLiveContent,videoDetails.title,videoDetails.author,videoDetails.thumbnail');
  }
  const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
  headers.delete('user-agent');
  const proxied = viaProxy(url.toString());
  const req = new Request(proxied, input instanceof Request ? input : undefined);
  return fetch(req, { ...init, headers });
}

export function asMap<K, V>(object: Record<string, V>): Map<K, V> {
  const map = new Map<K, V>();
  for (const key of Object.keys(object)) map.set(key as K, object[key]);
  return map;
}

export function createRecoverableError(message: string, info?: Record<string, any>) {
  return new shaka.util.Error(shaka.util.Error.Severity.RECOVERABLE, shaka.util.Error.Category.NETWORK, shaka.util.Error.Code.HTTP_ERROR, message, { info });
}

export function headersToGenericObject(headers: Headers): Record<string, string> {
  const headersObj: Record<string, string> = {};
  headers.forEach((value, key) => { headersObj[key.trim()] = value; });
  return headersObj;
}

export function makeResponse(headers: Record<string, string>, data: BufferSource, status: number, uri: string, _responseURL: string, request: shaka.extern.Request, requestType: shaka.net.NetworkingEngine.RequestType): shaka.extern.Response & { originalRequest: shaka.extern.Request } {
  if (status >= 200 && status <= 299 && status !== 202) {
    return { uri, originalUri: uri, data, status, headers, originalRequest: request, fromCache: !!headers['x-shaka-from-cache'] };
  }
  let responseText: string | null = null;
  try { responseText = shaka.util.StringUtils.fromBytesAutoDetect(data); } catch {}
  const severity = status === 401 || status === 403 ? shaka.util.Error.Severity.CRITICAL : shaka.util.Error.Severity.RECOVERABLE;
  throw new shaka.util.Error(severity, shaka.util.Error.Category.NETWORK, shaka.util.Error.Code.BAD_HTTP_STATUS, uri, status, responseText, headers, requestType, uri);
}
