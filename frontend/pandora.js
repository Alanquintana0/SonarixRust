/* Soranix: Pandora as one more service, in blue. Pandora is radio: you play stations (yours,
   one started from a search, or a genre), and Pandora picks the songs, a few at a time. Soranix
   asks for more as the list runs low, so a station plays on and on. Songs play in SoundCloud's
   audio element (like Navidrome), so the equalizer, visualizer and MilkDrop hear them;
   pandora-main.js asks Pandora for everything else. Pandora only works from the USA.
   Loaded after ytm.js. */
// (errors arrive as "Error invoking remote method 'pdapi': Error: ...": only the message itself is kept)
const pdApi = (fn, ...args) => window.desktop.pdapi(fn, args).catch(e => { throw new Error(String(e?.message || e).replace(/^Error invoking remote method '\w+': (Error: )?/, '')); });
const PD = { busy: false, _of: null };
// (app.js, with LS, loads after this file: read when first needed)
Object.defineProperty(PD, 'stationOf', { get: () => (PD._of ||= LS.get('pdStationOf', {})) });

// which station each song came from (to ask for more songs, and fresh ones when a link ran out)
function pdRemember(list) {
  if (!Array.isArray(list)) return list;
  for (const s of list) if (s?.videoId && s.station) PD.stationOf[s.videoId] = s.station;
  const keys = Object.keys(PD.stationOf);
  if (keys.length > 300) for (const k of keys.slice(0, keys.length - 300)) delete PD.stationOf[k];
  LS.set('pdStationOf', PD.stationOf);
  return list;
}
// a station's next songs as rows, not already in the list
async function pdFresh(station) {
  const have = new Set(S.now.map(t => t.id));
  return pdRemember(await pdApi('more', station)).map(ytRow).filter(r => r && !have.has(r.id));
}

const PD_LOCAL = {
  ...SC_LOCAL,
  async hello() { return { signedIn: await pdApi('signedIn').catch(() => false), hasPlayer: true }; },
  async load(id, startMs) {
    const a = scAudio();
    let s = await pdApi('stream', String(id));
    if (s.expired) {
      // Pandora's song links run out after a few hours (and with every restart): the station's
      // next songs take this one's place, and its other old songs' right after it
      const station = s.station || PD.stationOf[id];
      if (!station) throw new Error('This Pandora song ran out: play its station again');
      showMsg('PANDORA: GETTING FRESH SONGS FROM THE STATION...', 2500);
      const rows = await pdFresh(station);
      if (!rows.length) throw new Error('the station gave no songs');
      const i = S.now.findIndex(t => t.id === String(id));
      // (only this station's songs: in a mixed playlist, your other songs after them stay)
      let n = i; while (S.now[n] && svcOfRow(S.now[n]) === 'pd' && PD.stationOf[S.now[n].id] === station) n++;
      if (i >= 0) { S.now.splice(i, n - i, ...rows); S.plCur = i; saveNow(); renderPL(false); }
      s = await pdApi('stream', rows[0].id);
      if (s.expired) throw new Error('Pandora gave no playable song');
      id = rows[0].id;
    }
    SCP.hls?.destroy(); SCP.hls = null; SCP.cued = null;
    SCP.id = String(id); SCP.meta = s.track; SCP.ended = false; SCP.err = '';
    SCP.kbps = s.track.kbps || 64; SCP.khz = 44;
    a.crossOrigin = 'anonymous';
    a.src = s.url;
    if (Number(startMs) > 0) a.addEventListener('loadedmetadata', () => { a.currentTime = Number(startMs) / 1000; }, { once: true });
    await a.play().catch(e => { if (!/interrupted|aborted/i.test(e.message)) throw e; });
    pdPlayed(s.track?.station || PD.stationOf[String(id)]);   // (the stations' order: recently played)
    return true;
  },
  async cue() { return true; },
};
/* Your stations' order in the library: recently played first (Soranix keeps when each one last
   played: Pandora's list doesn't say), A to Z, or Pandora's own. Shuffle stays on top (Liked). */
function pdSorted(list, how, playedAt) {
  if (how === 'az') return list.slice().sort((a, b) => String(a.name).localeCompare(String(b.name), undefined, { sensitivity: 'base', numeric: true }));
  if (how === 'pandora') return list.slice();
  // (recently played: the ones played, newest first; then the rest in Pandora's order)
  return list.map((p, i) => [p, i]).sort((x, y) => ((playedAt[y[0].id] || 0) - (playedAt[x[0].id] || 0)) || x[1] - y[1]).map(x => x[0]);
}
const pdSortNow = () => LS.get('pdSort', 'recent');
// the button above Discover's tiles: the order now; a click, the next one
const PD_ORDERS = ['recent', 'az', 'pandora'];
const pdSortLabel = () => ({ recent: 'Sort: recently played', az: 'Sort: A to Z', pandora: "Sort: Pandora's order" })[pdSortNow()] || 'Sort: recently played';
const pdSortNext = () => PD_ORDERS[(PD_ORDERS.indexOf(pdSortNow()) + 1) % PD_ORDERS.length];
// a new order: the sidebar, and Discover's tiles when they're showing
function pdSortSet(k) { LS.set('pdSort', k); ytRenderTree(); if (L.view?.node === 'ythome') ytHome(); }
function pdPlayed(station) {
  if (!station) return;
  const at = LS.get('pdPlayedAt', {});
  if (at[station] && Date.now() - at[station] < 60000) return;   // (the same station's next song: no change)
  at[station] = Date.now(); LS.set('pdPlayedAt', at);
  if (YT.svc === 'pd' && pdSortNow() === 'recent') ytRenderTree();
}
// your stations (Discover's tiles): Shuffle first, then sorted as the sidebar is
const pdStationOrder = items => {
  const quick = items.filter(x => /^Shuffle/.test(x.sub || ''));
  return [...quick, ...pdSorted(items.filter(x => !quick.includes(x)), pdSortNow(), LS.get('pdPlayedAt', {}))];
};
// right-click on one of your stations: how they're sorted
const pdSortItems = () => [
  { label: 'Stations: recently played first', check: pdSortNow() === 'recent', fn: () => pdSortSet('recent') },
  { label: 'Stations: A to Z', check: pdSortNow() === 'az', fn: () => pdSortSet('az') },
  { label: 'Stations: in Pandora\'s order', check: pdSortNow() === 'pandora', fn: () => pdSortSet('pandora') },
];
const pdRoute = async (fn, args) => {
  if (fn in PD_LOCAL) return PD_LOCAL[fn](...args);
  const r = await window.desktop.pdapi(fn, args);
  if (fn === 'playlist' || fn === 'liked' || fn === 'more') pdRemember(r);
  // a station started from a search or Discover is now one of yours: the library shows it
  if (fn === 'playlist' && String(args[0]).startsWith('new:')) setTimeout(() => ytLoadPlaylists(true), 500);
  return r;
};

