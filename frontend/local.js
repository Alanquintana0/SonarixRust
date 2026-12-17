/* ==========================================================================
   Local music player (no sign-in, no network requests)
   - Plays local audio files safely from http://127.0.0.1:8888/lf/<id>
     (byte-range seeking, same-origin <audio> feeding EQ / visualizers / MilkDrop).
   - My music library: All songs, Albums, Artists, Folders + instant local search.
   - Local .lrc / embedded lyrics first, then falls back to normal online lookup.
   - Mixed playlists: uri "file:<id>", svcOfRow 'lf'.
   ========================================================================== */

const LF_STATE = {
  folders: [],
  tracks: [],
  byId: new Map(),
  dlFolder: '',
  node: 'lf:all',
  loaded: false,
};

const LF_AUDIO = {
  a: null,
  id: '',
  meta: null,
  ended: false,
  buffering: false,
  queuedId: '',
  advancing: 0,
};

function locOn() { return YT.on && YT.svc === 'lf'; }

function lfAudio() {
  if (LF_AUDIO.a) return LF_AUDIO.a;
  const a = LF_AUDIO.a = new Audio();
  a.preload = 'auto';
  a.crossOrigin = 'anonymous';
  a.volume = Math.max(0, Math.min(1, S.vol / 100));
  a.addEventListener('loadedmetadata', () => {
    if (isFinite(a.duration) && a.duration > 0 && LF_AUDIO.meta) {
      const ms = Math.round(a.duration * 1000);
      LF_AUDIO.meta.dur = ms;
      if (S.track && S.track.id === LF_AUDIO.id) {
        S.dur = ms;
        S.track.duration_ms = ms;
        renderStatus();
      }
    }
  });
  a.addEventListener('seeking', () => { LF_AUDIO.buffering = true; S.buffering = true; });
  a.addEventListener('waiting', () => { LF_AUDIO.buffering = true; S.buffering = true; });
  a.addEventListener('stalled', () => { LF_AUDIO.buffering = true; S.buffering = true; });
  a.addEventListener('seeked', () => {
    LF_AUDIO.buffering = false; S.buffering = false;
    if (!S.seeking && S.track && S.track.id === LF_AUDIO.id) {
      S.pos = Math.round(a.currentTime * 1000); S.ts = performance.now();
    }
  });
  a.addEventListener('canplay', () => { LF_AUDIO.buffering = false; S.buffering = false; });
  a.addEventListener('playing', () => { LF_AUDIO.buffering = false; S.buffering = false; LF_AUDIO.ended = false; });
  a.addEventListener('ended', () => {
    LF_AUDIO.buffering = false; S.buffering = false; LF_AUDIO.ended = true;
    if (Date.now() - LF_AUDIO.advancing > 1500) {
      LF_AUDIO.advancing = Date.now();
      lfPlayer.nextTrack();
    }
  });
  a.addEventListener('error', () => {
    if (!LF_AUDIO.id) return;
    showMsg('FILE MISSING OR UNREADABLE — SKIPPED', 3000);
    LF_AUDIO.ended = true;
    if (Date.now() - LF_AUDIO.advancing > 1500) {
      LF_AUDIO.advancing = Date.now();
      setTimeout(() => lfPlayer.nextTrack(), 900);
    }
  });
  return a;
}

function lfToRow(t) {
  const art = t.hasCover ? `${location.origin}/lf-art/${t.id}` : '';
  return {
    type: 'track',
    uri: 'file:' + t.id,
    id: String(t.id),
    name: t.title + (t.playable ? '' : " (can't play)"),
    title: t.title,
    artist: t.artist || '',
    artists: t.artist ? t.artist.split(/,\s*/).map(n => ({ id: '', name: n })) : [],
    album: t.album || '',
    dur: t.dur || 0,
    img: art,
    imgLarge: art,
    kbps: t.kbps || 0,
    khz: t.khz || 0,
    fmt: t.fmt || '',
    albumArtist: t.albumArtist || '',
    disc: t.disc || 0,
    comp: !!t.comp,
    track: t.track || 0,
    year: t.year || 0,
    path: t.path || '',
    dir: t.dir || '',
    playable: t.playable !== false,
    hasLyrics: !!t.hasLyrics,
  };
}

