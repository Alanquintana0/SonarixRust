/* Soranix: TuneIn radio (live stations and podcasts) in teal (#14D8CC).
   Works like Plex / Navidrome mode: Soranix plays the station's stream itself in SC_LOCAL's
   <audio> element (hls.js for HLS stations), so the equalizer, visualizer and MilkDrop work when the
   station allows it; tunein-main.js asks TuneIn's directory. No account: Favorites stay on this PC.
   Loaded after plex.js. */
const tiApi = (fn, ...args) => window.desktop.tiapi(fn, args).catch(e => { throw new Error(String(e?.message || e).replace(/^Error invoking remote method '\w+': (Error: )?/, '')); });
const TI_TABS = [['all', 'Stations'], ['albums', 'Podcasts']];
// the library's Browse list: TuneIn's own directory
const TI_BROWSE = [
  ['tib:c=trending', 'Trending'],
  ['tib:c=local', 'Local radio'],
  ['tib:c=music', 'Music'],
  ['tib:c=talk', 'News & talk'],
  ['tib:c=sports', 'Sports'],
  ['tib:id=r0', 'By location'],
  ['tib:c=lang', 'By language'],
  ['tib:c=podcast', 'Podcasts'],
];
const tiTreeNodes = () => [['grp', 'Browse TuneIn'], ...TI_BROWSE];

const TI_LOCAL = {
  ...SC_LOCAL,
  async hello() { return { signedIn: true, hasPlayer: true }; },
  // a live station: no length, the time since you started listening and nothing to go back to, as
  // Radio's stations (radio.js); an episode: its own length and time
  state() { return SCP.meta?.live ? { ...RB_LOCAL.state(), dur: 0 } : SC_LOCAL.state(); },
  seek(ms) { return SCP.meta?.live ? RB_LOCAL.seek(ms) : SC_LOCAL.seek(ms); },
  async load(id, startMs) {
    const a = scAudio();
    const s = await tiApi('stream', String(id));
    SCP.hls?.destroy(); SCP.hls = null; SCP.cued = null;
    SCP.id = String(id); SCP.meta = s.track; SCP.ended = false; SCP.err = ''; SCP.rbFrom = null;
    SCP.kbps = s.kbps || 128; SCP.khz = 44;
    a.crossOrigin = 'anonymous';   // (a station that refuses it plays anyway, without the equalizer: see scAudio)
    if (s.track?.live) {
      // (as Radio's stations: hls.js, or the browser's own way when the list can't be read)
      const viaHls = s.hls && await rbHls(a, s.url, id);
      if (SCP.id !== String(id)) return true;   // (another station was picked meanwhile)
      if (!viaHls) a.src = s.url;
    } else if (s.hls) {
      // (always hls.js: Chromium says "maybe" to HLS on a Mac, then cannot play it)
      await loadHlsJs();
      if (!window.Hls?.isSupported()) throw new Error('this computer cannot play this station');
      // (an episode starts where it was left)
      const h = SCP.hls = new window.Hls(Number(startMs) > 0 ? { startPosition: Number(startMs) / 1000 } : {});
      h.on(window.Hls.Events.ERROR, (_e, d) => { if (d.fatal) { SCP.err = d.details || 'stream failed'; SCP.ended = true; } });
      h.loadSource(s.url); h.attachMedia(a);
    } else {
      a.src = s.url;
      if (Number(startMs) > 0) a.addEventListener('loadedmetadata', () => { a.currentTime = Number(startMs) / 1000; }, { once: true });
    }
    await a.play().catch(e => { if (!/interrupted|aborted/i.test(e.message)) throw e; });
    if (SCP.id === String(id) && SCP.rbFrom == null) SCP.rbFrom = a.currentTime;
    rbStarted();   // (the song on air: radio.js asks for it, as for Radio's stations)
    return true;
  },
  async cue() { return true; },
};
const tiRoute = (fn, args) => (fn in TI_LOCAL ? Promise.resolve().then(() => TI_LOCAL[fn](...args)) : window.desktop.tiapi(fn, args));
// a live station, not a song: no lyrics, scrobbles or downloads for it
const tiLive = t => /^ti:s\d/.test(t?.uri || '');

/* a TuneIn folder (a category, genre, region or language): its stations as a list, or a grid of
   covers when there are podcasts and more folders in it to open */
async function tiBrowse(id, title, push = true) {
  // (a folder opened from inside another keeps the library's selection where it is)
  const view = { node: TI_BROWSE.some(([k]) => k === 'tib:' + id) ? 'tib:' + id : L.node || 'ythome', title, sub: 'TuneIn', kind: 'cards', rows: [], loading: true };
  setView(view, push);
  try {
    const rows = (await ytCached('tib:' + id, YT_KEEP.list, () => ytCall('browse', id))).map(ytItem).filter(Boolean);
    view.rows = rows;
    if (rows.every(r => r.type === 'track')) view.kind = 'track';
    if (!rows.length) view.empty = 'TuneIn has nothing here right now.';
  } catch (e) { view.empty = 'Could not load: ' + e.message; }
  view.loading = false;
  if (L.view === view) renderView();
}

