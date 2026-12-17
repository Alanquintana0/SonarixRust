/* Soranix: Import playlist and Download songs. Loaded after app.js (uses its helpers).

   Import playlist (My lists > Import...): a playlist file (CSV from TuneMyMusic, Exportify and the
   like) is read here, and each song is looked up on YouTube Music (its "Songs" search, through the
   hidden YouTube Music window; no Spotify requests at all). Every result is scored by title,
   artist, length and version (live, remix, slowed...), and you can pick another result or skip a
   song before saving. The songs become one of your own mixed playlists (My lists), and / or are
   downloaded.

   Download songs (right-click songs or a playlist > Download..., My lists > Download...): the songs
   are saved as audio files (M4A or MP3, tagged, with their cover) by downloads.js. Songs from
   Spotify or SoundCloud are looked up on YouTube Music first, the same way as an import.
   Lookups are kept for 30 days, so a list is only looked up once. */
const IDL = { tools: null, onDl: new Set() };
if (window.desktop?.onDl) window.desktop.onDl(m => IDL.onDl.forEach(f => { try { f(m); } catch {} }));

/* ------------------------------------------------------------------ reading a playlist file */
function idlCsvRows(text) {
  text = String(text).replace(/^﻿/, '');
  const first = text.split(/\r?\n/, 1)[0] || '';
  const count = ch => first.split(ch).length - 1;
  const delim = count(';') > count(',') ? ';' : count('\t') > count(',') ? '\t' : ',';
  const rows = []; let row = [], f = '', q = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (q) { if (c === '"') { if (text[i + 1] === '"') { f += '"'; i++; } else q = false; } else f += c; continue; }
    if (c === '"' && !f.trim()) { f = ''; q = true; }
    else if (c === delim) { row.push(f); f = ''; }
    else if (c === '\n') { row.push(f); rows.push(row); row = []; f = ''; }
    else if (c !== '\r') f += c;
  }
  if (f || row.length) { row.push(f); rows.push(row); }
  return rows.filter(r => r.some(x => x.trim()));
}
// the columns, found by their names (any order; the names TuneMyMusic, Exportify, Soundiiz and
// most other exports use)
const IDL_COLS = {
  title: ['track name', 'title', 'song', 'song name', 'track title', 'name', 'track'],
  artist: ['artist name', 'artist names', 'artist name s', 'artist', 'artists', 'artist s', 'creator'],
  album: ['album', 'album name', 'album title', 'release'],
  durMs: ['duration ms', 'track duration ms', 'duration in ms'],
  dur: ['duration', 'length', 'time', 'track duration'],
  playlist: ['playlist name', 'playlist'],
};
function idlParseFile(text, fileName) {
  const rows = idlCsvRows(text);
  if (rows.length < 2) throw new Error('the file has no songs in it');
  const norm = s => String(s).toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
  const head = rows[0].map(norm);
  const col = k => { for (const n of IDL_COLS[k]) { const i = head.indexOf(n); if (i >= 0) return i; } return -1; };
  const c = Object.fromEntries(Object.keys(IDL_COLS).map(k => [k, col(k)]));
  if (c.title < 0) throw new Error('no song title column was found (looked for "Track name", "Title", "Song" or "Name")');
  const asMs = v => {
    v = String(v || '').trim(); if (!v) return 0;
    const m = v.match(/^(?:(\d+):)?(\d{1,2}):(\d{2})(?:\.\d+)?$/); if (m) return ((+m[1] || 0) * 3600 + +m[2] * 60 + +m[3]) * 1000;
    const n = parseFloat(v); return !isFinite(n) || n <= 0 ? 0 : n > 20000 ? Math.round(n) : Math.round(n * 1000);   // (big: already ms)
  };
  const def = String(fileName || 'Imported playlist').replace(/\.[^.]+$/, '');
  const songs = [];
  for (const r of rows.slice(1, 5001)) {
    const title = (r[c.title] || '').trim(); if (!title) continue;
    songs.push({
      title, artist: c.artist >= 0 ? (r[c.artist] || '').trim() : '', album: c.album >= 0 ? (r[c.album] || '').trim() : '',
      dur: c.durMs >= 0 ? Math.round(+r[c.durMs] || 0) : c.dur >= 0 ? asMs(r[c.dur]) : 0,
      playlist: (c.playlist >= 0 && (r[c.playlist] || '').trim()) || def,
    });
  }
  if (!songs.length) throw new Error('no songs were found in the file');
  return songs;
}

/* ------------------------------------------------------------------ finding a song on YouTube Music */
const idlNorm = s => String(s || '').normalize('NFKC').toLowerCase();
const idlToks = s => new Set(idlNorm(s).match(/[\p{L}\p{N}]+/gu) || []);
const idlShare = (a, b) => { if (!a.size) return 0; let n = 0; for (const x of a) if (b.has(x)) n++; return n / a.size; };
// versions that make a different recording: wanted only when the song asked for one
const IDL_VERS = { live: /\blive\b/, acoustic: /\bacoustic\b/, remix: /\bremix(ed)?\b|\bmix\)/, instrumental: /\binstrumental\b/, karaoke: /\bkaraoke\b/,
  speed: /\bslowed\b|\bsp(ee|e)d up\b|\bnightcore\b|\breverb\b|\b8d\b/, cover: /\bcover\b|\btribute\b/, extended: /\bextended\b/, demo: /\bdemo\b/ };
