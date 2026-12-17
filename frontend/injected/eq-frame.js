/* Soranix equalizer: runs inside the music player's own frame (Spotify's Web Playback SDK frame),
   put there by main.js. It finds the player's media element (Spotify keeps it off the page, so it
   is caught the first time the player uses it), and once the equalizer is first switched on it
   sends that element's sound through Web Audio:

     media -> preamp -> 10 peaking filters (Winamp's bands) -> limiter -> speakers

   The filter design follows spotifast's (github.com/crmne/spotifast, src/eq.rs):
   - one second-order peaking filter per band (Audio EQ Cookbook), each as wide as the distance to
     its neighbours (in octaves), since Winamp's bands are unevenly spaced;
   - neighbouring filters overlap, so the gain each filter gets is solved together (Gaussian
     elimination, a few rounds) until what plays meets every slider at its band's centre;
   - flat bands are left out.
   Off: the sound goes straight through (and before the first time it's switched on, the player's
   sound isn't touched at all). Called again (frame reloaded), it only updates the settings. */
(() => {
  if (window.__sxEq) return;
  // Winamp 2's bands, as its equalizer is labelled
  const BANDS = [70, 180, 320, 600, 1000, 3000, 6000, 12000, 14000, 16000];
  const FLAT = 0.05, LIMIT = 36;
  const EQ = { set: null, media: new Set(), wired: new WeakMap(), ctx: null, want: { on: false, pre: 0, bands: Array(10).fill(0) } };
  window.__sxEq = EQ;

  // band widths in octaves: half the way to each neighbour (3 octaves below the lowest, 1 above 16 kHz)
  const oct = BANDS.map(Math.log2);
  const widths = oct.map((o, i) => (o - (i ? oct[i - 1] : o - 3)) / 2 + ((i < 9 ? oct[i + 1] : o + 1) - o) / 2);
  // a peaking filter, as Web Audio builds it from (frequency, Q, gain): its gain at f, in dB
  const qOf = (hz, width, rate) => { const w0 = 2 * Math.PI * hz / rate; return 1 / (2 * Math.sinh(Math.LN2 / 2 * width * w0 / Math.sin(w0))); };
  function coeffs(hz, q, db, rate) {
    const A = Math.pow(10, db / 40), w0 = 2 * Math.PI * hz / rate, al = Math.sin(w0) / (2 * q), c = Math.cos(w0), a0 = 1 + al / A;
    return [(1 + al * A) / a0, -2 * c / a0, (1 - al * A) / a0, -2 * c / a0, (1 - al / A) / a0];
  }
  function dbAt([b0, b1, b2, a1, a2], f, rate) {
    const w = 2 * Math.PI * f / rate, c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
    const nr = b0 + b1 * c1 + b2 * c2, ni = -(b1 * s1 + b2 * s2), dr = 1 + a1 * c1 + a2 * c2, di = -(a1 * s1 + a2 * s2);
    return 10 * Math.log10((nr * nr + ni * ni) / (dr * dr + di * di));
  }
  function solve(m, r) {
    const n = 10; m = m.map(x => x.slice()); r = r.slice();
    for (let c = 0; c < n; c++) {
      let p = c; for (let i = c + 1; i < n; i++) if (Math.abs(m[i][c]) > Math.abs(m[p][c])) p = i;
      [m[c], m[p]] = [m[p], m[c]]; [r[c], r[p]] = [r[p], r[c]];
      if (Math.abs(m[c][c]) < 1e-12) continue;
      for (let i = c + 1; i < n; i++) { const k = m[i][c] / m[c][c]; for (let j = c; j < n; j++) m[i][j] -= k * m[c][j]; r[i] -= k * r[c]; }
    }
    const x = Array(n).fill(0);
    for (let i = n - 1; i >= 0; i--) { let s = r[i]; for (let j = i + 1; j < n; j++) s -= m[i][j] * x[j]; x[i] = Math.abs(m[i][i]) < 1e-12 ? 0 : s / m[i][i]; }
    return x;
  }
  // the gain to give each filter so that, together, they play the sliders
  function solvedGains(target, rate) {
    if (target.every(g => Math.abs(g) <= FLAT)) return Array(10).fill(0);
    const qs = BANDS.map((hz, i) => qOf(hz, widths[i], rate));
    const unit = BANDS.map((_, i) => BANDS.map((hz, j) => dbAt(coeffs(hz, qs[j], 1, rate), BANDS[i], rate)));
    let gains = target.slice();
    for (let round = 0; round < 6; round++) {
      const fs = BANDS.map((hz, j) => (Math.abs(gains[j]) > FLAT ? coeffs(hz, qs[j], gains[j], rate) : null));
      const res = BANDS.map((f, i) => fs.reduce((s, c) => s + (c ? dbAt(c, f, rate) : 0), 0) - target[i]);
      if (res.every(x => Math.abs(x) < 0.01)) break;
      const step = solve(unit, res);
      gains = gains.map((g, j) => Math.max(-LIMIT, Math.min(LIMIT, g - step[j])));
    }
    return gains;
  }

  function graph(el) {
    let g = EQ.wired.get(el);
    if (g) return g;
    const ctx = EQ.ctx || (EQ.ctx = new AudioContext({ latencyHint: 'playback' }));
    if (EQ.sink) applySink();
    const src = ctx.createMediaElementSource(el);
    const pre = ctx.createGain();
    const filters = BANDS.map((hz, i) => { const f = ctx.createBiquadFilter(); f.type = 'peaking'; f.frequency.value = hz; f.Q.value = qOf(hz, widths[i], ctx.sampleRate); f.gain.value = 0; return f; });
    // boosted sound can go past full scale: held just under it instead of crackling
    const lim = ctx.createDynamicsCompressor();
    lim.threshold.value = -1; lim.knee.value = 0; lim.ratio.value = 20; lim.attack.value = 0.002; lim.release.value = 0.08;
    g = { src, pre, filters, lim, path: '' };
    EQ.wired.set(el, g);
    return g;
  }
  // Mac and Linux: the balance, and lower while someone talks (Windows does both in its own mixer,
  // so there this is never used). Everything that plays goes through one left and one right volume.
  function speakers() {
    const ctx = EQ.ctx;
    if (!EQ.mix) return ctx.destination;
    if (!EQ.out) {
      const at = ctx.createGain(); at.channelCount = 2; at.channelCountMode = 'explicit';
      const split = ctx.createChannelSplitter(2), l = ctx.createGain(), r = ctx.createGain(), merge = ctx.createChannelMerger(2);
      at.connect(split); split.connect(l, 0); split.connect(r, 1);
      l.connect(merge, 0, 0); r.connect(merge, 0, 1); merge.connect(ctx.destination);
      l.gain.value = EQ.mix[0]; r.gain.value = EQ.mix[1];
      EQ.out = { at, l, r, merge };
    }
    return EQ.out.at;
  }
  EQ.setMix = (l, r, seconds) => {
    if (!EQ.mix && l === 1 && r === 1) return;
    const first = !EQ.mix; EQ.mix = [l, r];
    if (EQ.out) for (const [n, v] of [[EQ.out.l, l], [EQ.out.r, r]]) n.gain.setTargetAtTime(v, EQ.ctx.currentTime, seconds);
    if (first) apply();
  };
  function route(g, s) {
    const ctx = EQ.ctx, gains = s.on ? solvedGains(s.bands, ctx.sampleRate) : null;
    const live = s.on ? g.filters.filter((f, j) => Math.abs(gains[j]) > FLAT) : [];
    if (s.on) g.filters.forEach((f, j) => f.gain.setTargetAtTime(gains[j], ctx.currentTime, 0.015));
    g.pre.gain.setTargetAtTime(s.on ? Math.pow(10, s.pre / 20) : 1, ctx.currentTime, 0.015);
    // rewired only when which filters run changes (moving a slider within the same set just glides)
    const path = (s.on ? live.map(f => g.filters.indexOf(f)).join(',') + '|on' : 'off') + (EQ.mix ? '|mix' : '');
    if (path === g.path) return;
    g.path = path;
    for (const n of [g.src, g.pre, g.lim, ...g.filters]) n.disconnect();
    if (!s.on) { g.src.connect(speakers()); return; }
    let at = g.src; at.connect(g.pre); at = g.pre;
    for (const f of live) { at.connect(f); at = f; }
    at.connect(g.lim); g.lim.connect(speakers());
  }
  function apply() {
    const s = EQ.want;
    for (const el of EQ.media) {
      // never touched until the equalizer is used: until then the player plays as it always did
      if (!s.on && !EQ.mix && !EQ.wired.has(el)) continue;
      try { route(graph(el), s); } catch (e) { console.warn('[eq]', e.message); }
    }
    if (EQ.ctx && EQ.ctx.state !== 'running') EQ.ctx.resume().catch(() => {});
  }
  // Settings > Sound output: the speakers or headphones to play to, by name (a device's id is
  // different in every site's frame, its name isn't). '' or a device that's gone: the system's.
  EQ.sink = '';
  // (one switch at a time: a switch asked while another is still going is aborted by Chromium)
  let sinkRun = Promise.resolve();
  function applySink() { sinkRun = sinkRun.then(sinkOnce, sinkOnce); return sinkRun; }
  async function sinkOnce() {
    let id = '';
    if (EQ.sink) try { id = (await navigator.mediaDevices.enumerateDevices()).find(d => d.kind === 'audiooutput' && d.label === EQ.sink)?.deviceId || ''; } catch {}
    // (an element going through the equalizer plays where the equalizer's context plays: moving
    //  it by itself is refused)
    for (const el of EQ.media) if (el.setSinkId && !EQ.wired.has(el) && el.sinkId !== id) await el.setSinkId(id).catch(e => console.warn('[sink]', e.message));
    if (EQ.ctx?.setSinkId && EQ.ctx.sinkId !== id) await EQ.ctx.setSinkId(id).catch(e => console.warn('[sink]', e.message));
  }
  // (only while an output is picked: listening makes Chromium watch the cameras too, in a process
  //  of its own that takes about 30 MB)
  const onDevices = () => { if (EQ.sink) applySink(); };
  EQ.setSink = name => {
    EQ.sink = String(name || '');
    try { navigator.mediaDevices[EQ.sink ? 'addEventListener' : 'removeEventListener']('devicechange', onDevices); } catch {}
    applySink(); return true;
  };
  EQ.set = s => { EQ.want = { on: !!s.on, pre: +s.pre || 0, bands: (s.bands || []).slice(0, 10).map(x => +x || 0) }; apply(); return true; };
  // the player's media elements: caught when the player uses them (they're never on the page)
  const catchEl = el => { if (el instanceof HTMLMediaElement && !EQ.media.has(el)) { EQ.media.add(el); if (EQ.want.on || EQ.mix) apply(); if (EQ.sink) applySink(); } };
  const P = HTMLMediaElement.prototype, play = P.play;
  P.play = function (...a) { catchEl(this); return play.apply(this, a); };
  for (const k of ['currentTime', 'paused', 'volume']) {
    const d = Object.getOwnPropertyDescriptor(P, k);
    if (d?.get) Object.defineProperty(P, k, { ...d, get() { catchEl(this); return d.get.call(this); } });
  }
  document.querySelectorAll('audio,video').forEach(catchEl);

  // Passive audio bitrate / sample-rate measurement for MSE players (Spotify Web Playback SDK)
  EQ.stats = { kbps: 0, khz: 0 };
  try {
    const MS = window.MediaSource;
    if (MS && MS.prototype.addSourceBuffer) {
      const add0 = MS.prototype.addSourceBuffer;
      MS.prototype.addSourceBuffer = function (mime) {
        const sb = add0.call(this, mime);
        if (/^audio\//i.test(String(mime || ''))) {
          const ap0 = sb.appendBuffer;
          const win = [];
          let lastEnd = 0;
          sb.appendBuffer = function (buf) {
            const bytes = buf?.byteLength || 0;
            const before = sb.buffered?.length ? sb.buffered.end(sb.buffered.length - 1) : lastEnd;
            const onEnd = () => {
              try {
                const after = sb.buffered?.length ? sb.buffered.end(sb.buffered.length - 1) : before;
                const d = after - before;
                if (after > lastEnd) lastEnd = after;
                if (d > 0.25 && bytes > 1000) {
                  win.push([bytes, d]);
                  if (win.length > 6) win.shift();
                  const tb = win.reduce((s, x) => s + x[0], 0), td = win.reduce((s, x) => s + x[1], 0);
                  if (td > 0.25) {
                    const k = Math.round((tb * 8) / (td * 1000));
                    if (k >= 24 && k <= 2000) EQ.stats.kbps = k;
                  }
                }
                if (EQ.ctx?.sampleRate) EQ.stats.khz = Math.round(EQ.ctx.sampleRate / 1000);
              } catch {}
            };
            sb.addEventListener('updateend', onEnd, { once: true });
            return ap0.call(this, buf);
          };
        }
        return sb;
      };
    }
  } catch {}
})();
