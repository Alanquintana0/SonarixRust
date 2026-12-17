/* Soranix: Navidrome (and other Subsonic servers): your own music server as one more service,
   in violet. It works like SoundCloud mode (ytm.js): Soranix plays the server's stream itself in an
   audio element (the same one SoundCloud uses), so the equalizer, visualizer and MilkDrop hear it;
   navidrome-main.js asks the server for everything else. Loaded after ytm.js. */
const ndApi = (fn, ...args) => window.desktop.ndapi(fn, args);
const ND = { base: '', scrobbled: '', hooked: false };
const ND_TABS = [['all', 'Songs'], ['albums', 'Albums'], ['artists', 'Artists']];

// the player: SoundCloud's audio element and controls, with the server's own stream links
const ND_LOCAL = {
  ...SC_LOCAL,
  async hello() {
    const [signedIn, base] = await Promise.all([ndApi('signedIn').catch(() => false), ndApi('base').catch(() => '')]);
    ND.base = base;
    if (signedIn) setTimeout(() => ndStarredRefresh().catch(() => {}), 3000);   // (for the Star / Unstar menus)
    return { signedIn, hasPlayer: true };
  },
  async load(id, startMs) {
    const a = scAudio();
    if (!ND.hooked) { ND.hooked = true; a.addEventListener('timeupdate', ndPlayedEnough); }
    const s = await ndApi('stream', String(id));
    SCP.hls?.destroy(); SCP.hls = null; SCP.cued = null;
    SCP.id = String(id); SCP.meta = s.track; SCP.ended = false; SCP.err = ''; ND.scrobbled = '';
    a.crossOrigin = 'anonymous';   // (Navidrome allows the cross-site read: the equalizer works)
    a.src = s.url;
    if (Number(startMs) > 0) a.addEventListener('loadedmetadata', () => { a.currentTime = Number(startMs) / 1000; }, { once: true });
    await a.play().catch(e => { if (!/interrupted|aborted/i.test(e.message)) throw e; });
    ndApi('scrobble', String(id), false).catch(() => {});   // the server's "now playing"
    return true;
  },
  async cue() { return true; },   // (the server's links don't run out: nothing to get ready)
};
const ndRoute = (fn, args) => (fn in ND_LOCAL ? Promise.resolve().then(() => ND_LOCAL[fn](...args)) : window.desktop.ndapi(fn, args));

// a song counts as played (the server's play count, Recently played) after half of it or 4 minutes,
// as Last.fm counts it
function ndPlayedEnough() {
  const a = SCP.a;
  if (!YT.on || YT.svc !== 'nd' || !a || !SCP.id || ND.scrobbled === SCP.id || !(a.duration > 30)) return;
  if (a.currentTime < Math.min(240, a.duration / 2)) return;
  ND.scrobbled = SCP.id;
  ndApi('scrobble', SCP.id, true).catch(() => {});
}

// lyrics: the server's own (in the file, or an .lrc next to it) when they're timed; otherwise the
// usual ways (LRCLIB...), and the server's untimed ones only when those find nothing
async function ndLyrics(t) {
  if (!YT.on || YT.svc !== 'nd' || svcOfRow(t) !== 'nd') return null;
  return ytCached('lyrnd:' + t.id, YT_KEEP.lookup, () => ndApi('lyrics', t.id));
}
async function withNdLyrics(t, others) {
  const own = await ndLyrics(t).catch(() => null);
  if (own?.syncedLyrics) return own;
  let j = null;
  try { j = await others(); } catch (e) { if (!own) throw e; }
  return j || own;
}

// the server's own web page for an album, artist or playlist (Copy link, Open in browser)
function ndLink(r) {
  if (!ND.base || !r?.id) return '';
  const kind = { album: 'album', artist: 'artist', playlist: 'playlist' }[r.type];
  return kind ? `${ND.base}/app/#/${kind}/${encodeURIComponent(r.id)}/show` : '';
}

// connect: the server's address, your user name and password (the password only makes the login
// token and isn't kept)
async function ndConfirmCertificate(file, address) {
  const server = new URL(address.trim());
  if (server.protocol !== 'https:') throw new Error('Use an HTTPS server address to add a certificate.');
  if (file.size > 65536) throw new Error('Choose a certificate smaller than 64 KB.');
  const pem = (await file.text()).trim();
  const match = /^-----BEGIN CERTIFICATE-----\s+([a-zA-Z0-9+/=\s]+)\s+-----END CERTIFICATE-----$/.exec(pem);
  if (!match) throw new Error('Choose one PEM certificate without a private key.');
  const der = Uint8Array.from(atob(match[1].replace(/\s/g, '')), c => c.charCodeAt(0));
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', der));
  const fingerprint = Array.from(digest, b => b.toString(16).padStart(2, '0')).join(':').toUpperCase();
  const trust = await winConfirm(
    `Trust ${file.name} for ${server.origin} only?\n\nVerify the SHA-256 fingerprint with your server administrator.\n${fingerprint.slice(0, 47)}\n${fingerprint.slice(48)}\n\nLogging out removes this trust.`,
    { title: 'TRUST CERTIFICATE', wide: true, ok: 'Trust and connect' });
  return trust ? pem : null;
}