const idlVers = s => { const t = idlNorm(s); return new Set(Object.keys(IDL_VERS).filter(k => IDL_VERS[k].test(t))); };
// the title without the parts that don't change the recording ("feat. X", "Remastered 2011", "Radio Edit")
const idlCleanTitle = t => String(t || '').replace(/\s*[\(\[](feat|ft|with)\.?\s[^\)\]]*[\)\]]/gi, '')
  .replace(/\s+-\s+(\d{4}\s+)?(remaster(ed)?|radio edit|single version|mono|stereo)\b.*$/i, '').replace(/\s*[\(\[](\d{4}\s+)?remaster(ed)?[^\)\]]*[\)\]]/gi, '').trim();
const idlFirstArtist = a => String(a || '').split(/\s*(?:,|;|&| x | feat\.? | ft\.? )\s*/i)[0].trim();
function idlScore(want, c) {
  const wt = idlToks(idlCleanTitle(want.title)), ct = idlToks(c.title);
  const title = Math.max(idlShare(wt, ct), idlShare(ct, wt) * 0.9);
  // the artist: the result's own artists first; its title counts less ("Artist - Song" videos a
  // little less, "Song (Artist)" covers much less)
  const own = idlToks((c.artists || []).join(' ')), wa1 = idlToks(idlFirstArtist(want.artist)), wa = idlToks(want.artist);
  const artOwn = Math.max(idlShare(wa1, own), idlShare(wa, own)), inTitle = Math.max(idlShare(wa1, ct), idlShare(wa, ct));
  const artist = want.artist ? Math.max(artOwn, inTitle * (/\s[-–—]\s/.test(c.title) ? 0.9 : 0.4)) : 0.6;
  let d = 0.6;
  if (want.dur && c.dur) { const s = Math.abs(want.dur - c.dur) / 1000; d = s <= 3 ? 1 : s <= 8 ? 0.85 : s <= 15 ? 0.6 : s <= 30 ? 0.3 : 0; }
  let sc = title * 0.4 + artist * 0.3 + d * 0.3;
  const wv = idlVers(want.title + ' ' + (want.album || '')), cv = idlVers(c.title + ' ' + (c.album || ''));
  for (const v of cv) if (!wv.has(v)) sc -= 0.35;
  for (const v of wv) if (!cv.has(v)) sc -= 0.2;
  if (!c.type || /ATV/.test(c.type)) {
    sc += 0.05;   // the song's own audio track, not a video
    // a song credited to someone else entirely: a cover
    if (want.artist && own.size && !artOwn) sc -= 0.3;
  } else if (/UGC/.test(c.type) && !artOwn) sc -= 0.1;   // someone else's upload (lyric videos and the like)
  return Math.max(0, Math.min(1, sc));
}
const IDL_SURE = 0.6;
const idlKey = w => 'imp:' + idlNorm(`${w.title}|${w.artist}|${Math.round((w.dur || 0) / 1000)}`);
async function idlSearch(q, filter) {
  const r = await window.desktop.ytm('findPage', [q, filter]);
  return (r?.items || []).filter(x => x.kind === 'track' && x.videoId);
}
// want: { title, artist, album, dur }. Resolves { best, score, cands } (best: null when nothing is close)
async function idlFind(want) {
  const key = idlKey(want);
  const c = await DB.get(key);
  if (c && Date.now() - c.at < 30 * 864e5) return c.v;
  const q = `${idlCleanTitle(want.title)} ${idlFirstArtist(want.artist)}`.trim();
  const rank = list => list.map(x => ({ x, s: idlScore(want, x) })).sort((a, b) => b.s - a.s);
  let ranked = rank(await idlSearch(q, 'songs'));
  // nothing sure among the songs: the videos too (many songs are only there)
  if (!ranked[0] || ranked[0].s < IDL_SURE) {
    const seen = new Set(ranked.map(r => r.x.videoId));
    ranked = rank([...ranked.map(r => r.x), ...(await idlSearch(q, 'videos').catch(() => [])).filter(x => !seen.has(x.videoId))]);
  }
  const pick = x => ({ videoId: x.videoId, title: x.title, artists: x.artists || [], album: x.album || '', dur: x.dur || 0, type: x.type || '', img: x.img || '', imgLarge: x.imgLarge || '' });
  const v = { best: ranked[0] && ranked[0].s >= IDL_SURE ? pick(ranked[0].x) : null, score: ranked[0]?.s || 0,
    cands: ranked.slice(0, 8).map(r => ({ ...pick(r.x), score: r.s })) };
  DB.set(key, { at: Date.now(), v });
  return v;
}
// a found song as a Soranix row (YouTube Music), for My lists and the playlist window
const idlRow = m => ({ type: 'track', uri: 'ytm:' + m.videoId, id: m.videoId, url: '', name: m.title, artist: (m.artists || []).join(', '),
  artists: (m.artists || []).map(n => ({ id: '', name: n })), album: m.album || '', dur: m.dur || 0, img: m.img || '', imgLarge: m.imgLarge || '', mvt: m.type || '' });