function lfApplyList(res) {
  if (!res) return;
  LF_STATE.folders = res.folders || [];
  LF_STATE.dlFolder = res.dlFolder || '';
  LF_STATE.tracks = (res.tracks || []).map(lfToRow);
  LF_STATE.byId.clear();
  for (const r of LF_STATE.tracks) LF_STATE.byId.set(r.id, r);
  LF_STATE.loaded = true;
}

async function lfRefresh(rescan = false) {
  if (!window.desktop?.lf) return;
  const res = await window.desktop.lf(rescan ? 'rescan' : 'list').catch(() => null);
  lfApplyList(res);
  if (locOn()) { lfRenderTree(); lfOpenNode(LF_STATE.node || 'lf:all', false); }
}

/* ------------------------------------------------------------------ Playback */
async function lfPlayRow(row, isQueued = false) {
  if (!row) return;
  const meta = LF_STATE.byId.get(String(row.id)) || row;
  if (meta.playable === false) {
    showMsg(`CANNOT PLAY ${meta.fmt || 'THIS'} FORMAT — SKIPPED`, 2500);
    if (!isQueued && S.plCur + 1 < S.now.length) setTimeout(() => lfPlayIndex(S.plCur + 1), 600);
    return;
  }
  const a = lfAudio();
  LF_AUDIO.id = String(meta.id);
  LF_AUDIO.meta = meta;
  LF_AUDIO.ended = false;
  LF_AUDIO.queuedId = isQueued ? String(meta.id) : '';
  const art = meta.imgLarge || meta.img || '';
  S.track = {
    id: String(meta.id),
    uri: 'file:' + meta.id,
    name: meta.title || meta.name || '',
    artists: meta.artists?.length ? meta.artists.map(x => ({ name: x.name, uri: '' })) : (meta.artist ? [{ name: meta.artist, uri: '' }] : []),
    album: { name: meta.album || '', uri: '', images: art ? [{ url: art, width: 500 }] : [] },
    duration_ms: meta.dur || 0,
  };
  S.dur = meta.dur || 0;
  S.pos = 0; S.ts = performance.now(); S.paused = false; S.stopped = false;
  S.kbps = meta.kbps || 0;
  S.khz = meta.khz || 0;
  a.src = `${location.origin}/lf/${meta.id}`;
  a.volume = Math.max(0, Math.min(1, S.vol / 100));
  renderStatus(); renderNowInfo(); renderPL(false); markLibCurrent(); lyricsForCurrent(); upNextSoon(200);
  audioListen('page');
  if (typeof eqPush === 'function') eqPush();
  try { await a.play(); }
  catch (e) { if (!/interrupted|aborted/i.test(e.message)) showMsg('COULD NOT PLAY FILE: ' + e.message.toUpperCase(), 3000); }
}

function lfPlayIndex(i) {
  const row = S.now[i]; if (!row) return;
  if (svcOfRow(row) !== 'lf') return mixHandoff(i);
  S.plCur = i;
  return lfPlayRow(row, false);
}

function lfPlayQueued() {
  const next = QU.items.shift();
  saveQueue(); renderQueue(); upNextSoon(200);
  if (next) return lfPlayRow(next, true);
}

