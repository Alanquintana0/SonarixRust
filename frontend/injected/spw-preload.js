// Runs in the hidden Spotify web player window (open.spotify.com) before its pages.
// Soranix reads Spotify through this page the way spotifast reads it through its librespot
// session: with the same internal requests Spotify's own player makes (Pathfinder queries), which
// don't count against the Web API's per-app limits. Nothing here sends anything by itself:
// - it notes the access headers the page itself sends with its own requests (kept in this page's
//   memory only, never written anywhere);
// - it finds the current query ids ("persisted query" hashes) in the page's own scripts and its
//   own requests, so they stay right when Spotify updates its player;
// - window.__sxw.query(name, variables) asks one query, like the page does.
(() => {
  if (typeof location !== 'undefined' && location.hostname !== 'open.spotify.com') return;
  if (window.__sxw) return;
  const W = window.__sxw = { h: {}, hashes: {}, at: 0, scanned: false, n: 0, anon: null };
  // this page never plays (Soranix plays through its own player): no DRM module, which saves
  // a whole helper process of memory
  try { Object.defineProperty(Navigator.prototype, 'requestMediaKeySystemAccess', { value: () => Promise.reject(new DOMException('not here', 'NotSupportedError')), configurable: true }); } catch (e) {}
  const getHeader = (headers, key) => {
    if (!headers) return null;
    if (typeof headers.get === 'function') return headers.get(key);
    const want = String(key).toLowerCase();
    if (Array.isArray(headers)) {
      for (const pair of headers) {
        if (Array.isArray(pair) && pair.length >= 2 && String(pair[0]).toLowerCase() === want) return pair[1];
      }
      return null;
    }
    if (typeof headers === 'object') {
      for (const k of Object.keys(headers)) {
        if (String(k).toLowerCase() === want) return headers[k];
      }
    }
    return null;
  };
  const readSessionTag = () => {
    try {
      const el = typeof document !== 'undefined' ? document.getElementById('session') : null;
      const txt = el && el.textContent ? el.textContent.trim() : '';
      if (!txt) return;
      const j = JSON.parse(txt);
      if (typeof j?.isAnonymous === 'boolean' && W.anon === null) W.anon = j.isAnonymous;
      if (j?.isAnonymous === false && j?.accessToken && !W.h.authorization) {
        W.h.authorization = 'Bearer ' + j.accessToken;
        W.at = Date.now();
      }
    } catch (e) {}
  };
  const note = (url, headers) => {
    if (!/(?:^|\/\/)[a-z0-9.-]+\.spotify\.com(?:\/|$)/i.test(String(url))) return;
    const a = getHeader(headers, 'authorization'), c = getHeader(headers, 'client-token');
    if (a && W.anon !== true) { W.h.authorization = a; W.at = Date.now(); }
    if (c) W.h['client-token'] = c;
    const m = /[?&]operationName=([^&]+)&.*sha256Hash%22%3A%22([0-9a-f]{64})/.exec(String(url));
    if (m) W.hashes[decodeURIComponent(m[1])] = m[2];
  };
  const isTokenEndpoint = u => /\/(?:api\/token|get_access_token)(?:\/|\?|$)/i.test(u);
  const isClientTokenEndpoint = u => /clienttoken\.spotify\.com\/v1\/clienttoken/i.test(u);
  const parseTokenPayload = (url, j) => {
    if (!j || typeof j !== 'object') return;
    const u = String(url || '');
    if (isTokenEndpoint(u)) {
      if (typeof j.isAnonymous === 'boolean') W.anon = j.isAnonymous;
      if (j.isAnonymous === true) {
        delete W.h.authorization;
      } else if (j.accessToken) {
        W.h.authorization = 'Bearer ' + j.accessToken;
        W.at = Date.now();
      }
    }
    if (isClientTokenEndpoint(u) && j.granted_token?.token) {
      W.h['client-token'] = j.granted_token.token;
    }
  };
  const inspectResponse = (url, promise) => {
    const u = String(url || '');
    if (!isTokenEndpoint(u) && !isClientTokenEndpoint(u)) return;
    Promise.resolve(promise).then(r => {
      if (!r || typeof r.clone !== 'function') return null;
      return r.clone().json().then(j => parseTokenPayload(u, j));
    }).catch(() => {});
  };
  const f0 = window.fetch;
  window.fetch = function (input, init) {
    let url = '';
    try {
      url = typeof input === 'string' ? input : (input && typeof input.url === 'string' ? input.url : String(input || ''));
      if (typeof Request !== 'undefined' && input instanceof Request && input.headers) note(url, input.headers);
      if (init?.headers) note(url, init.headers);
      if (init?.body && typeof init.body === 'string' && /pathfinder/.test(url)) {
        const b = JSON.parse(init.body); const h = b?.extensions?.persistedQuery?.sha256Hash;
        if (b.operationName && h) W.hashes[b.operationName] = h;
      }
    } catch (e) {}
    const res = f0.apply(this, arguments);
    try { inspectResponse(url, res); } catch (e) {}
    return res;
  };
  const o0 = XMLHttpRequest.prototype.open, s0 = XMLHttpRequest.prototype.setRequestHeader, snd0 = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (m, url) { this.__u = typeof url === 'string' ? url : String(url || ''); this.__h = {}; return o0.apply(this, arguments); };
  XMLHttpRequest.prototype.setRequestHeader = function (k, v) { try { this.__h[String(k).toLowerCase()] = v; note(this.__u, this.__h); } catch (e) {} return s0.apply(this, arguments); };
  XMLHttpRequest.prototype.send = function () {
    try {
      const u = String(this.__u || '');
      if ((isTokenEndpoint(u) || isClientTokenEndpoint(u)) && typeof this.addEventListener === 'function' && !this.__sxTokenHooked) {
        this.__sxTokenHooked = true;
        this.addEventListener('load', () => {
          try {
            if (typeof this.responseText === 'string' && this.responseText) {
              parseTokenPayload(u, JSON.parse(this.responseText));
            }
          } catch (e) {}
        });
      }
    } catch (e) {}
    return snd0.apply(this, arguments);
  };
  // the query ids written in the player's scripts: ("name","query","<64 hex>"). The loaded scripts
  // first; the player's other scripts (pages it hasn't opened) are listed in its main script's
  // chunk map and read too. Kept per player version, so it's done once per Spotify update.
  const grab = t => { for (const m of t.matchAll(/"([A-Za-z0-9]+)","(?:query|mutation)","([0-9a-f]{64})"/g)) if (!W.hashes[m[1]]) W.hashes[m[1]] = m[2]; };
  const objAfter = (t, i) => { const a = t.indexOf('{', i); let d = 0; for (let k = a; k < t.length; k++) { if (t[k] === '{') d++; else if (t[k] === '}' && !--d) return [t.slice(a, k + 1), k + 1]; } return ['', i]; };
  W.scan = async () => {
    const loaded = [...new Set([...document.scripts].map(s => s.src).concat(performance.getEntriesByType('resource').map(r => r.name)).filter(u => /\.js(\?|$)/.test(u) && /spotifycdn/.test(u)))];
    const main = loaded.find(u => /\/web-player\.[0-9a-f]+\.js$/.test(u)) || '';
    let kept = false;
    try { const c = JSON.parse(localStorage.getItem('__sxw_hashes') || 'null'); if (main && c && c.v === main) { Object.assign(W.hashes, c.h); kept = true; } } catch (e) {}
    if (!kept) {
      const read = async u => { try { return await (await f0(u)).text(); } catch (e) { return ''; } };
      let chunks = [];
      for (const u of loaded) {
        const t = await read(u); grab(t);
        if (u === main) {
          const i = t.search(/\.u=e=>""\+\(\(\{/);
          if (i >= 0) {
            const [names, j] = objAfter(t, i), [hashes] = objAfter(t, j);
            const nm = Object.fromEntries([...names.matchAll(/(\d+):"([^"]+)"/g)].map(m => [m[1], m[2]]));
            chunks = [...hashes.matchAll(/(\d+):"([0-9a-f]+)"/g)].map(m => new URL((nm[m[1]] || m[1]) + '.' + m[2] + '.js', main).href);
          }
        }
      }
      chunks = chunks.filter(u => !loaded.includes(u));
      for (let k = 0; k < chunks.length; k += 8) (await Promise.all(chunks.slice(k, k + 8).map(read))).forEach(grab);
      if (main) try { localStorage.setItem('__sxw_hashes', JSON.stringify({ v: main, h: W.hashes })); } catch (e) {}
    }
    W.scanned = true;
    return Object.keys(W.hashes).length;
  };
  W.waitAuth = async (ms = 12000) => {
    const deadline = Date.now() + Math.max(0, Number(ms) || 0);
    let ctDeadline = 0;
    while (true) {
      readSessionTag();
      if (W.anon === true) return false;
      if (W.h.authorization) {
        if (W.h['client-token']) return true;
        if (!ctDeadline) ctDeadline = Math.min(deadline, Date.now() + 1500);
        if (Date.now() >= ctDeadline) return true;
      }
      if (Date.now() >= deadline) break;
      await new Promise(r => setTimeout(r, 150));
    }
    return !!W.h.authorization && W.anon !== true;
  };
  W.status = () => {
    readSessionTag();
    return {
      signedIn: !!W.h.authorization && W.anon !== true,
      hasAuth: !!W.h.authorization,
      hasClientToken: !!W.h['client-token'],
      isAnonymous: W.anon,
      tokenAge: W.at ? Date.now() - W.at : null,
      hashes: Object.keys(W.hashes).length,
      url: location.href,
    };
  };
  W.query = async (name, variables) => {
    if (!W.hashes[name] && !W.scanned) await W.scan();
    const hash = W.hashes[name];
    if (!hash) throw new Error('unknown query ' + name);
    if (!W.h.authorization || W.anon === true) await W.waitAuth(10000);
    if (!W.h.authorization || W.anon === true) throw new Error('not signed in');
    W.n++;
    const r = await f0('https://api-partner.spotify.com/pathfinder/v2/query', {
      method: 'POST',
      headers: { ...W.h, 'content-type': 'application/json;charset=UTF-8', accept: 'application/json', 'app-platform': 'WebPlayer' },
      body: JSON.stringify({ variables: variables || {}, operationName: name, extensions: { persistedQuery: { version: 1, sha256Hash: hash } } }),
    });
    if (r.status === 401) { W.h = {}; throw new Error('signed out (401)'); }
    if (!r.ok) throw new Error('Spotify answered ' + r.status);
    const j = await r.json();
    if (j.errors?.length && (!j.data || Object.values(j.data).every(v => v == null))) throw new Error(j.errors[0].message || 'query failed');
    return j.data;
  };
  W.listHashes = async () => {
    if (!W.scanned) await W.scan();
    return Object.keys(W.hashes).sort();
  };
  W.webApi = async (method, path, body) => {
    if (!W.h.authorization || W.anon === true) await W.waitAuth(10000);
    if (!W.h.authorization || W.anon === true) throw new Error('not signed in');
    const url = /^https:\/\//.test(String(path)) ? String(path) : 'https://api.spotify.com/v1' + (String(path).startsWith('/') ? path : '/' + path);
    if (!/^https:\/\/(api\.spotify\.com|spclient\.wg\.spotify\.com)\//.test(url)) throw new Error('blocked Spotify host');
    W.n++;
    const headers = { ...W.h, accept: 'application/json', 'app-platform': 'WebPlayer' };
    if (body != null) headers['content-type'] = 'application/json;charset=UTF-8';
    const r = await f0(url, { method: String(method || 'GET').toUpperCase(), headers, body: body != null ? JSON.stringify(body) : undefined });
    if (r.status === 401) { W.h = {}; throw new Error('signed out (401)'); }
    if (r.status === 429) { const ra = parseInt(r.headers.get('Retry-After'), 10) || 10; const e = new Error('Spotify asked to wait ' + ra + ' s (429)'); e.status = 429; throw e; }
    if (r.status === 204) return null;
    const txt = await r.text();
    let j = null; try { j = txt ? JSON.parse(txt) : null; } catch {}
    if (!r.ok) throw new Error(j?.error?.message || j?.message || 'Spotify answered ' + r.status);
    return j;
  };
})();