/* ------------------------------------------------------------------ a window for these */
function idlWindow(cls, title, html) {
  closeMenus();
  const back = document.createElement('div');
  back.className = 'dlg-back';
  const d = (isShown('main') && displayOf(winEl('main'))) || primaryDisplay();
  Object.assign(back.style, { inset: 'auto', left: d.x + 'px', top: d.y + 'px', width: d.w + 'px', height: d.h + 'px' });
  back.innerHTML = `<div class="win dlg wide active idl-dlg ${cls}" role="dialog" aria-label="${esc(title)}">` +
    `<div class="title"><span class="ridge"></span><span class="tname">${esc(title.toUpperCase())}</span><span class="ridge"></span><span class="tbtn" data-x title="Close">&times;</span></div>` +
    `<div class="dlg-body">${html}</div></div>`;
  $('#desktop').appendChild(back);
  const active = floatDlg(back);
  const w = { back, active, onClose: null, close() { back.remove(); removeEventListener('keydown', keys, true); w.onClose?.(); } };
  const keys = e => { if (!active()) return; e.stopPropagation(); if (e.key === 'Escape') { e.preventDefault(); w.close(); } };
  addEventListener('keydown', keys, true);
  $('[data-x]', back).onclick = () => w.close();
  return w;
}
const idlAlbum = t => (typeof t.album === 'object' ? t.album?.name : t.album) || '';
const idlArtist = t => t.artist || (t.artists || []).map(a => a.name || a).join(', ');
const idlCover = t => t.imgLarge || (typeof t.album === 'object' ? t.album?.images?.[0]?.url : '') || t.img || '';

/* ------------------------------------------------------------------ Import playlist */
function importPlaylist() {
  if (!window.desktop?.ytm) return showMsg('IMPORTING NEEDS THE DESKTOP APP', 2000);
  if ($('.dlg-back .idl-imp')) return;
  const w = idlWindow('idl-imp', 'Import playlist',
    `<div class="dlg-note">A playlist file (CSV) from TuneMyMusic, Exportify, Soundiiz and the like. Each song is looked up on YouTube Music: green is a sure match, yellow a likely one to check, red not found. Click a song to pick another result or skip it.</div>` +
    `<div class="idl-tools"><button class="btn" data-file>Open playlist file...</button><select class="idl-pick" hidden></select><span class="idl-count"></span>` +
    `<input type="file" data-pick accept=".csv,.tsv,.txt,text/csv" hidden></div>` +
    `<div class="idl-list"><div class="idl-empty">Open a playlist file, or drop one here.</div></div>` +
    `<div class="dlg-note idl-msg"></div>` +
    `<div class="dlg-btns"><button class="btn yellow" data-find disabled>Find on YouTube Music</button><button class="btn" data-save disabled>Save as my list</button>` +
    `<button class="btn" data-dl disabled>Download...</button><button class="btn" data-c>Close</button></div>`);
  const { back } = w;
  const list = $('.idl-list', back), msg = $('.idl-msg', back), sel = $('.idl-pick', back), count = $('.idl-count', back);
  const findBtn = $('[data-find]', back), saveBtn = $('[data-save]', back), dlBtn = $('[data-dl]', back);
  let all = [], rows = [], running = false, stop = false;
  const say = (t, bad) => { msg.textContent = t; msg.classList.toggle('bad', !!bad); };
  const label = r => `${r.artist ? r.artist + ' - ' : ''}${r.title}`;
  const rowHtml = (r, i) => {
    const m = r.skip ? null : r.m;
    const st = r.skip ? 'skip' : r.err ? 'bad' : !r.done ? 'wait' : !m ? 'bad' : r.score >= 0.8 || r.picked ? 'ok' : 'maybe';
    const right = r.skip ? 'skipped' : r.err ? 'error' : !r.done ? (r.busy ? 'looking...' : '') : !m ? 'not found'
      : `${esc((m.artists || []).join(', '))} - ${esc(m.title)} <i>${fmt(m.dur)}</i>${r.picked ? '' : ` <b>${Math.round(r.score * 100)}%</b>`}`;
    return `<div class="idl-row ${st}" data-i="${i}" title="${esc(label(r))}"><span class="n">${i + 1}.</span><span class="a">${esc(label(r))}${r.dur ? ` <i>${fmt(r.dur)}</i>` : ''}</span><span class="b">${right}</span></div>`;
  };
  const render = () => {
    list.innerHTML = rows.length ? rows.map(rowHtml).join('') : '<div class="idl-empty">Open a playlist file, or drop one here.</div>';
    const found = rows.filter(r => r.m && !r.skip).length, done = rows.filter(r => r.done || r.skip).length;
    count.textContent = rows.length ? `${songs(rows.length)}, ${found} found${done < rows.length ? `, ${rows.length - done} to look up` : ''}` : '';
    findBtn.disabled = !rows.length; findBtn.textContent = running ? 'Stop' : done < rows.length ? 'Find on YouTube Music' : 'Look up again';
    saveBtn.disabled = dlBtn.disabled = running || !found;
  };
  const renderRow = i => { const el = $(`.idl-row[data-i="${i}"]`, list); if (el) el.outerHTML = rowHtml(rows[i], i); };
  const choose = name => {
    rows = all.filter(s => s.playlist === name).map(s => ({ ...s, m: null, score: 0, cands: [], done: false }));
    render(); say('');
    findAll();
  };
  const load = async f => {
    if (f.size > 20 * 1048576) return say('That file is too big for a playlist.', true);
    try {
      all = idlParseFile(await f.text(), f.name);
      const names = [...new Set(all.map(s => s.playlist))];
      sel.hidden = names.length < 2;
      sel.innerHTML = names.map(n => `<option>${esc(n)}</option>`).join('');
      sel.onchange = () => { stop = true; setTimeout(() => choose(sel.value), 0); };
      choose(names[0]);
    } catch (e) { say('Could not read the file: ' + e.message, true); }
  };
  async function findAll(again) {
    if (running) return;
    running = true; stop = false; render();
    const mine = rows;
    let next = 0;
    const one = async () => {
      while (!stop && rows === mine && next < rows.length) {
        const i = next++, r = rows[i];
        if (r.skip || (r.done && !again) || r.picked) continue;
        r.busy = true; renderRow(i);
        try { const v = await idlFind(r); Object.assign(r, { m: v.best, score: v.score, cands: v.cands, done: true, err: '' }); }
        catch (e) { r.err = e.message; r.done = false; }
        r.busy = false; if (rows === mine) { renderRow(i); render(); }
        if (r.err && /still loading|answered 4\d\d/i.test(r.err)) await new Promise(res => setTimeout(res, 3000));
      }
    };
    say('Looking up the songs on YouTube Music (YouTube Music mode not needed)...');
    await Promise.all([one(), one()]);   // two at a time
    running = false;
    if (rows === mine) { const bad = rows.filter(r => r.err).length; say(bad ? `${bad} could not be looked up (press the button to try again).` : ''); }
    render();
  }
  list.onclick = e => {
    const el = e.target.closest('.idl-row'); if (!el || running) return;
    const r = rows[+el.dataset.i];
    openMenu(e, [
      ...(r.cands || []).map(c => ({ label: `${r.m?.videoId === c.videoId && !r.skip ? '✓ ' : ''}${(c.artists || []).join(', ')} - ${c.title} (${fmt(c.dur)}) ${Math.round(c.score * 100)}%`,
        fn: () => { Object.assign(r, { m: c, score: c.score, picked: true, skip: false, done: true }); renderRow(+el.dataset.i); render(); } })),
      ...(r.cands?.length ? ['-'] : []),
      r.skip ? { label: 'Use this song again', fn: () => { r.skip = false; renderRow(+el.dataset.i); render(); } }
        : { label: 'Skip this song', fn: () => { r.skip = true; renderRow(+el.dataset.i); render(); } },
    ]);
  };
  const picked = () => rows.filter(r => r.m && !r.skip);
  findBtn.onclick = () => { if (running) { stop = true; return; } findAll(rows.every(r => r.done || r.skip)); };
  saveBtn.onclick = async () => {
    const l = await mixNew(picked().map(r => idlRow(r.m)), sel.value || rows[0]?.playlist || 'Imported playlist');
    if (l) { MXV.sel = l.id; MXV.song = -1; toggleMyLists(true); }
  };
  // downloads keep the file's own song names and album (the YouTube Music result's when it has none)
  dlBtn.onclick = () => downloadSongs(picked().map(r => ({ ...idlRow(r.m), name: r.title || r.m.title, artist: r.artist || (r.m.artists || []).join(', '),
    album: r.album || r.m.album || '', idlId: r.m.videoId })), sel.value || rows[0]?.playlist || '');
  $('[data-file]', back).onclick = () => $('[data-pick]', back).click();
  $('[data-pick]', back).onchange = e => { const f = e.target.files?.[0]; e.target.value = ''; if (f) load(f); };
  back.addEventListener('dragover', e => { if ([...(e.dataTransfer?.types || [])].includes('Files')) { e.preventDefault(); e.stopPropagation(); } });
  back.addEventListener('drop', e => {
    const f = [...(e.dataTransfer?.files || [])].find(f => /\.(csv|tsv|txt)$/i.test(f.name)); if (!f) return;
    e.preventDefault(); e.stopPropagation(); load(f);
  });
  $('[data-c]', back).onclick = () => w.close();
  w.onClose = () => { stop = true; };
}