const lfPlayer = {
  connect() {}, addListener() {}, activateElement() {},
  disconnect() { if (LF_AUDIO.a) LF_AUDIO.a.pause(); },
  togglePlay() {
    const a = lfAudio();
    if (LF_AUDIO.ended) { LF_AUDIO.ended = false; a.currentTime = 0; S.paused = false; S.ts = performance.now(); renderStatus(); return a.play().catch(() => {}); }
    if (a.paused) { S.paused = false; S.ts = performance.now(); renderStatus(); return a.play().catch(() => {}); }
    a.pause(); S.paused = true; S.pos = Math.round(a.currentTime * 1000); renderStatus();
  },
  pause() { if (LF_AUDIO.a) { LF_AUDIO.a.pause(); S.paused = true; S.pos = Math.round(LF_AUDIO.a.currentTime * 1000); renderStatus(); } },
  resume() { const a = lfAudio(); if (LF_AUDIO.ended) { LF_AUDIO.ended = false; a.currentTime = 0; } S.paused = false; S.ts = performance.now(); renderStatus(); return a.play().catch(() => {}); },
  seek(ms) {
    const a = lfAudio();
    let t = Math.max(0, Number(ms) || 0) / 1000;
    if (isFinite(a.duration) && a.duration > 0.05) t = Math.min(t, a.duration - 0.05);
    LF_AUDIO.buffering = true; S.buffering = true; LF_AUDIO.ended = false;
    a.currentTime = t;
    S.pos = Math.round(t * 1000); S.ts = performance.now();
  },
  setVolume(f) { lfAudio().volume = Math.max(0, Math.min(1, Number(f))); },
  getVolume: () => Promise.resolve(S.vol / 100),
  nextTrack() {
    if (S.repeat === 2 && LF_AUDIO.id) { lfPlayer.seek(0); return lfPlayer.resume(); }
    if (QU.items.length) return lfPlayQueued();
    if (S.shuffle && S.now.length) {
      const pool = S.now.map((r, idx) => idx).filter(idx => S.now[idx]?.playable !== false && (S.now.length === 1 || idx !== S.plCur));
      const pick = pool.length ? pool[Math.floor(Math.random() * pool.length)] : Math.floor(Math.random() * S.now.length);
      return lfPlayIndex(pick);
    }
    if (S.now[S.plCur + 1]) return lfPlayIndex(S.plCur + 1);
    if (S.repeat === 1 && S.now.length) return lfPlayIndex(0);
    showMsg('END OF PLAYLIST', 1500);
  },
  previousTrack() {
    if (S.track && curPos() > 3000) return lfPlayer.seek(0);
    if (S.plCur > 0) return lfPlayIndex(S.plCur - 1);
    return lfPlayer.seek(0);
  },
  async getCurrentState() {
    const a = LF_AUDIO.a;
    if (!a || !LF_AUDIO.id || !S.track) return null;
    const dur = isFinite(a.duration) && a.duration > 0 ? Math.round(a.duration * 1000) : S.dur;
    const pos = Math.round(a.currentTime * 1000);
    return {
      paused: a.paused, buffering: LF_AUDIO.buffering || a.seeking || (!a.paused && a.readyState < 3),
      position: pos, duration: dur,
      shuffle: S.shuffle, repeat_mode: S.repeat,
      track_window: { current_track: S.track },
    };
  },
};

/* ------------------------------------------------------------------ Local lyrics (.lrc / embedded) */
async function lfLyrics(t) {
  if (!t || svcOfRow(t) !== 'lf' || !window.desktop?.lf) return null;
  const r = await window.desktop.lf('lyrics', idOf(t.uri)).catch(() => null);
  if (!r?.text) return null;
  const synced = /\[\d+:\d+(?:\.\d+)?\]/.test(r.text);
  return synced
    ? { syncedLyrics: r.text, localSource: r.source === 'lrc' ? 'local .lrc' : 'embedded tags' }
    : { plainLyrics: r.text, localSource: r.source === 'lrc' ? 'local .lrc' : 'embedded tags' };
}

/* ------------------------------------------------------------------ Library UI (My music) */
/* How local song lists are ordered (All songs, Folders, an artist's songs, search results).
   Title is the default, as before; File name orders by the full path with natural numbers,
   so "02 - ..." comes before "10 - ..." and an album folder plays in its own order.
   An album's own page always keeps track-number order. The choice is remembered. */