// the station plays on: when the list is down to its last song, Pandora's next few are added
setInterval(async () => {
  if (!YT.on || YT.svc !== 'pd' || PD.busy || !S.now.length || S.plCur < S.now.length - 2) return;
  const last = S.now.at(-1), station = svcOfRow(last) === 'pd' && PD.stationOf[last.id];
  if (!station || S.src !== 'lib') return;   // (your own playlist window isn't filled)
  PD.busy = true;
  try {
    const rows = await pdFresh(station);
    if (rows.length) { S.now.push(...rows); saveNow(); renderPL(false); }
  } catch (e) { console.warn('[pandora] more songs', e.message); }
  setTimeout(() => { PD.busy = false; }, 5000);   // (Pandora limits how often a station is asked)
}, 2000);

// sign in: your Pandora e-mail and password
async function pdConnect() {
  const r = await winDialog({ title: 'SIGN IN TO PANDORA', wide: true, ok: 'Sign in',
    message: 'Your Pandora account (free or paid). Pandora only plays in the USA.\n\nYour password is kept on this computer, locked with the system keyring, because Pandora asks for it again every few hours. Without a keyring nothing is kept and you sign in each time.',
    fields: [
      { label: 'E-mail', value: LS.get('pdLastUser', ''), required: true },
      { label: 'Password', type: 'password', required: true }] });
  if (!r) return;
  const [user, pass] = r;
  LS.set('pdLastUser', user.trim());
  libStatus('Signing in to Pandora...');
  try {
    const a = await pdApi('setLogin', user, pass);
    YT.signedIn = true; YT.account = a.handle || a.name;
    for (const k of await DB.keys()) if (k.startsWith('pd:')) await DB.del(k);   // (another account: nothing old shows)
    libStatus('Signed in to Pandora as ' + YT.account + '.' + (a.kept ? '' : ' (No keyring here: you sign in again next time.)'));
    showMsg('PANDORA: SIGNED IN AS ' + YT.account.toUpperCase(), 3000);
    ytAccount(); ytLoadPlaylists(); ytRenderTree(); ytOpenNode('ythome');
  } catch (e) {
    libStatus('Could not sign in: ' + e.message);
    showMsg('PANDORA: ' + e.message.toUpperCase(), 5000);
  }
}

// right-click on Pandora songs: thumbs up, thumbs down (skips it, if it's playing), tired of it
function pdSongMenuItems(tracks) {
  if (!YT.signedIn) return [];
  const one = tracks.length === 1 ? tracks[0] : null;
  return [
    { label: 'Thumbs up', key: 'L', fn: () => pdRate(tracks, true) },
    { label: 'Thumbs down (never play it on this station)', fn: () => pdRate(tracks, false) },
    one && { label: "I'm tired of this song (a month off)", fn: () => pdTired(one) },
  ].filter(Boolean);
}
async function pdRate(tracks, up) {
  try {
    for (const t of tracks) await pdApi(up ? 'like' : 'unlike', [t.id]);
    showMsg(`${up ? 'THUMBS UP' : 'THUMBS DOWN'}: ${tracks.length === 1 ? tracks[0].name.toUpperCase() : songs(tracks.length).toUpperCase()}`, 2000);
    if (!up && tracks.some(t => t.id === SCP.id)) ytPlayer.nextTrack();
  } catch (e) { showMsg('PANDORA: ' + e.message.toUpperCase(), 4000); }
}
async function pdTired(t) {
  try {
    await pdApi('tired', t.id);
    showMsg('PANDORA WILL LEAVE OUT ' + t.name.toUpperCase() + ' FOR A MONTH', 2500);
    if (t.id === SCP.id) ytPlayer.nextTrack();
  } catch (e) { showMsg('PANDORA: ' + e.message.toUpperCase(), 4000); }
}
// right-click on one of your stations: delete it
function pdStationItems(r) {
  if (!YT.signedIn || r.type !== 'playlist' || String(r.id).startsWith('new:')) return [];
  const p = YT.playlists.find(x => x.id === r.id);
  if (!p || p.quickMix) return [];
  return ['-', { label: 'Delete station', fn: async () => {
    if (!(await winConfirm(`Delete the Pandora station "${p.name}"?`, { title: 'DELETE STATION', ok: 'Delete' }))) return;
    try { await pdApi('deleteStation', p.id); showMsg('STATION DELETED', 2000); ytLoadPlaylists(true); }
    catch (e) { showMsg('PANDORA: ' + e.message.toUpperCase(), 4000); }
  } }, '-', ...pdSortItems()];
}