/* ------------------------------------------------------------------ covers for downloads
   Download asks which cover goes into the files (remembered):
   - "spotify": the album cover from Spotify. Spotify songs have it already; other songs are
     looked up with Spotify's web player search (the hidden Spotify web session: not the Web API,
     so no app requests used), one search per song, kept for 30 days. Not found, or no Spotify
     sign-in: YouTube Music's own album picture.
   - "youtube": the video's thumbnail (the middle square of it). */
// a video's title as a song: "Artist - Song (Official Video)" -> Song, by Artist
function idlSongOf(title, artist) {
  let t = String(title || '').split(/\s+[|•]\s+/)[0]
    .replace(/\s*[\(\[](official|music video|lyric|lyrics|audio|video|visualizer|hd|hq|4k|mv|m\/v)[^\)\]]*[\)\]]/gi, '')
    .replace(/\s*-?\s*(official (music )?video|lyrics?|audio)\s*$/i, '').trim();
  const m = t.match(/^(.+?)\s+[-–—]\s+(.+)$/);
  if (m && (!artist || idlShare(idlToks(m[1]), idlToks(artist)) > 0.5 || idlShare(idlToks(artist), idlToks(m[1])) > 0.5)) return { title: m[2].trim(), artist: m[1].trim() };
  return { title: t, artist: String(artist || '') };
}
// the album cover's address on Spotify, '' when not found, null when Spotify couldn't be asked
async function idlSpotifyCover(t, title, artist, dur) {
  if (svcOfRow(t) === 'sp') return idlCover(t) || '';
  const want = { ...idlSongOf(title, artist), dur };
  const key = 'spc:' + idlNorm(`${want.title}|${want.artist}`);
  const c = await DB.get(key);
  if (c && Date.now() - c.at < 30 * 864e5) return c.v;
  if (!window.desktop?.spw || !SPW.on || !(await spwReady().catch(() => false))) return null;
  let v = '';
  try {
    const s = (await spq('searchDesktop', { searchTerm: `${idlCleanTitle(want.title)} ${idlFirstArtist(want.artist)}`.trim(), offset: 0, limit: 5, numberOfTopResults: 5,
      includeAudiobooks: false, includePreReleases: false, includeLocalConcertsField: false, includeArtistHasConcertsField: false }))?.searchV2;
    const best = (s?.tracksV2?.items || []).map(x => pfTrack(x.item?.data)).filter(x => x?.album?.images?.length)
      .map(x => ({ x, s: idlScore(want, { title: x.name, artists: x.artists.map(a => a.name), dur: x.duration_ms, album: x.album.name }) }))
      .sort((a, b) => b.s - a.s)[0];
    v = best && best.s >= IDL_SURE ? best.x.album.images[0].url : '';
  } catch { return null; }
  DB.set(key, { at: Date.now(), v });
  return v;
}