const LF_SORTS = [['title', 'Title'], ['artist', 'Artist'], ['album', 'Album'], ['file', 'File name']];
const lfSortKey = () => LF_SORTS.some(([k]) => k === LS.get('lfSort')) ? LS.get('lfSort') : 'title';
const LF_ORDER = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true });   // (one for all: much faster with big libraries)
const lfCmp = (a, b) => LF_ORDER.compare(String(a || ''), String(b || ''));
function lfSortRows(rows) {
  // (by artist or album: each album's songs together, as on its own page)
  const key = lfSortKey(), at = new Map();
  if (key === 'artist' || key === 'album') { let n = 0; for (const g of lfAlbums(rows)) for (const t of g.tracks) at.set(t.id, n++); }
  const inAlbum = (a, b) => at.get(a.id) - at.get(b.id);
  const by = {
    title: (a, b) => lfCmp(a.title, b.title) || lfCmp(a.artist, b.artist) || lfCmp(a.path, b.path),
    artist: (a, b) => lfCmp(a.artist, b.artist) || inAlbum(a, b),
    album: inAlbum,
    file: (a, b) => lfCmp(a.path, b.path),
  };
  return rows.slice().sort(by[key]);
}
function lfSortMenu(e) {
  openMenu(e, LF_SORTS.map(([k, label]) => ({
    label: 'Sort by ' + label.toLowerCase(), check: lfSortKey() === k,
    fn: () => {
      LS.set('lfSort', k); lfTreeHead();
      const v = L.view;
      if (v?.kind === 'track' && v.node?.startsWith('lf:') && !v.node.startsWith('lf:album:')) {
        v.rows = lfSortRows(v.rows); L.sel.clear(); L.anchor = -1; renderView();   // (the selected rows hold other songs now)
      }
    },
  })));
}
function lfTreeHead() {
  $('#treehead').innerHTML =
    `<div class="th-top"><span class="th-title">Local player</span>` +
    `<button class="btn sm th-tog${isShown('eq') ? ' on' : ''}" id="tog-eq" title="Up Next (the play queue)"><i></i>UP</button>` +
    `<button class="btn sm th-plus" id="th-refresh" title="Rescan music folders">\u27F3</button></div>` +
    `<div class="chips"><button class="btn sm chip" id="th-open-folder" title="Open a music folder and show its songs here">Open folder</button>` +
    `<button class="btn sm chip" id="th-open-files" title="Open audio files">Open file(s)</button>` +
    `<button class="btn sm chip" id="th-sort" style="grid-column:1/-1" title="How local song lists are ordered">Sort: ${LF_SORTS.find(([k]) => k === lfSortKey())[1]} \u25BE</button></div>`;
  $('#th-sort').onclick = lfSortMenu;
  $('#tog-eq').onclick = () => showWin('eq', !isShown('eq'));
  $('#th-refresh').onclick = () => { showMsg('RESCANNING LOCAL MUSIC...', 1500); lfRefresh(true); };
  $('#th-open-folder').onclick = () => lfAddFolder();
  $('#th-open-files').onclick = () => lfOpenFiles();
}

function lfRenderTree() {
  const n = LF_STATE.tracks.length;
  const dlAdded = LF_STATE.dlFolder && LF_STATE.folders.some(f => f.toLowerCase() === LF_STATE.dlFolder.toLowerCase());
  const folderNodes = LF_STATE.folders.length
    ? LF_STATE.folders.map((f, i) => ['lf:dir:' + i, f.split(/[\\/]/).filter(Boolean).pop() || f, 0])
    : [['lf:add-folder', 'No folders yet — click Open folder', 0]];
  const nodes = [
    ...sxTreeNodes(),
    ['grp', 'My music' + (n ? ` (${n})` : '')],
    ['lf:all', 'All songs'],
    ['lf:albums', 'Albums'],
    ['lf:artists', 'Artists'],
    ['grp', 'Folders' + (LF_STATE.folders.length ? ` (${LF_STATE.folders.length})` : '')],
    ...folderNodes,
    ...(!dlAdded ? [['grp', 'Shortcuts'], ['lf:add-dl', '+ Add Soranix downloads']] : []),
  ];
  $('#tree').innerHTML = nodes.map(([id, label, lvl]) => id === 'grp'
    ? `<div class="node grp">${esc(label)}</div>`
    : `<div class="node${LF_STATE.node === id ? ' sel' : ''}" data-id="${esc(id)}" style="--lvl:${lvl || 0}" title="${esc(label)}">${esc(label)}</div>`).join('');
}

// a song is in a folder when its path starts with the folder and then a separator
// (so C:\Music doesn't also take the songs in C:\Music2)
function lfInDir(t, dir) {
  const p = String(t.path || '').toLowerCase(), d = String(dir || '').toLowerCase().replace(/[\\/]+$/, '');
  return p.startsWith(d) && (p[d.length] === '\\' || p[d.length] === '/');
}