async function ndConnect() {
  const r = await winDialog({ title: 'CONNECT TO NAVIDROME', wide: true, ok: 'Connect',
    message: 'Your Navidrome server (any Subsonic server works too).\n\nThe address is the one you open Navidrome with in your browser, for example http://192.168.1.10:4533 or https://music.example.com.\n\nYour password makes a login token and is not saved.',
    fields: [
      { label: 'Server address', value: LS.get('ndLastUrl', ''), placeholder: 'http://...:4533', required: true },
      { label: 'User name', value: LS.get('ndLastUser', ''), required: true },
      { label: 'Password', type: 'password', required: true },
      { label: 'Add a trusted CA certificate (optional)', type: 'file', accept: '.crt,.pem,.cer' }],
    note: 'Only for private HTTPS servers. Choose a public CA certificate in PEM format. Leave blank to use the default trust store.' });
  if (!r) return;
  const [url, user, pass, file] = r;
  LS.set('ndLastUrl', url.trim()); LS.set('ndLastUser', user.trim());
  libStatus('Connecting to ' + url.trim() + '...');
  try {
    const certificate = file ? await ndConfirmCertificate(file, url) : '';
    if (certificate === null) return libStatus('Connection canceled.');
    const a = await ndApi('setLogin', url, user, pass, certificate);
    ND.base = a.base || '';
    YT.signedIn = true; YT.account = a.handle || a.name;
    for (const k of await DB.keys()) if (k.startsWith('nd:')) await DB.del(k);   // (another server or user: nothing old shows)
    libStatus('Connected to Navidrome as ' + YT.account + '.');
    showMsg('NAVIDROME CONNECTED AS ' + YT.account.toUpperCase(), 3000);
    ytAccount(); ytLoadPlaylists(); ytRenderTree(); ytOpenNode('ythome');
  } catch (e) {
    libStatus('Could not connect: ' + e.message);
    showMsg('NAVIDROME: ' + e.message.toUpperCase(), 5000);
  }
}

// Starred albums / Starred artists in the library (under Starred songs), and starring a whole
// album or artist from its right-click menu. What's starred is kept for a few minutes.
const ND_STAR_NODES = { ndstaral: ['album', 'Starred albums'], ndstarar: ['artist', 'Starred artists'] };
const ndTreeNodes = () => Object.entries(ND_STAR_NODES).map(([id, [, label]]) => [id, label]);
const ndStarred = (fresh = false) => ytCached('likedmore', 5 * 60000, () => ndApi('starredMore'), fresh);
async function ndOpenStarred(id, push = true) {
  const [kind, title] = ND_STAR_NODES[id];
  const view = { node: id, kind, title, sub: 'Navidrome', rows: [], loading: true };
  setView(view, push);
  try {
    const s = await ndStarred();
    ND.starredNow = { albums: new Set(s.albums.map(a => a.id)), artists: new Set(s.artists.map(a => a.id)) };
    view.rows = (kind === 'album' ? s.albums : s.artists).map(ytItem).filter(r => r && r.type === kind);
    if (!view.rows.length) view.empty = `No starred ${kind}s yet. Right-click an ${kind} > Star on Navidrome.`;
  } catch (e) { view.empty = 'Could not load: ' + e.message; }
  view.loading = false;
  if (L.view === view) renderView();
}
function ndStarItems(r) {
  if (!YT.signedIn || !['album', 'artist'].includes(r.type) || !r.id) return [];
  const item = on => ({ label: on ? 'Star on Navidrome' : 'Unstar', key: on ? 'L' : undefined, fn: () => ndStarItem(r, on) });
  // (whether it's starred: from the kept list when there is one, otherwise both choices)
  const list = ND.starredNow?.[r.type + 's'];
  if (!list) return ['-', item(true), item(false)];
  return ['-', item(!list.has(String(r.id)))];
}
async function ndStarItem(r, on) {
  try {
    await ndApi('starItem', r.type, r.id, on);
    showMsg(`${on ? 'STARRED' : 'UNSTARRED'}: ${String(r.name || '').toUpperCase()}`, 2000);
    await ndStarredRefresh();
    const node = { album: 'ndstaral', artist: 'ndstarar' }[r.type];
    if (L.view?.node === node) ndOpenStarred(node, false);
  } catch (e) { showMsg('NAVIDROME: ' + e.message.toUpperCase(), 4500); }
}
async function ndStarredRefresh() {
  const s = await ndStarred(true);
  ND.starredNow = { albums: new Set(s.albums.map(a => a.id)), artists: new Set(s.artists.map(a => a.id)) };
}