/* ------------------------------------------------------------------ Download songs */
// SoundCloud songs come straight from SoundCloud (except Go+ songs, which it only plays 30 s of
// without Go+: those are looked up on YouTube Music like Spotify songs)
const idlGoPlus = t => t.mvt === 'SNIP' || / \(Go\+\)$/.test(t.name || '');
const idlScPage = t => (svcOfRow(t) === 'sc' && !idlGoPlus(t) && /^\/[^/]+\/[^/]+/.test(t.url || '') ? 'https://soundcloud.com' + t.url : '');
// a SoundCloud song's artwork at its biggest (the files get a 600x600 copy of it)
const idlScArt = t => t.scArt || String(idlCover(t) || '').replace(/-(large|t\d+x\d+|crop)\.(jpg|png)/, '-original.$2');
async function downloadSongs(tracks, name = '') {
  if (!window.desktop?.dl) return showMsg('DOWNLOADING NEEDS THE DESKTOP APP', 2000);
  tracks = (tracks || []).filter(t => t && t.type !== 'episode' && !t.episode && svcOfRow(t) !== 'ti');   // (TuneIn: radio, nothing to download)
  if (!tracks.length) return showMsg('NO SONGS TO DOWNLOAD', 1500);
  if ($('.dlg-back .idl-dl')) { showMsg('A DOWNLOAD WINDOW IS ALREADY OPEN', 1500); return; }
  let st;
  try { st = await window.desktop.dl('status'); } catch (e) { return showMsg('DOWNLOADS: ' + e.message.toUpperCase(), 2500); }
  const items = tracks.map((t, i) => ({ t, i, title: (t.name || '').replace(/ \(Go\+\)$/, ''), artist: idlArtist(t), album: idlAlbum(t), dur: t.dur || t.duration_ms || 0,
    id: t.idlId || (svcOfRow(t) === 'yt' ? t.id : ''), sc: t.idlId ? '' : idlScPage(t), nd: svcOfRow(t) === 'nd' ? t.id : '', px: svcOfRow(t) === 'px' ? t.id : '', genre: t.scGenre || '', year: t.scYear || '', on: true, state: '', pct: 0, err: '', note: '' }));
  const anySc = items.some(it => it.sc);
  const w = idlWindow('idl-dl', 'Download songs',
    `<div class="idl-where"><span>${esc(songs(items.length))}${name ? ` from <b>${esc(name)}</b>` : ''} to</span><span class="idl-folder"></span>` +
    `<button class="btn sm" data-folder>Change...</button><button class="btn sm" data-open>Open folder</button></div>` +
    `<div class="idl-opts"><label><input type="radio" name="idlfmt" value="m4a"> M4A (best quality, as YouTube Music sends it)</label>` +
    `<label><input type="radio" name="idlfmt" value="mp3"> MP3 (plays everywhere)</label>` +
    `<label ${name ? '' : 'hidden'}><input type="checkbox" data-m3u> Make a .m3u8 playlist</label></div>` +
    // SoundCloud: the artist's own file, when they allow downloads (kept exactly as they uploaded it)
    `<div class="idl-opts" ${anySc ? '' : 'hidden'}><label title="When the artist allows downloads on SoundCloud, their own file (often WAV, FLAC or a 320 kbps MP3) is saved exactly as they uploaded it, instead of SoundCloud's stream"><input type="checkbox" data-orig> SoundCloud: the artist's original file when they allow downloads (needs your SoundCloud sign-in in Soranix)</label></div>` +
    `<div class="idl-opts"><span>Cover:</span><label title="The album's cover, found on Spotify (for songs not from Spotify: one search each, kept for 30 days)"><input type="radio" name="idlcov" value="spotify"> Album cover from Spotify</label>` +
    `<label title="The video's thumbnail picture (its middle square); for SoundCloud songs, their SoundCloud artwork"><input type="radio" name="idlcov" value="youtube"> YouTube / SoundCloud picture</label></div>` +
    `<div class="dlg-note idl-tool"></div>` +
    `<label class="idl-all"><input type="checkbox" data-all checked> <span>All</span></label>` +
    `<div class="idl-list"></div>` +
    `<div class="dlg-note idl-msg"></div>` +
    `<div class="dlg-note">For your own personal use. You're responsible for following YouTube's and SoundCloud's terms and the copyright law where you live.</div>` +
    `<div class="dlg-btns"><button class="btn sm" data-up title="Get the newest yt-dlp (it needs updating when YouTube changes something)">Update yt-dlp</button><span style="flex:1"></span>` +
    `<button class="btn yellow" data-go>Download</button><button class="btn" data-c>Close</button></div>`);
  const { back } = w;
  const list = $('.idl-list', back), msg = $('.idl-msg', back), tool = $('.idl-tool', back), goBtn = $('[data-go]', back), upBtn = $('[data-up]', back);
  let job = 0, running = false, go = [], early = [];
  const say = (t, bad) => { msg.textContent = t; msg.classList.toggle('bad', !!bad); };
  const showSet = () => {
    $('.idl-folder', back).textContent = st.settings.folder + (name ? '\\' + name.replace(/[<>:"/\\|?*]/g, '_') : '');
    $('.idl-folder', back).title = st.settings.folder;
    for (const r of $$('[name=idlfmt]', back)) r.checked = r.value === st.settings.format;
    $('[data-m3u]', back).checked = !!st.settings.m3u;
    $('[data-orig]', back).checked = st.settings.original !== false;
    const need = [st.need.ytdlp > 0 && `yt-dlp (about ${st.need.ytdlp} MB)`, st.need.ffmpeg > 0 && `ffmpeg (about ${st.need.ffmpeg} MB)`].filter(Boolean);
    tool.textContent = st.need.ffmpeg < 0 ? 'ffmpeg is needed: install it with Homebrew (brew install ffmpeg), then open this window again.'
      : need.length ? `The first download gets ${need.join(' and ')} once, from their official GitHub releases, checked against their published fingerprints.`
      : `yt-dlp ${st.ytdlp}, ffmpeg ${st.ffmpegOwn ? '(Soranix\'s copy)' : '(already on this computer)'}`;
    upBtn.hidden = !st.ytdlp;
  };
  const STATE = { '': '', find: 'looking up...', cover: 'finding cover...', nf: 'not on YouTube Music', queued: 'waiting', waiting: 'waiting', downloading: '', tagging: 'tagging...', done: 'saved', exists: 'already there', error: 'failed', cancelled: 'cancelled' };
  const stateText = it => (STATE[it.state] || '') + (it.note && (it.state === 'done' || it.state === 'waiting') ? ` (${it.note})` : '');
  // each song has a box: only the ticked ones are downloaded (all ticked at first)
  const rowHtml = it => `<div class="idl-row ${!it.on ? 'skip' : it.state === 'done' || it.state === 'exists' ? 'ok' : it.state === 'error' || it.state === 'nf' ? 'bad' : it.state === 'cancelled' ? 'skip' : 'wait'}" data-i="${it.i}" title="${esc(it.err || '')}">` +
    `<input type="checkbox" class="idl-ck" ${it.on ? 'checked' : ''} ${running ? 'disabled' : ''} title="Download this song"><span class="n">${it.i + 1}.</span>` +
    // the song's cover (the one going into the file, once it's been picked)
    `<span class="idl-art">${it.cover || it.t.img || idlCover(it.t) ? `<img src="${esc(it.cover || it.t.img || idlCover(it.t))}" alt="" loading="lazy">` : ''}</span>` +
    `<span class="a">${esc(it.artist ? it.artist + ' - ' : '')}${esc(it.title)}${it.t.scOriginal && it.sc ? ' <i class="idl-orig" title="The artist allows downloading their original file">original</i>' : ''}${idlGoPlus(it.t) ? ' <i class="idl-orig" title="Go+ on SoundCloud (only a 30-second preview there): looked up on YouTube Music">via YouTube Music</i>' : ''}</span>` +
    `<span class="b">${it.state === 'downloading' ? `<span class="idl-bar"><i style="width:${it.pct}%"></i></span> ${it.pct}%` : esc(it.err && it.state === 'error' ? 'failed: ' + it.err : stateText(it))}</span></div>`;
  const ticks = () => {
    const n = items.filter(it => it.on).length, all = $('[data-all]', back);
    all.checked = n === items.length; all.indeterminate = n > 0 && n < items.length; all.disabled = running;
    $('.idl-all span', back).textContent = `All (${n} of ${items.length} ticked)`;
    if (!running) { goBtn.disabled = !n; goBtn.textContent = n === items.length ? 'Download' : `Download ${n}`; }
  };
  const render = () => { list.innerHTML = items.map(rowHtml).join(''); ticks(); };
  const renderRow = it => { const el = $(`.idl-row[data-i="${it.i}"]`, list); if (el) el.outerHTML = rowHtml(it); };
  const summary = () => {
    const n = k => items.filter(it => it.state === k).length;
    return [n('done') && `${n('done')} saved`, n('exists') && `${n('exists')} already there`, n('nf') && `${n('nf')} not found`, n('error') && `${n('error')} failed`].filter(Boolean).join(', ');
  };
  showSet(); render();
  for (const r of $$('[name=idlcov]', back)) { r.checked = r.value === LS.get('dlCover', 'spotify'); r.onchange = () => LS.set('dlCover', r.value); }
  for (const r of $$('[name=idlfmt]', back)) r.onchange = async () => { st.settings = await window.desktop.dl('set', { format: r.value }); };
  $('[data-m3u]', back).onchange = async e => { st.settings = await window.desktop.dl('set', { m3u: e.target.checked }); };
  $('[data-orig]', back).onchange = async e => { st.settings = await window.desktop.dl('set', { original: e.target.checked }); };
  $('[data-folder]', back).onclick = async () => { if (running) return; st.settings = await window.desktop.dl('pick-folder'); showSet(); };
  $('[data-open]', back).onclick = () => window.desktop.dl('open', '').catch(e => say(e.message, true));
  const onDl = m => {
    if (m.type === 'tool') { tool.textContent = m.unpack ? `Unpacking ${m.name}...` : `Getting ${m.name}: ${m.pct}% (${m.mb} MB)`; return; }
    // (a song already in the folder can finish before Download knows its number: kept until then)
    if (!job) { if (running && (m.type === 'song' || m.type === 'end')) early.push(m); return; }
    if (m.job !== job) return;
    if (m.type === 'song') {
      const it = go[m.i]; if (!it) return;
      Object.assign(it, { state: m.state, pct: m.pct ?? it.pct, err: m.error || '', note: m.note || '' }); renderRow(it);
    }
    if (m.type === 'end') {
      running = false; job = 0;
      render();
      say((m.cancelled ? 'Stopped. ' : 'Finished: ') + (summary() || 'nothing saved') + (m.m3u ? `, playlist ${m.m3u}` : '') + '.');
      if (!back.isConnected) IDL.onDl.delete(onDl);
      if (!back.isConnected) showMsg(m.cancelled ? 'DOWNLOAD STOPPED' : 'DOWNLOAD FINISHED: ' + summary().toUpperCase(), 3000);
    }
  };
  IDL.onDl.add(onDl);
  upBtn.onclick = async () => {
    if (running) return;
    upBtn.disabled = true; say('Updating yt-dlp...');
    try { st = await window.desktop.dl('install', 'ytdlp'); showSet(); say('yt-dlp is up to date: ' + st.ytdlp); }
    catch (e) { say('Could not update yt-dlp: ' + String(e.message).replace(/^Error invoking remote method '[^']+': (Error: )?/, ''), true); }
    upBtn.disabled = false;
  };
  goBtn.onclick = async () => {
    if (running) { if (job) window.desktop.dl('cancel', job); else running = false; return; }
    running = true; early = []; goBtn.textContent = 'Stop'; say('');
    const err = e => String(e?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
    try {
      // 1. yt-dlp and ffmpeg (first time only)
      // (Navidrome/Plex songs are copied from your server as they are: no tools needed for them)
      if ((st.need.ytdlp || st.need.ffmpeg) && items.some(it => it.on && !it.nd && !it.px)) { say('Getting the download tools (once)...'); st = await window.desktop.dl('install'); showSet(); say(''); }
      // 2. songs not from YouTube Music: looked up there first
      for (const it of items) if (it.on && !it.id && !it.sc && !it.nd && !it.px && it.state !== 'nf') it.state = 'find';
      render();
      let next = 0;
      const look = async () => {
        while (running && next < items.length) {
          const it = items[next++]; if (it.state !== 'find') continue;
          try { const v = await idlFind({ title: it.title, artist: it.artist, album: it.album, dur: it.dur }); if (v.best) { it.id = v.best.videoId; it.state = ''; } else it.state = 'nf'; }
          catch { it.state = 'nf'; }
          renderRow(it);
        }
      };
      await Promise.all([look(), look()]);
      if (!running) { for (const it of items) if (it.state === 'find') it.state = ''; render(); return say('Stopped.'); }
      go = items.filter(it => it.on && (it.id || it.sc || it.nd || it.px) && it.state !== 'nf');
      const goCov = go.filter(it => !it.nd && !it.px);   // (Navidrome/Plex files have their cover in them)
      if (!go.length) throw new Error('none of the songs were found on YouTube Music');
      // 3. the covers (Download's Cover choice)
      const mode = LS.get('dlCover', 'spotify');
      let noSpotify = false, notFound = 0;
      // (SoundCloud songs have no YouTube video: their SoundCloud artwork)
      if (mode === 'youtube') for (const it of goCov) it.cover = it.sc ? idlScArt(it.t) : `https://i.ytimg.com/vi/${it.id}/maxresdefault.jpg`;
      else {
        goCov.forEach(it => { it.state = 'cover'; }); render();
        let k = 0;
        const cov = async () => {
          while (running && k < goCov.length) {
            const it = goCov[k++];
            const v = noSpotify ? null : await idlSpotifyCover(it.t, it.title, it.artist, it.dur);
            if (v === null) noSpotify = true; else if (!v) notFound++;
            it.cover = v || (it.sc ? idlScArt(it.t) : idlCover(it.t));   // (not found: the service's own picture)
            it.state = ''; renderRow(it);
          }
        };
        await Promise.all([cov(), cov()]);
        if (!running) { goCov.forEach(it => { it.state = ''; }); render(); return say('Stopped.'); }
      }
      // 4. the download itself (downloads.js); "already there" songs are skipped quickly
      go.forEach(it => { it.state = 'queued'; it.err = ''; it.pct = 0; }); render();
      if (noSpotify) say("Spotify covers need Soranix's Spotify web session (Spotify sign-in): YouTube Music's pictures are used.");
      else if (notFound) say(`${notFound} not found on Spotify: YouTube Music's picture is used for ${notFound === 1 ? 'it' : 'those'}.`);
      const r = await window.desktop.dl('start', { name, items: go.map(it => ({ id: it.id, sc: it.sc, nd: it.nd, title: it.title, artist: it.artist, album: it.album, dur: it.dur, n: it.i + 1,
        cover: it.cover || idlCover(it.t), genre: it.genre, year: it.year, orig: !!it.t.scOriginal })),
        list: items.map(it => ({ id: it.id, title: it.title, artist: it.artist, dur: it.dur })) });
      job = r.job;
      for (const m of early.splice(0)) onDl(m);
    } catch (e) {
      running = false; job = 0; goBtn.textContent = 'Download';
      for (const it of items) if (['find', 'cover', 'queued'].includes(it.state)) it.state = '';
      render(); say(err(e), true);
    }
  };
  $('[data-c]', back).onclick = () => w.close();
  // ticking and unticking songs (before Download is pressed)
  list.addEventListener('change', e => {
    const ck = e.target.closest('.idl-ck'); if (!ck || running) return;
    const it = items[+ck.closest('.idl-row').dataset.i]; it.on = ck.checked; renderRow(it); ticks();
  });
  $('[data-all]', back).onchange = e => { if (running) return; for (const it of items) it.on = e.target.checked; render(); };
  // closing the window doesn't stop a download: it goes on, and says when it's finished
  w.onClose = () => { if (!running) IDL.onDl.delete(onDl); else showMsg('DOWNLOADING IN THE BACKGROUND...', 2000); };
}

/* ------------------------------------------------------------------ the library's download button
   (next to Now Playing, on any list of songs: a playlist, an album, Liked...): every song of the
   list, all its pages, into a folder named after it. You untick what you don't want, then press Download. */
async function downloadView() {
  const v = L.view; if (!v) return;
  const btn = $('#lib-dl'); if (btn) btn.disabled = true;
  try {
    // the rest of a long list first (the pages More would show)
    for (let n = 0; n < 100 && L.view === v && (v.next || v.canMore?.()); n++) {
      const had = v.rows.length; await loadMore(); if (v.rows.length === had) break;
    }
    const rows = v.rows.filter(r => r?.type === 'track');
    if (!rows.length) return showMsg('NO SONGS IN THIS LIST', 1500);
    downloadSongs(rows, v.title || 'Soranix');
  } finally { if (btn) btn.disabled = false; }
}

/* ------------------------------------------------------------------ Download a SoundCloud link
   My lists > SoundCloud link...: paste a song, playlist, album, someone's page (all their tracks),
   their popular tracks or their likes (also secret links and on.soundcloud.com short links). The
   songs are read through Soranix's SoundCloud connection (works in every mode, no sign-in
   needed), then the usual Download window opens with them all ticked. */
async function downloadScLink(url) {
  if (!window.desktop?.dl || !window.desktop?.scapi) return showMsg('DOWNLOADING NEEDS THE DESKTOP APP', 2000);
  if (!url) {
    const got = await winPrompt('Paste a SoundCloud link: a song, playlist or album, someone\'s page (all their tracks), or their likes (soundcloud.com/name/likes).', '', { title: 'DOWNLOAD FROM SOUNDCLOUD', ok: 'Next' });
    url = String(got || '').trim(); if (!url) return;
  }
  if (!/^https:\/\/((www|m)\.)?soundcloud\.com\/|^https:\/\/on\.soundcloud\.com\//i.test(url)) return winAlert('That isn\'t a SoundCloud link. It should start with https://soundcloud.com/', { title: 'DOWNLOAD FROM SOUNDCLOUD' });
  showMsg('READING THE SOUNDCLOUD LINK...', 4000);
  let r;
  try { r = await window.desktop.scapi('dlLink', [url]); }
  catch (e) { return winAlert('SoundCloud: ' + String(e?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, ''), { title: 'DOWNLOAD FROM SOUNDCLOUD' }); }
  const rows = (r?.songs || []).map(s => ({
    type: 'track', uri: 'sc:' + s.videoId, id: s.videoId, url: s.url, name: s.title + (s.type === 'SNIP' ? ' (Go+)' : ''), mvt: s.type,
    artist: (s.artists || []).join(', '), artists: (s.artists || []).map(n => ({ name: n })), album: s.album || '', dur: s.dur, img: s.img, imgLarge: s.imgLarge,
    scArt: s.art, scGenre: s.genre, scYear: s.year, scOriginal: s.original,
  }));
  if (!rows.length) return winAlert('No songs to download there.', { title: 'DOWNLOAD FROM SOUNDCLOUD' });
  downloadSongs(rows, r.title || '');
}

/* ------------------------------------------------------------------ My lists: Import... and Download... */
(() => {
  const imp = $('#mx-imp'), dl = $('#mx-dl');
  if (!window.desktop?.dl) { imp?.remove(); dl?.remove(); $('#np-dl')?.remove(); $('#mx-dlico')?.remove(); $('#mx-sclink')?.remove(); return; }
  if (imp) imp.onclick = importPlaylist;
  const scl = $('#mx-sclink'); if (scl) scl.onclick = () => downloadScLink();
  // Now Playing's Download button: the song playing now
  const np = $('#np-dl');
  if (np) np.onclick = () => (S.track && S.track.type !== 'episode' ? downloadSongs([S.track]) : showMsg('PLAY A SONG FIRST', 1500));
  if (dl) dl.onclick = () => { const l = mixById(MXV.sel); if (l?.songs.length) downloadSongs(l.songs.map(s => ({ ...s })), l.name); else showMsg('PICK A LIST WITH SONGS FIRST', 1500); };
  const ico = $('#mx-dlico');   // the same, as the icon next to the list's name
  if (ico && dl) ico.onclick = () => dl.onclick();
})();
