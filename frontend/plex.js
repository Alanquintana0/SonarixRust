/* Soranix: Plex Media Server (music libraries) in gold (#E5A00D).
   Works like SoundCloud / Navidrome mode: Soranix plays the Plex audio stream directly in
   SC_LOCAL's <audio> element so the equalizer, visualizer and MilkDrop all work; plex-main.js
   handles Plex.tv PIN auth, server discovery, and API calls. Loaded after navidrome.js. */
// (errors arrive as "Error invoking remote method 'pxapi': Error: ...": only the message itself is kept)
const pxApi = (fn, ...args) => window.desktop.pxapi(fn, args).catch(e => { throw new Error(String(e?.message || e).replace(/^Error invoking remote method '\w+': (Error: )?/, '')); });
const PX = { base: '', scrobbled: '', hooked: false, polling: null, sections: [] };
const PX_TABS = [['all', 'Songs'], ['albums', 'Albums'], ['artists', 'Artists']];

const PX_LOCAL = {
  ...SC_LOCAL,
  async hello() {
    const [signedIn, base] = await Promise.all([pxApi('signedIn').catch(() => false), pxApi('base').catch(() => '')]);
    PX.base = base;
    if (signedIn) { setTimeout(() => pxStarredRefresh().catch(() => {}), 3000); pxLoadSections(); }
    return { signedIn, hasPlayer: true };
  },
  async load(id, startMs) {
    const a = scAudio();
    if (!PX.hooked) { PX.hooked = true; a.addEventListener('timeupdate', pxPlayedEnough); }
    const s = await pxApi('stream', String(id));
    SCP.hls?.destroy(); SCP.hls = null; SCP.cued = null;
    SCP.id = String(id); SCP.meta = s.track; SCP.ended = false; SCP.err = ''; PX.scrobbled = '';
    a.crossOrigin = 'anonymous';
    a.src = s.url;
    if (Number(startMs) > 0) a.addEventListener('loadedmetadata', () => { a.currentTime = Number(startMs) / 1000; }, { once: true });
    await a.play().catch(e => { if (!/interrupted|aborted/i.test(e.message)) throw e; });
    pxApi('scrobble', String(id), false, s.track?.dur || 0).catch(() => {});
    return true;
  },
  async cue() { return true; },
};
const pxRoute = (fn, args) => (fn in PX_LOCAL ? Promise.resolve().then(() => PX_LOCAL[fn](...args)) : window.desktop.pxapi(fn, args));

function pxPlayedEnough() {
  const a = SCP.a;
  if (!YT.on || YT.svc !== 'px' || !a || !SCP.id || PX.scrobbled === SCP.id || !(a.duration > 30)) return;
  if (a.currentTime < Math.min(240, a.duration / 2)) return;
  PX.scrobbled = SCP.id;
  pxApi('scrobble', SCP.id, true, Math.round(a.duration * 1000)).catch(() => {});
}

async function pxLyrics(t) {
  if (!YT.on || YT.svc !== 'px' || svcOfRow(t) !== 'px') return null;
  return ytCached('lyrpx:' + t.id, YT_KEEP.lookup, () => pxApi('lyrics', t.id));
}
async function withPxLyrics(t, others) {
  const own = await pxLyrics(t).catch(() => null);
  if (own?.syncedLyrics) return own;
  let j = null;
  try { j = await others(); } catch (e) { if (!own) throw e; }
  return j || own;
}

function pxLink(r) {
  if (!PX.base || !r?.id) return '';
  return `${PX.base}/web/index.html#!/details?key=${encodeURIComponent('/library/metadata/' + r.id)}`;
}

async function pxFinishLogin(a) {
  PX.base = a.base || '';
  YT.signedIn = true;
  YT.account = a.handle || a.name;
  for (const k of await DB.keys()) if (k.startsWith('px:')) await DB.del(k);
  libStatus('Connected to Plex as ' + YT.account + '.');
  showMsg('PLEX CONNECTED AS ' + YT.account.toUpperCase(), 3000);
  ytAccount(); ytLoadPlaylists(); ytRenderTree(); ytOpenNode('ythome');
  pxLoadSections();
}

// Option 1: Sign in via Plex.tv PIN OAuth in the user's browser
async function pxPinConnect() {
  if (PX.polling) { clearInterval(PX.polling); PX.polling = null; }
  libStatus('Opening Plex.tv sign-in in your browser...');
  try {
    const { pinId, clientId } = await pxApi('startPinAuth');
    showMsg('COMPLETE PLEX SIGN-IN IN YOUR BROWSER', 5000);
    let tries = 0, busy = false;   // (one check at a time: finding your server can take longer than 2 seconds)
    PX.polling = setInterval(async () => {
      if (busy) return;
      tries++;
      if (tries > 90) {
        clearInterval(PX.polling); PX.polling = null;
        libStatus('Plex sign-in timed out. Try again.');
        return;
      }
      busy = true;
      try {
        const res = await pxApi('pollPinAuth', pinId, clientId);
        if (res?.done && res.account) {
          clearInterval(PX.polling); PX.polling = null;
          await pxFinishLogin(res.account);
        }
      } catch (e) {
        clearInterval(PX.polling); PX.polling = null;
        libStatus('Could not connect: ' + e.message);
        showMsg('PLEX: ' + e.message.toUpperCase(), 5000);
      } finally { busy = false; }
    }, 2000);
  } catch (e) {
    libStatus('Could not start Plex sign-in: ' + e.message);
    showMsg('PLEX: ' + e.message.toUpperCase(), 5000);
  }
}

