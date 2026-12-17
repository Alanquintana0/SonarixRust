/* Soranix: Radio Browser (https://www.radio-browser.info/) online radio in mint-teal (#2EE6A8).
   Reuses SC_LOCAL's <audio> element and hls.js so live MP3/AAC/OGG/HLS radio streams play directly
   without needing an account or external browser. Loaded after plex.js. */
const rbApi = (fn, ...args) => window.desktop.rbapi(fn, args);
const RB_TABS = [['all', 'Stations'], ['tag', 'By Genre/Tag'], ['country', 'By Country']];

/* A station has no end: when its connection drops after it really played, it's opened again instead
   of going on to the next one. If it doesn't come back (or drops right away), the next one plays. */
function rbAgain() {
  const a = SCP.a, id = SCP.id, svc = YT.svc;   // (TuneIn's live stations too; its podcast episodes end)
  if (!YT.on || !onAirSvc() || !a || SCP.rbFrom == null || a.currentTime - SCP.rbFrom < 10) return false;
  const LOCAL = svc === 'ti' ? TI_LOCAL : RB_LOCAL;
  showMsg('RADIO: CONNECTING AGAIN...', 2500);
  setTimeout(() => { if (YT.svc === svc && SCP.id === id && !S.stopped) LOCAL.load(id).catch(e => { SCP.err = e.message; SCP.ended = true; }); }, 1000);
  return true;
}

// opens an HLS station with hls.js: true once its list is read, false if that can't be done
async function rbHls(a, url, id) {
  await loadHlsJs().catch(() => {});
  if (!window.Hls?.isSupported?.() || SCP.id !== String(id)) return false;
  const h = SCP.hls = new Hls({ enableWorker: false });
  const ok = await new Promise(done => {
    const late = setTimeout(() => done(false), 10000);
    h.on(Hls.Events.MANIFEST_PARSED, () => { clearTimeout(late); done(true); });
    h.on(Hls.Events.ERROR, (_e, d) => {
      if (!d.fatal) return;
      clearTimeout(late); done(false);
      // (it was playing: opened again, or the next one)
      if (SCP.hls === h && h.rbPlays && !rbAgain()) { SCP.err = d.details || 'stream failed'; SCP.ended = true; }
    });
    h.loadSource(url); h.attachMedia(a);
  });
  if (ok && SCP.hls === h) { h.rbPlays = true; return true; }
  h.destroy(); if (SCP.hls === h) SCP.hls = null;
  return false;
}

const RB_LOCAL = {
  ...SC_LOCAL,
  async hello() {
    return { signedIn: true, hasPlayer: true };
  },
  async load(id) {
    const a = scAudio();
    const s = await rbApi('stream', String(id));
    SCP.hls?.destroy(); SCP.hls = null; SCP.cued = null;
    SCP.id = String(id); SCP.meta = s.track; SCP.ended = false; SCP.err = ''; SCP.rbFrom = null;
    // asked as a cross-site read, so the equalizer gets the sound and not silence (main.js allows
    // it for every station)
    a.crossOrigin = 'anonymous';
    // an HLS station: with hls.js (the browser's own HLS can't read some, like KQED's); one that
    // doesn't let another page read it plays the browser's own way
    const viaHls = s.hls && await rbHls(a, s.url, id);
    if (SCP.id !== String(id)) return true;   // (another station was picked meanwhile)
    if (!viaHls) a.src = s.url;
    await a.play().catch(e => { if (!/interrupted|aborted/i.test(e.message)) throw e; });
    if (SCP.id === String(id) && SCP.rbFrom == null) SCP.rbFrom = a.currentTime;
    rbStarted();
    return true;
  },
  // an HLS station's sound is a window of the last minutes or hours: that's no length, and the
  // time counts from when you started listening
  state() {
    const s = SC_LOCAL.state(), h = SCP.hls;
    if (!s.id || !h || h.levels?.[Math.max(0, h.currentLevel)]?.details?.live === false) return s;
    return { ...s, dur: 0, pos: SCP.rbFrom == null ? 0 : Math.max(0, Math.round((SCP.a.currentTime - SCP.rbFrom) * 1000)) };
  },
  // (live: nothing to go back to)
  seek(ms) { const d = SCP.a?.duration; if (d > 0 && isFinite(d) && RB_LOCAL.state().dur) SC_LOCAL.seek(ms); },
  async cue() { return true; },
};
const rbRoute = (fn, args) => (fn in RB_LOCAL ? Promise.resolve().then(() => RB_LOCAL[fn](...args)) : window.desktop.rbapi(fn, args));

/* ---------- the song on air ----------
   Asked every 20 seconds while a station plays (radio-main.js reads it from the stream itself),
   and shown as the song: title and artist, the station as its album. TuneIn's live stations too
   (tunein-main.js: the same reading, or TuneIn's show on air: kind 'show', no "ON AIR" message). */
const onAirSvc = () => YT.svc === 'rb' || (YT.svc === 'ti' && !!SCP.meta?.live);
const RB = { np: null, npAt: 0, busy: false };
async function rbPollNow() {
  const a = SCP.a, id = SCP.id;
  if (!YT.on || !onAirSvc() || !id || !a || a.paused || RB.busy) return;
  RB.busy = true; RB.npAt = Date.now();
  try {
    const v = await webCall(YT.svc, 'nowPlaying', id).catch(() => null);
    if (SCP.id !== id) return;
    const was = RB.np ? RB.np.artist + '|' + RB.np.title : '', now = v ? v.artist + '|' + v.title : '';
    RB.np = v ? { ...v, id } : null;
    if (was !== now) {
      S.player?.getCurrentState().then(s => { if (s) { onState(s); renderNowInfo(); } }).catch(() => {});
      if (v && v.kind !== 'show') showMsg(`ON AIR: ${(v.artist ? v.artist + ' - ' : '') + v.title}`.toUpperCase(), 3000);
    }
  } finally { RB.busy = false; }
}
setInterval(() => { if (Date.now() - RB.npAt > 20000) rbPollNow(); }, 5000);
// a station just started: asked once it plays, not 20 s later
function rbStarted() { RB.np = null; RB.npAt = 0; setTimeout(rbPollNow, 4000); }
// the player's state with the song on air in place of the station (the station becomes the album)
function rbOnAir(ct, sid) {
  const np = RB.np;
  if (!np || np.id !== sid || !np.title || !ct) return;
  const station = ct.name;
  ct.name = np.title;
  ct.artists = [{ name: np.artist || station, uri: '' }];
  ct.album = { ...ct.album, name: station };
}