/* Albums from tags as people really have them (lfAlbums: songs in, albums out; nothing else used):
   - no album tag: the folder's one tagged album, when most of its songs have it, else the folder's name
   - "Album (Disc 2)", or a folder "CD2" inside the album's: one album, in disc order
   - the same name twice ("Greatest Hits"): told apart by album artist. Without one by the songs'
     artist, when a folder's songs all have the same one, else by folder */
const LF_DISC_DIR = /^(?:cd|dis[ck])\s*[-_.]?\s*(\d{1,2})(?!\d)/i;
const LF_DISC_NAME = /\s*(?:[([]\s*(?:cd|dis[ck])\s*(\d{1,2})\s*[)\]]|[-,:]\s*(?:cd|dis[ck])\s*(\d{1,2}))\s*$/i;
const lfKey = s => String(s || '').toLowerCase().replace(/\s+/g, ' ').trim();
// "Queen feat. David Bowie", "Queen, David Bowie" -> "queen"
const lfMainArtist = s => lfKey(String(s || '').split(/\s*[,;]\s*|\s+(?:feat|ft|featuring)\b/i)[0]);
const lfTrackCmp = (a, b) => (a.discNo || a.disc || 1) - (b.discNo || b.disc || 1) || (a.track || 9999) - (b.track || 9999) || lfCmp(a.path, b.path) || lfCmp(a.title, b.title);

function lfAlbums(tracks) {
  const dirs = new Map();
  for (const t of tracks) {
    const parts = String(t.dir || '').split(/[\\/]/).filter(Boolean), cd = parts.length > 1 && LF_DISC_DIR.exec(parts[parts.length - 1]);
    if (cd) parts.pop();
    const dir = parts.join('/').toLowerCase(), tag = String(t.album || '').trim(), m = LF_DISC_NAME.exec(tag);
    const name = m && m.index > 0 ? tag.slice(0, m.index) : tag;
    if (!dirs.has(dir)) dirs.set(dir, { dir, folder: parts.length && !/^[a-z]:$/i.test(parts[parts.length - 1]) ? parts[parts.length - 1] : '', songs: [] });
    dirs.get(dir).songs.push({ t, name, disc: t.disc || (m && m.index > 0 ? +(m[1] || m[2]) : 0) || (cd ? +cd[1] : 0) });
  }
  const albums = new Map();
  for (const { dir, folder, songs } of dirs.values()) {
    const tagged = songs.filter(s => s.name), one = new Set(tagged.map(s => lfKey(s.name))).size === 1 && tagged.length * 2 > songs.length;
    const here = new Map();   // this folder's albums
    for (const s of songs) {
      const name = s.name || (one ? tagged[0].name : folder), k = lfKey(name);
      if (!here.has(k)) here.set(k, { name, songs: [] });
      here.get(k).songs.push(s);
    }
    for (const [k, a] of here) {
      const various = s => (s.t.comp && !s.t.albumArtist ? 'Various Artists' : s.t.albumArtist);
      const owners = new Map(a.songs.filter(various).map(s => [lfMainArtist(various(s)), various(s)]));
      const artists = new Map(a.songs.filter(s => s.t.artist).map(s => [lfMainArtist(s.t.artist), s.t.artist]));
      for (const s of a.songs) {
        // (a song without an album artist goes with the folder's only one)
        const by = various(s) || (owners.size === 1 ? [...owners.values()][0] : '');
        const who = by ? lfMainArtist(by) : artists.size === 1 ? [...artists.keys()][0] : '';
        const id = k ? k + '|' + (who || dir) : '';   // ('': no name at all)
        let g = albums.get(id);
        if (!g) albums.set(id, g = { id, name: a.name, by: '', tracks: [] });
        if (by && !g.by) g.by = by;
        g.tracks.push(s.disc === (s.t.disc || 0) ? s.t : { ...s.t, discNo: s.disc });
      }
    }
  }
  return [...albums.values()].map(g => {
    const who = new Map(); for (const t of g.tracks) if (t.artist) who.set(lfMainArtist(t.artist), who.get(lfMainArtist(t.artist)) || t.artist);
    return { ...g, by: g.by || (who.size > 1 ? 'Various Artists' : [...who.values()][0] || ''), tracks: g.tracks.sort(lfTrackCmp) };
  }).sort((a, b) => lfCmp(a.name, b.name) || lfCmp(a.by, b.by));
}