// Option 2: Direct Server URL + X-Plex-Token
async function pxConnect() {
  const r = await winDialog({
    title: 'CONNECT TO PLEX', wide: true, ok: 'Connect',
    message: 'Connect directly to your Plex Media Server.\n\nEnter your server address (for example http://192.168.1.10:32400 or https://plex.example.com) and your X-Plex-Token.',
    fields: [
      { label: 'Server address', value: LS.get('pxLastUrl', ''), placeholder: 'http://...:32400', required: true },
      { label: 'X-Plex-Token', type: 'password', required: true },
    ],
  });
  if (!r) return;
  const [url, token] = r;
  LS.set('pxLastUrl', url.trim());
  libStatus('Connecting to ' + url.trim() + '...');
  try {
    const a = await pxApi('setLogin', url, token);
    await pxFinishLogin(a);
  } catch (e) {
    libStatus('Could not connect: ' + e.message);
    showMsg('PLEX: ' + e.message.toUpperCase(), 5000);
  }
}

const PX_STAR_NODES = { pxstaral: ['album', 'Top rated albums'], pxstarar: ['artist', 'Top rated artists'] };
const pxTreeNodes = () => [...Object.entries(PX_STAR_NODES).map(([id, [, label]]) => [id, label]), ...pxLibraryNodes(PX.sections)];

// The server's music libraries (issue #91): with more than one, they're listed in the library
// window under "Libraries", the one in use ticked; clicking another switches to it
const pxLibraryNodes = sections => {
  if (!Array.isArray(sections) || sections.length < 2) return [];
  return [['grp', 'Libraries'], ...sections.map(x => ['pxsec:' + x.id, (x.on ? '✓ ' : '') + (x.title || 'Music library ' + x.id), 1])];
};
async function pxLoadSections() {
  try { PX.sections = await pxApi('sections'); } catch { PX.sections = []; }
  // the library used last time is gone from the server: its kept lists go too
  const now = PX.sections.find(x => x.on)?.id, was = LS.get('pxSection', '');
  if (now && now !== was) {
    LS.set('pxSection', now);
    if (was) { await pxForgetLists(); if (YT.on && YT.svc === 'px') ytOpenNode('ythome'); }
  }
  if (YT.on && YT.svc === 'px') ytRenderTree();
}
// what was kept from another library (Discover, Liked, top rated, searches)
async function pxForgetLists() {
  for (const k of await DB.keys()) if (k.startsWith('px:')) await DB.del(k);
  PX.starredNow = null;
  pxStarredRefresh().catch(() => {});
}
async function pxPickSection(id) {
  if (PX.sections.find(x => x.id === id)?.on) return ytOpenNode('ythome');
  try {
    PX.sections = await pxApi('setSection', id);
    LS.set('pxSection', id);
    await pxForgetLists();
    showMsg('PLEX LIBRARY: ' + String(PX.sections.find(x => x.on)?.title || '').toUpperCase(), 2500);
  } catch (e) { showMsg('PLEX: ' + e.message.toUpperCase(), 4500); }
  ytOpenNode('ythome');
}
const pxStarred = (fresh = false) => ytCached('likedmore', 5 * 60000, () => pxApi('starredMore'), fresh);
async function pxOpenStarred(id, push = true) {
  const [kind, title] = PX_STAR_NODES[id];
  const view = { node: id, kind, title, sub: 'Plex', rows: [], loading: true };
  setView(view, push);
  try {
    const s = await pxStarred();
    PX.starredNow = { albums: new Set(s.albums.map(a => a.id)), artists: new Set(s.artists.map(a => a.id)) };
    view.rows = (kind === 'album' ? s.albums : s.artists).map(ytItem).filter(r => r && r.type === kind);
    if (!view.rows.length) view.empty = `No top rated ${kind}s yet. Right-click an ${kind} > Rate 5 stars on Plex.`;
  } catch (e) { view.empty = 'Could not load: ' + e.message; }
  view.loading = false;
  if (L.view === view) renderView();
}
function pxStarItems(r) {
  if (!YT.signedIn || !['album', 'artist'].includes(r.type) || !r.id) return [];
  const item = on => ({ label: on ? 'Rate 5 stars on Plex' : 'Clear Plex rating', key: on ? 'L' : undefined, fn: () => pxStarItem(r, on) });
  const list = PX.starredNow?.[r.type + 's'];
  if (!list) return ['-', item(true), item(false)];
  return ['-', item(!list.has(String(r.id)))];
}
async function pxStarItem(r, on) {
  try {
    await pxApi('starItem', r.type, r.id, on);
    showMsg(`${on ? 'RATED 5★' : 'RATING CLEARED'}: ${String(r.name || '').toUpperCase()}`, 2000);
    await pxStarredRefresh();
    const node = { album: 'pxstaral', artist: 'pxstarar' }[r.type];
    if (L.view?.node === node) pxOpenStarred(node, false);
  } catch (e) { showMsg('PLEX: ' + e.message.toUpperCase(), 4500); }
}
async function pxStarredRefresh() {
  const s = await pxStarred(true);
  PX.starredNow = { albums: new Set(s.albums.map(a => a.id)), artists: new Set(s.artists.map(a => a.id)) };
}