function lfAlbumCards() {
  return lfAlbums(LF_STATE.tracks).map(g => ({
    type: 'lf-album', id: g.id, name: g.name || 'Unknown Album', img: g.tracks.find(t => t.img)?.img || '', tracks: g.tracks,
    sub: [g.by, `${g.tracks.length} songs`].filter(Boolean).join(' • '),
  }));
}

function lfArtistRows() {
  const map = new Map();
  for (const t of LF_STATE.tracks) {
    const name = t.artist || 'Unknown Artist', key = name.toLowerCase();
    let g = map.get(key);
    if (!g) { g = { type: 'lf-artist', id: key, name, img: t.img || '', tracks: [] }; map.set(key, g); }
    g.tracks.push(t);
    if (!g.img && t.img) g.img = t.img;
  }
  return [...map.values()].sort((a, b) => a.name.localeCompare(b.name)).map(g => ({ ...g, sub: `${g.tracks.length} songs` }));
}

// one album's songs, in disc and track order
function lfAlbumView(c) {
  return {
    node: 'lf:album:' + c.id, kind: 'track', title: c.name, sub: c.sub,
    rows: c.tracks.slice(),
  };
}
// right-click a local song > Go to album: the album it is on, from My music's Albums
function lfFindAlbum(t) {
  const id = String(t?.id || idOf(t?.uri));
  return lfAlbumCards().find(c => c.tracks.some(x => x.id === id)) || null;
}
function lfGoAlbum(t) {
  const c = lfFindAlbum(t); if (!c) return;
  showWin('lib', true);
  LF_STATE.node = 'lf:albums';
  setView(lfAlbumView(c));
}

function lfOpenNode(id, push = true) {
  if (id === 'lf:add-folder') return lfAddFolder();
  if (id === 'lf:open-files') return lfOpenFiles();
  if (id === 'lf:add-dl') return lfAddDownloads();
  LF_STATE.node = id;
  if (locOn()) lfRenderTree();

  if (id === 'lf:all') {
    return setView({
      node: id, kind: 'track', title: 'All songs',
      sub: `${LF_STATE.tracks.length} local songs`,
      rows: lfSortRows(LF_STATE.tracks),
      empty: 'No local music yet. Click "+ Add folder..." or "+ Open file(s)...", or drop audio files onto Soranix.',
    }, push);
  }
  if (id === 'lf:albums') {
    const cards = lfAlbumCards();
    return setView({
      node: id, kind: 'cards', title: 'Albums', sub: `${cards.length} albums`,
      rows: cards, empty: 'No local albums yet.',
      onCard: c => setView(lfAlbumView(c)),
    }, push);
  }
  if (id === 'lf:artists') {
    const cards = lfArtistRows();
    return setView({
      node: id, kind: 'cards', title: 'Artists', sub: `${cards.length} artists`,
      rows: cards, empty: 'No local artists yet.',
      onCard: c => setView({ node: 'lf:artist:' + c.id, kind: 'track', title: c.name, sub: c.sub, rows: lfSortRows(c.tracks) }),
    }, push);
  }
  if (id === 'lf:folders') {
    const cards = LF_STATE.folders.map((dir, i) => {
      const cnt = LF_STATE.tracks.filter(t => lfInDir(t, dir)).length;
      return { type: 'lf-folder', id: String(i), dir, name: dir.split(/[\\/]/).filter(Boolean).pop() || dir, sub: `${cnt} songs · ${dir}` };
    });
    return setView({
      node: id, kind: 'cards', title: 'Music folders', sub: `${cards.length} folders`,
      rows: cards, empty: 'No music folders added yet. Click "+ Add folder..." in the sidebar.',
      onCard: c => lfOpenNode('lf:dir:' + c.id),
    }, push);
  }
  if (id.startsWith('lf:dir:')) {
    const dir = LF_STATE.folders[+id.slice(7)];
    if (!dir) return lfOpenNode('lf:all', push);
    const rows = lfSortRows(LF_STATE.tracks.filter(t => lfInDir(t, dir)));
    return setView({
      node: id, kind: 'track', title: dir.split(/[\\/]/).filter(Boolean).pop() || dir,
      sub: `${rows.length} songs · ${dir}`, rows, empty: 'No audio files found in this folder.',
    }, push);
  }
}

function lfSearch(q) {
  const cmd = SEARCHCMD.parse(q), term = cmd.rest.toLowerCase();   // (artist:"Name", year:1994...: search-commands.js)
  if (!term && !cmd.any) return lfOpenNode(LF_STATE.node || 'lf:all', false);
  const kept = SEARCHCMD.keep(LF_STATE.tracks, cmd);
  const rows = lfSortRows(kept.rows.filter(t =>
    t.title.toLowerCase().includes(term) || t.artist.toLowerCase().includes(term) ||
    t.album.toLowerCase().includes(term) || t.path.toLowerCase().includes(term)));
  setView({ node: 'lf:search', kind: 'track', title: `Local search: ${q}`, sub: kept.unused.length ? SEARCHCMD.NOTE : `${rows.length} matching songs`, rows, empty: `No local songs match "${q}".` }, true);
}

async function lfAddFolder() {
  if (!window.desktop?.lf) return;
  const res = await window.desktop.lf('pick-folder').catch(() => null);
  if (!res) return;
  lfApplyList(res);
  showMsg(`LOCAL LIBRARY: ${LF_STATE.tracks.length} SONGS`, 2000);
  if (locOn()) {
    showWin('lib', true);
    lfRenderTree();
    const last = res.picked?.[res.picked.length - 1];
    const idx = last ? LF_STATE.folders.findIndex(f => f.toLowerCase() === last.toLowerCase()) : -1;
    lfOpenNode(idx >= 0 ? 'lf:dir:' + idx : 'lf:all', true);
  }
}

async function lfAddDownloads() {
  if (!window.desktop?.lf) return;
  const res = await window.desktop.lf('add-dl-folder').catch(() => null);
  if (!res) return;
  lfApplyList(res);
  showMsg('ADDED SORANIX DOWNLOADS FOLDER', 2000);
  if (locOn()) { lfRenderTree(); lfOpenNode('lf:all', false); }
}

async function lfOpenFiles(addToPlaylistOnly = false) {
  if (!window.desktop?.lf) return;
  const res = await window.desktop.lf('pick-files').catch(() => null);
  if (!res?.added?.length) return;
  lfApplyList(res);
  const added = res.added.map(lfToRow);
  if (locOn()) { lfRenderTree(); lfOpenNode('lf:all', false); }
  if (addToPlaylistOnly) {
    S.pl.push(...added); savePL(); renderPL();
    showMsg(`ADDED ${added.length} LOCAL SONG${added.length === 1 ? '' : 'S'} TO PLAYLIST`, 2000);
    return;
  }
  if (locOn()) return playList(added, 0);
  // In another mode: add to Soranix playlist window (mixed playlists!)
  S.pl.push(...added); savePL(); renderPL(); showWin('pl', true);
  showMsg(`ADDED ${added.length} LOCAL SONG${added.length === 1 ? '' : 'S'} (SWITCH TO LOCAL TO PLAY)`, 2800);
}

async function lfRemoveFolder(dir) {
  if (!dir || !window.desktop?.lf) return;
  if (!await winConfirm(`Remove "${dir}" from My music?\n(Your files on disk are never deleted.)`, { title: 'REMOVE FOLDER', ok: 'Remove' })) return;
  const res = await window.desktop.lf('remove-folder', dir).catch(() => null);
  if (res) { lfApplyList(res); if (locOn()) { lfRenderTree(); lfOpenNode('lf:folders', false); } }
}

async function lfSongInfo(t) {
  const meta = LF_STATE.byId.get(String(t.id || idOf(t.uri))) || t;
  const lines = [
    meta.title || t.name,
    meta.artist || (t.artists || []).map(a => a.name).join(', ') || 'Unknown artist',
    '',
    meta.album ? 'Album:      ' + meta.album : null,
    meta.albumArtist && meta.albumArtist !== meta.artist ? 'Album by:   ' + meta.albumArtist : null,
    meta.year ? 'Year:       ' + meta.year : null,
    meta.track ? 'Track:      ' + meta.track + (meta.disc ? ` (disc ${meta.disc})` : '') : null,
    'Format:     ' + (meta.fmt || '?') + (meta.kbps ? ` · ${meta.kbps} kbps` : '') + (meta.khz ? ` · ${meta.khz} kHz` : ''),
    'Length:     ' + fmt(meta.dur || S.dur),
    meta.path ? 'File:       ' + meta.path : null,
  ].filter(Boolean);
  const cover = meta.imgLarge || meta.img || '';
  const open = await winDialog({ message: lines.join('\n'), title: 'SONG INFO', ok: 'Show in folder', cancel: 'Close', cover, wide: true });
  if (open && window.desktop?.lf) window.desktop.lf('show-in-folder', meta.id);
}

async function lfStart() {
  YT.on = true; YT.svc = 'lf'; YT.ready = true; YT.signedIn = true;
  QU.items = LS.get(W().queue, []);
  redTheme();
  renderStatus();
  $('.lyr-src').textContent = 'lyrics: local / lrclib';
  $('#login').style.display = 'none'; $('#libmain').style.display = '';
  $('#acct').classList.add('on'); $('#acct').title = 'Local player (your PC)';
  $('#b-eject').title = 'Open folder (L)';
  S.player = lfPlayer; S.deviceId = 'local'; S.activated = true;
  lfTreeHead(); lfRenderTree();
  await lfRefresh(false);
  switchDone('Local player');
  mixResume();
}

/* ------------------------------------------------------------------ Drag & drop audio files/folders */
function setupLocalMusic() {
  if (S._wantLf && !locOn()) lfStart();
  window.desktop?.onLf?.(ev => {
    if (ev?.type === 'changed') {
      lfApplyList(ev);
      if (locOn()) { lfRenderTree(); if (LF_STATE.node?.startsWith('lf:')) lfOpenNode(LF_STATE.node, false); }
    }
  });
  // Right-click a folder in the My music sidebar -> Remove folder
  $('#tree')?.addEventListener('contextmenu', e => {
    if (!locOn()) return;
    const node = e.target.closest('.node[data-id^="lf:dir:"]');
    if (!node) return;
    const dir = LF_STATE.folders[+node.dataset.id.slice(7)];
    if (!dir) return;
    e.preventDefault();
    openMenu(e, [
      ['Open folder in library', () => lfOpenNode(node.dataset.id)],
      ['Remove folder from My music', () => lfRemoveFolder(dir)],
    ]);
  });
  // Drop audio files or folders onto Soranix
  addEventListener('dragover', e => {
    if (e.dataTransfer?.types?.includes('Files')) e.preventDefault();
  }, true);
  addEventListener('drop', async e => {
    const files = [...(e.dataTransfer?.files || [])];
    if (!files.length || !window.desktop?.lf || !window.desktop?.filePath) return;
    // Ignore .wsz skins and .json/.milk presets (handled by their own drop listeners)
    if (files.every(f => /\.(wsz|zip|json|milk|csv|tsv|txt|lrc)$/i.test(f.name))) return;
    const paths = files.map(f => window.desktop.filePath(f)).filter(Boolean);
    if (!paths.length) return;
    e.preventDefault(); e.stopPropagation();
    const res = await window.desktop.lf('add-paths', paths).catch(() => null);
    if (!res?.added?.length) return;
    lfApplyList(res);
    const added = res.added.map(lfToRow);
    const ontoPl = !!e.target.closest?.('#w-pl');
    if (locOn()) { lfRenderTree(); lfOpenNode('lf:all', false); }
    if (ontoPl || !locOn()) {
      S.pl.push(...added); savePL(); renderPL();
      showMsg(`ADDED ${added.length} LOCAL SONG${added.length === 1 ? '' : 'S'} TO PLAYLIST`, 2200);
    } else {
      playList(added, 0);
    }
  }, true);
}

setupLocalMusic();
