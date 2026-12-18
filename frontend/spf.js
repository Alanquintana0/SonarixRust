/* ==========================================================================
   Spotify Free (no Premium, no Client ID)
   - Reads and edits your Spotify library through the hidden open.spotify.com
     web session (Pathfinder queries/mutations + web player's own session).
   - Plays each song through the hidden YouTube Music window, matched with
     import-dl.js's idlFind (30-day cache per Spotify ID; your own pick forever).
   - Keeps the green Spotify look, with "Sound from YouTube Music" and
     "Wrong song? Pick another" in Song Info.
   ========================================================================== */

const SPF = {
  on: !!LS.get('spFree', false),
  track: null,          // current Spotify track object (UI shows Spotify metadata)
  match: null,          // current YouTube Music match { videoId, title, artists, dur }
  queuedId: '',         // id of currently playing queued track (so playlist cursor stays put)
  seq: 0,               // monotonic play token to ignore stale async matches
  poll: 0,              // state polling interval
  advancing: 0,         // guard against double nextTrack at song end
  userPause: 0,
  picks: LS.get('spfPicks', {}), // spotifyId -> { videoId, title, artists, dur } (kept forever)
  prefetching: new Set(),
};

const SPF_MATCH_TTL = 30 * 864e5; // 30 days
function spfOn() { return SPF.on && !YT.on && !!window.desktop?.spw; }

/* ------------------------------------------------------------------ Spotify Free API layer */
async function spfEnsureSession() {
  if (!window.desktop?.spw) throw new Error('Spotify Free needs the desktop app');
  SPW.on = true;
  if (!(await spwReady())) {
    await new Promise(r => setTimeout(r, 1200));
    SPW.checked = 0;
    if (!(await spwReady())) throw new Error('Spotify web session is signed out — sign in again');
  }
}

const spwWeb = (method, path, body) => {
  SPW.n++;
  return window.desktop.spw('webApi', [method, path, body]);
};

// Your library's playlist list (the "rootlist"), changed the way the web player does it:
// 'add' puts a playlist at the top (save / a new one), 'remove' takes it off (delete / unfollow)
const SPF_PL = 'https://spclient.wg.spotify.com/playlist/v2/user/';
async function spfRootlist(what, uri) {
  const uid = S.me?.id;
  if (!uid) throw new Error('Not signed in');
  const base = SPF_PL + encodeURIComponent(uid) + '/rootlist';
  let op;
  if (what === 'add') {
    op = { kind: 2, add: { items: [{ uri, attributes: { timestamp: String(Date.now()), formatAttributes: [], availableSignals: [] } }], addFirst: true } };
  } else {
    const rl = await spwWeb('GET', base + '?decorate=revision&bustCache=' + Date.now());
    const at = (rl?.contents?.items || []).findIndex(x => x.uri === uri);
    if (at < 0) return;   // (not in your library: nothing to take off)
    op = { kind: 3, rem: { fromIndex: at, length: 1, items: [{ uri }], itemsAsKey: true } };
  }
  await spwWeb('POST', base + '/changes',
    { deltas: [{ ops: [op], info: { source: { client: 5 } } }], wantResultingRevisions: false, wantSyncResult: false, nonces: [] });
}

function spfMapProfile(d) {
  const p = d?.me?.profile || d?.profile || d;
  if (!p) return null;
  const id = p.username || pfId(p.uri) || p.id || '';
  if (!id) return null;
  return {
    id,
    display_name: p.name || p.display_name || id,
    images: pfImgs(p.avatar?.sources || p.images || []),
    product: 'free',
  };
}

function spfMapLibraryTrack(x) {
  const raw = x?.track?.data || x?.itemV2?.data || x?.track;
  if (!raw) return null;
  const uri = raw.uri || x?.track?._uri || x?.track?.uri || x?.itemV2?._uri || x?.uri || '';
  const d = raw.uri ? raw : { ...raw, uri };
  const t = pfTrack(d);
  if (!t) return null;
  return { added_at: x.addedAt?.isoString || x.added_at || null, track: t, item: t };
}

function spfMapShow(raw, fallbackUri = '') {
  const d = raw?.data || raw;
  const uri = d?.uri || raw?._uri || fallbackUri || '';
  if (!uri.startsWith('spotify:show:')) return null;
  return {
    type: 'show',
    id: pfId(uri),
    uri,
    name: d.name || '',
    publisher: d.publisher?.name || d.publisher || '',
    description: d.description || '',
    total_episodes: d.totalEpisodes ?? d.episodesV2?.totalCount ?? 0,
    images: pfImgs(d.coverArt?.sources || d.images || []),
  };
}

function spfMapEpisode(x) {
  const raw = x?.entity?.data || x?.itemV2?.data || x?.data || x;
  const uri = raw?.uri || x?.entity?._uri || x?.uid || '';
  if (!uri.startsWith('spotify:episode:')) return null;
  return {
    type: 'episode',
    id: pfId(uri),
    uri,
    name: raw.name || '',
    description: raw.description || '',
    duration_ms: raw.duration?.totalMilliseconds ?? 0,
    release_date: pfDate(raw.releaseDate),
    images: pfImgs(raw.coverArt?.sources || []),
  };
}

function spfMapLibraryPlaylist(x) {
  const d = x?.item?.data || x?.data || x;
  const uri = d?.uri || x?.item?._uri || '';
  if (!uri.startsWith('spotify:playlist:')) return null;
  return {
    type: 'playlist',
    id: pfId(uri),
    uri,
    name: d.name || '',
    description: d.description || '',
    owner: { id: pfId(d.ownerV2?.data?.uri), display_name: d.ownerV2?.data?.name || '' },
    images: pfImgs(d.images?.items?.[0]?.sources),
    tracks: { total: d.content?.totalCount ?? 0 },
    snapshot_id: d.revisionId || '',
    public: d.attributes?.find?.(a => a.key === 'public')?.value !== 'false',
    collaborative: !!d.members?.items?.length && d.members.items.length > 1,
  };
}

function spfLibraryVars(filters, off, lim) {
  return {
    filters, order: null, textFilter: '', features: [],
    limit: lim, offset: off, flatten: false, expandedFolders: [], folderUri: null, includeFoldersWhenFlattening: true,
  };
}

/* Unified router called by api() in app.js when spfOn() is true.
   Never uses a Developer Client ID or Web API OAuth token. */
async function spfApi(path, { method = 'GET', body, bulk = false, cache = 0 } = {}) {
  const m = String(method || 'GET').toUpperCase();
  const full = path.startsWith('http') ? path : API + path;
  const u = new URL(full);
  const p = u.pathname.replace(/^\/v1/, '');
  const q = u.searchParams;

  // Cached GET
  if (cache && m === 'GET') {
    const c = await DB.get('get:' + path);
    if (c && Date.now() - c.at < cache) return c.j;
  }

  // Playback endpoints are handled locally by spfPlayer (never sent to Spotify)
  if (/^\/me\/player(\/(play|pause|next|previous|seek|shuffle|repeat|volume|queue|devices))?$/.test(p)) {
    if (p === '/me/player/queue' && m === 'GET') {
      return { currently_playing: S.track || null, queue: QU.items.slice() };
    }
    return null;
  }

  await spfEnsureSession();

  const off = Math.max(0, +q.get('offset') || 0);
  const lim = Math.max(1, Math.min(+q.get('limit') || 50, 100));

  // 1) Reads already handled cleanly by spwRoute (playlists/items, artists, albums, search)
  if (m === 'GET' && SPW_PATHS.test(p)) {
    // Podcast search (Discover podcasts + Search > Podcasts): spwRoute skips type=show, handle via searchDesktop here
    if (p === '/search' && (q.get('type') || '').split(',').includes('show')) {
      const term = (q.get('q') || '').trim();
      const s = (await spq('searchDesktop', { searchTerm: term, offset: off, limit: lim, numberOfTopResults: 5, includeAudiobooks: false, includePreReleases: false, includeLocalConcertsField: false, includeArtistHasConcertsField: false }))?.searchV2;
      if (s?.podcasts) {
        const items = (s.podcasts.items || []).map(x => spfMapShow(x.data)).filter(Boolean);
        const out = { shows: pfPage(u, items, s.podcasts.totalCount ?? items.length, off, lim) };
        if (cache) saveAnswer(path, out);
        return out;
      }
    }
    const j = await spwRoute(path);
    if (j) { if (cache) saveAnswer(path, j); return j; }
  }

  // 2) Profile (/me)
  if (m === 'GET' && p === '/me') {
    let me = null;
    try { me = spfMapProfile(await spq('profileAttributes', {})); } catch {}
    if (!me) {
      try { me = await spwWeb('GET', '/me'); } catch {}
    }
    if (!me) throw new Error('Could not read your Spotify profile — try signing in again');
    if (cache) saveAnswer(path, me);
    return me;
  }

  // 3) Artist top tracks (Pathfinder queryArtistOverview gives Top Songs!)
  const mTop = m === 'GET' && /^\/artists\/([0-9A-Za-z]{22})\/top-tracks$/.exec(p);
  if (mTop) {
    const a = (await spq('queryArtistOverview', { uri: 'spotify:artist:' + mTop[1], locale: '', includePrerelease: false }))?.artistUnion;
    const tracks = (a?.discography?.topTracks?.items || []).map(x => pfTrack(x.track)).filter(Boolean);
    const out = { tracks };
    if (cache) saveAnswer(path, out);
    return out;
  }

  // 4) Liked Songs (/me/tracks)
  if (m === 'GET' && p === '/me/tracks') {
    let out = null;
    try {
      const d = (await spq('fetchLibraryTracks', { offset: off, limit: lim }))?.me?.library?.tracks;
      if (d?.items) {
        const items = d.items.map(spfMapLibraryTrack).filter(Boolean);
        if (items.length || !d.items.length) out = pfPage(u, items, d.totalCount ?? items.length, off, lim);
      }
    } catch {}
    if (!out) out = await spwWeb('GET', p + u.search);
    if (cache && out) saveAnswer(path, out);
    return out;
  }

  // 4b) Saved Podcasts (/me/shows), Saved Albums (/me/albums), Followed Artists (/me/following)
  if (m === 'GET' && p === '/me/shows') {
    let out = null;
    try {
      const d = (await spq('libraryV3', spfLibraryVars(['Podcasts & Shows'], off, lim)))?.me?.libraryV3;
      if (d?.items) {
        const items = d.items.map(x => { const sh = spfMapShow(x.item?.data || x.item, x.item?._uri); return sh ? { added_at: x.addedAt?.isoString || null, show: sh } : null; }).filter(Boolean);
        out = pfPage(u, items, d.totalCount ?? items.length, off, lim);
      }
    } catch {}
    if (!out) { try { out = await spwWeb('GET', p + u.search); } catch { out = pfPage(u, [], 0, off, lim); } }
    if (cache && out) saveAnswer(path, out);
    return out;
  }
  const mEp = m === 'GET' && /^\/shows\/([0-9A-Za-z]{22})\/episodes$/.exec(p);
  if (mEp) {
    let out = null;
    try {
      const d = (await spq('queryPodcastEpisodes', { uri: 'spotify:show:' + mEp[1], offset: off, limit: lim }))?.podcastUnionV2?.episodesV2;
      if (d?.items) {
        const items = d.items.map(spfMapEpisode).filter(Boolean);
        out = pfPage(u, items, d.totalCount ?? items.length, off, lim);
      }
    } catch {}
    if (!out) out = await spwWeb('GET', p + u.search);
    if (cache && out) saveAnswer(path, out);
    return out;
  }
  if (m === 'GET' && p === '/me/albums') {
    let out = null;
    try {
      const d = (await spq('libraryV3', spfLibraryVars(['Albums'], off, lim)))?.me?.libraryV3;
      if (d?.items) {
        const items = d.items.map(x => {
          const raw = x.item?.data || x.item;
          const uri = raw?.uri || x.item?._uri || '';
          const al = pfAlbum(raw?.uri ? raw : { ...raw, uri });
          return al ? { added_at: x.addedAt?.isoString || null, album: al } : null;
        }).filter(Boolean);
        out = pfPage(u, items, d.totalCount ?? items.length, off, lim);
      }
    } catch {}
    if (!out) out = await spwWeb('GET', p + u.search);
    if (cache && out) saveAnswer(path, out);
    return out;
  }
  if (m === 'GET' && p === '/me/following' && q.get('type') === 'artist') {
    let out = null;
    try {
      const d = (await spq('libraryV3', spfLibraryVars(['Artists'], off, lim)))?.me?.libraryV3;
      if (d?.items) {
        const items = d.items.map(x => {
          const raw = x.item?.data || x.item;
          const uri = raw?.uri || x.item?._uri || '';
          return pfArtist(raw?.uri ? raw : { ...raw, uri });
        }).filter(Boolean);
        out = { artists: { items, total: d.totalCount ?? items.length, next: null } };
      }
    } catch {}
    if (!out) out = await spwWeb('GET', p + u.search);
    if (cache && out) saveAnswer(path, out);
    return out;
  }

  // 5) Like / Unlike tracks or library items via Pathfinder mutations (exact web-player variable names)
  if (m === 'GET' && (p === '/me/library/contains' || p === '/me/tracks/contains')) {
    const ids = (q.get('ids') || '').split(',').filter(Boolean);
    const uris = (q.get('uris') || '').split(',').filter(Boolean);
    const allUris = uris.length ? uris : ids.map(id => id.includes(':') ? id : 'spotify:track:' + id);
    const pfTypes = /^spotify:(track|album|artist|show|episode):/;
    if (allUris.length && allUris.every(u => pfTypes.test(u))) {
      try {
        const d = await spq('areEntitiesInLibrary', { uris: allUris });
        if (Array.isArray(d?.lookup)) return d.lookup.map(x => !!(x?.data?.saved));
      } catch (e) { console.error('[spf] areEntitiesInLibrary:', e); }
    }
    return spwWeb('GET', p + u.search);
  }
  if ((m === 'PUT' || m === 'DELETE') && (p === '/me/tracks' || p === '/me/library')) {
    const ids = (q.get('ids') || '').split(',').filter(Boolean);
    const uris = (q.get('uris') || '').split(',').filter(Boolean);
    const allUris = uris.length ? uris : (body?.uris || (body?.ids || ids).map(id => id.includes(':') ? id : 'spotify:track:' + id));
    if (!allUris.length) throw new Error('No items specified');
    const pfTypes = /^spotify:(track|album|artist|show|episode):/;
    const pfUris = allUris.filter(x => pfTypes.test(x));
    const plUris = allUris.filter(x => /^spotify:playlist:/.test(x));
    const op = m === 'PUT' ? 'addToLibrary' : 'removeFromLibrary';
    if (pfUris.length) {
      const vars = m === 'PUT' ? { libraryItemUris: pfUris, interactionId: null } : { libraryItemUris: pfUris };
      try {
        const res = await spq(op, vars);
        const err = res && Object.values(res).find(v => v && /error/i.test(String(v.__typename || '')));
        if (err) throw new Error(err.message || `Spotify refused ${op}`);
      } catch (e) {
        console.error('[spf]', op, e);
        throw new Error(e?.message || `Spotify refused ${op}`);
      }
      if (pfUris.some(x => x.startsWith('spotify:track:'))) DB.del('get:/me/tracks?limit=50').catch(() => {});
    }
    for (const plUri of plUris) {
      try {
        await spfRootlist(m === 'PUT' ? 'add' : 'remove', plUri);
      } catch (e) {
        console.error('[spf] playlist follow:', e);
        throw new Error(e?.message || 'Could not update playlist in your library');
      }
    }
    if (plUris.length) DB.del('get:/me/playlists?limit=50').catch(() => {});
    return null;
  }

  // 6) Your playlists (/me/playlists)
  if (m === 'GET' && p === '/me/playlists') {
    let out = null;
    try { out = await spwWeb('GET', p + u.search); } catch {}
    if (!out) {
      // (folders opened up: playlists inside your Spotify folders are listed too, the folders themselves not)
      const d = (await spq('libraryV3', { ...spfLibraryVars(['Playlists'], off, lim), flatten: true, includeFoldersWhenFlattening: false }))?.me?.libraryV3;
      if (d?.items) {
        const items = d.items.map(spfMapLibraryPlaylist).filter(Boolean);
        out = pfPage(u, items, d.totalCount ?? items.length, off, lim);
      }
    }
    if (cache && out) saveAnswer(path, out);
    return out;
  }

  // 7) Add to / remove from / reorder playlist via Pathfinder mutations
  const mPl = /^\/playlists\/([0-9A-Za-z]{22})\/(items|tracks)$/.exec(p);
  if (mPl && m === 'POST') {
    const plId = mPl[1];
    const uris = body?.uris || [];
    if (!uris.length) throw new Error('No songs to add');
    try {
      const res = await spq('addToPlaylist', {
        playlistUri: 'spotify:playlist:' + plId,
        playlistItemUris: uris,
        newPosition: { moveType: 'BOTTOM_OF_PLAYLIST', fromUid: null },
        interactionId: null,
      });
      const err = res && Object.values(res).find(v => v && /error/i.test(String(v.__typename || '')));
      if (err) throw new Error(err.message || 'Spotify refused to add to this playlist');
    } catch (e) {
      console.error('[spf] addToPlaylist:', e);
      throw new Error(e?.message || 'Could not add songs to this playlist');
    }
    DB.del('pl:' + plId).catch(() => {});
    DB.del(`get:/playlists/${plId}/items?limit=50`).catch(() => {});
    return {};
  }
  if (mPl && m === 'DELETE') {
    const plId = mPl[1];
    const rawItems = body?.items || body?.tracks || [];
    let uids = rawItems.map(x => x?.uid).filter(Boolean);
    // If opened from an older cached snapshot without uid, fetch current playlist items to resolve uids
    if (uids.length < rawItems.length) {
      const wantUris = rawItems.map(x => x?.uri || x).filter(Boolean);
      try {
        const d = (await spq('fetchPlaylist', { uri: 'spotify:playlist:' + plId, offset: 0, limit: 100, enableWatchFeedEntrypoint: false }))?.playlistV2;
        const pool = (d?.content?.items || []).map(x => ({ uid: x.uid, uri: x.itemV2?.data?.uri }));
        const resolved = [];
        for (const want of wantUris) {
          const hitIdx = pool.findIndex(x => x.uid && x.uri === want);
          if (hitIdx >= 0) { resolved.push(pool[hitIdx].uid); pool.splice(hitIdx, 1); }
        }
        if (resolved.length) uids = resolved;
      } catch (e) { console.error('[spf] resolve remove uids:', e); }
    }
    if (!uids.length) throw new Error('Could not find song positions in this playlist — reload the playlist and try again');
    try {
      const res = await spq('removeFromPlaylist', { playlistUri: 'spotify:playlist:' + plId, uids });
      const err = res && Object.values(res).find(v => v && /error/i.test(String(v.__typename || '')));
      if (err) throw new Error(err.message || 'Spotify refused to remove from this playlist');
    } catch (e) {
      console.error('[spf] removeFromPlaylist:', e);
      throw new Error(e?.message || 'Could not remove songs from this playlist');
    }
    DB.del('pl:' + plId).catch(() => {});
    DB.del(`get:/playlists/${plId}/items?limit=50`).catch(() => {});
    return {};
  }
  if (mPl && m === 'PUT') {
    const plId = mPl[1];
    let uids = Array.isArray(body?._uids) ? body._uids.filter(Boolean) : [];
    let newPosition = body?._newPosition || null;
    // Fallback if opened from an older cached snapshot without uids: resolve from range_start / insert_before
    if (!uids.length || !newPosition || (newPosition.moveType === 'BEFORE_UID' && !newPosition.fromUid)) {
      const from = Math.max(0, +body?.range_start || 0);
      const len = Math.max(1, +body?.range_length || 1);
      const before = Math.max(0, +body?.insert_before || 0);
      try {
        const d = (await spq('fetchPlaylist', { uri: 'spotify:playlist:' + plId, offset: 0, limit: Math.max(100, from + len, before + 1), enableWatchFeedEntrypoint: false }))?.playlistV2;
        const items = d?.content?.items || [];
        uids = items.slice(from, from + len).map(x => x.uid).filter(Boolean);
        if (before === 0) newPosition = { moveType: 'TOP_OF_PLAYLIST', fromUid: null };
        else if (before >= items.length) newPosition = { moveType: 'BOTTOM_OF_PLAYLIST', fromUid: null };
        else newPosition = { moveType: 'BEFORE_UID', fromUid: items[before]?.uid || null };
      } catch (e) { console.error('[spf] resolve move uids:', e); }
    }
    if (!uids.length || !newPosition || (newPosition.moveType === 'BEFORE_UID' && !newPosition.fromUid)) {
      throw new Error('Could not resolve playlist order — reload the playlist and try again');
    }
    try {
      const res = await spq('moveItemsInPlaylist', { playlistUri: 'spotify:playlist:' + plId, uids, newPosition });
      const err = res && Object.values(res).find(v => v && /error/i.test(String(v.__typename || '')));
      if (err) throw new Error(err.message || 'Spotify refused to reorder this playlist');
    } catch (e) {
      console.error('[spf] moveItemsInPlaylist:', e);
      throw new Error(e?.message || 'Could not save playlist order');
    }
    DB.del('pl:' + plId).catch(() => {});
    DB.del(`get:/playlists/${plId}/items?limit=50`).catch(() => {});
    return {};
  }

  // 8) Create playlist the way the web player does (its playlist service, not the Web API, which
  // keeps answering "too many requests" for the web session): make the playlist, then put it at
  // the top of your library
  if (m === 'POST' && p === '/me/playlists') {
    const uid = S.me?.id;
    if (!uid) throw new Error('Not signed in');
    const name = String(body?.name || '').trim() || 'New playlist';
    const made = await spwWeb('POST', 'https://spclient.wg.spotify.com/playlist/v2/playlist',
      { ops: [{ kind: 6, updateListAttributes: { newAttributes: { values: { name, formatAttributes: [], pictureSize: [] }, noValue: [] } } }] });
    if (!/^spotify:playlist:/.test(made?.uri || '')) throw new Error('Spotify did not make the playlist');
    await spfRootlist('add', made.uri);
    DB.del('get:/me/playlists?limit=50').catch(() => {});
    return {
      type: 'playlist', id: pfId(made.uri), uri: made.uri, name, description: '',
      owner: { id: uid, display_name: S.me?.display_name || uid },
      images: [], tracks: { total: 0 }, items: { total: 0 }, snapshot_id: made.revision || '',
      public: false, collaborative: false,
    };
  }

  // 9) Optional lists that may not be available on Free web sessions: fail gracefully with empty page
  if (m === 'GET' && /^\/me\/(top\/(tracks|artists)|player\/recently-played)$/.test(p)) {
    try {
      const j = await spwWeb('GET', p + u.search);
      if (cache && j) saveAnswer(path, j);
      return j;
    } catch {
      return { items: [], total: 0, next: null };
    }
  }

  // 10) Everything else through the web player's own session
  const res = await spwWeb(m, p + u.search, body);
  if (cache && m === 'GET' && res) saveAnswer(path, res);
  return res;
}

/* ------------------------------------------------------------------ YouTube Music matcher + playback */
function spfWantOf(row) {
  const artist = (row.artists || []).map(a => a.name || a).filter(Boolean).join(', ') || row.artist || '';
  const album = (typeof row.album === 'object' ? row.album?.name : row.album) || '';
  return { title: row.name || '', artist, album, dur: row.dur || row.duration_ms || 0 };
}

function spfToTrackObj(row, durMs) {
  const img = row.imgLarge || row.img || (typeof row.album === 'object' ? row.album?.images?.[0]?.url : '') || '';
  const imgs = typeof row.album === 'object' && row.album?.images?.length ? row.album.images : (img ? [{ url: img, width: 300, height: 300 }] : []);
  const artists = (row.artists && row.artists.length)
    ? row.artists.map(a => ({ name: a.name || String(a), uri: a.uri || (a.id ? 'spotify:artist:' + a.id : '') }))
    : (row.artist ? row.artist.split(/,\s*/).map(n => ({ name: n, uri: '' })) : []);
  const albumName = (typeof row.album === 'object' ? row.album?.name : row.album) || '';
  const albumUri = (typeof row.album === 'object' ? row.album?.uri : (row.albumId ? 'spotify:album:' + row.albumId : '')) || '';
  return {
    id: row.id || idOf(row.uri),
    uri: row.uri,
    name: row.name || '',
    artists,
    album: { name: albumName, uri: albumUri, images: imgs },
    duration_ms: durMs || row.dur || row.duration_ms || 0,
  };
}

async function spfMatch(row) {
  const id = row.id || idOf(row.uri);
  if (!id) return null;
  // 1) User's own pick is kept forever
  if (SPF.picks[id]?.videoId) return SPF.picks[id];
  // 2) 30-day cached automatic match
  const c = await DB.get('spf:m:' + id);
  if (c && Date.now() - c.at < SPF_MATCH_TTL && c.v?.videoId) return c.v;
  // 3) Look up on YouTube Music using import-dl.js's idlFind
  if (typeof idlFind !== 'function') throw new Error('YouTube Music matcher not loaded');
  const res = await idlFind(spfWantOf(row));
  const best = res?.best || res?.cands?.[0] || null;
  if (best?.videoId) DB.set('spf:m:' + id, { at: Date.now(), v: best }).catch(() => {});
  return best;
}

function spfPrefetchNext(fromIdx) {
  if (!spfOn() || !S.now.length) return;
  const targets = [];
  for (let k = 1; k <= 2; k++) {
    const row = S.now[fromIdx + k];
    if (row && svcOfRow(row) === 'sp' && !String(row.uri).startsWith('spotify:episode:')) targets.push(row);
  }
  (async () => {
    for (const row of targets) {
      const id = row.id || idOf(row.uri);
      if (!id || SPF.picks[id] || SPF.prefetching.has(id)) continue;
      SPF.prefetching.add(id);
      try { await spfMatch(row); } catch {}
      SPF.prefetching.delete(id);
    }
  })();
}

async function spfPlayRow(row, isQueued = false) {
  if (!row) return;
  if (String(row.uri || '').startsWith('spotify:episode:') || row.type === 'episode') {
    showMsg('PODCAST EPISODES CANNOT PLAY IN SPOTIFY FREE MODE', 3500);
    return;
  }
  const seq = ++SPF.seq;
  SPF.queuedId = isQueued ? (row.id || idOf(row.uri)) : '';
  S.stopped = false;
  showMsg('FINDING ON YOUTUBE MUSIC: ' + (row.name || '').toUpperCase(), 2000);

  // A YouTube Music row inside a mixed playlist plays straight through the hidden YTM window!
  let match;
  if (svcOfRow(row) === 'yt') {
    match = { videoId: row.id || idOf(row.uri), title: row.name, artists: [row.artist || ''], dur: row.dur || 0 };
  } else {
    try { match = await spfMatch(row); }
    catch (e) { if (seq === SPF.seq) showMsg('YOUTUBE MUSIC LOOKUP FAILED: ' + e.message.toUpperCase(), 3500); return; }
  }
  if (seq !== SPF.seq) return;
  if (!match?.videoId) {
    showMsg('NOT FOUND ON YOUTUBE MUSIC — SKIPPED', 3000);
    if (!isQueued && S.plCur + 1 < S.now.length) setTimeout(() => { if (seq === SPF.seq) spfPlayIndex(S.plCur + 1); }, 1200);
    return;
  }

  SPF.match = match;
  SPF.track = spfToTrackObj(row, match.dur || row.dur || row.duration_ms);
  S.track = SPF.track;
  S.dur = SPF.track.duration_ms || 0;
  S.pos = 0; S.ts = performance.now(); S.paused = false; S.stopped = false; S.kbps = 0; S.khz = 0;
  renderStatus(); renderNowInfo(); renderPL(false); lyricsForCurrent(); upNextSoon(300);

  try {
    await window.desktop.ytm('load', [match.videoId, 0]);
    await window.desktop.ytm('vol', [S.vol]);
    audioListen('ytm');
    if (typeof eqPush === 'function') eqPush();
  } catch (e) {
    if (seq === SPF.seq) showMsg('PLAYBACK ERROR: ' + e.message.toUpperCase(), 3500);
    return;
  }
  if (!isQueued) spfPrefetchNext(S.plCur);
}

async function spfPlayIndex(i) {
  const row = S.now[i]; if (!row) return;
  // SoundCloud rows in a mixed playlist still switch over; Spotify + YouTube Music play right here
  if (svcOfRow(row) === 'sc') return mixHandoff(i);
  S.plCur = i;
  await spfPlayRow(row, false);
}

async function spfPlayQueued() {
  const next = QU.items.shift();
  saveQueue(); renderQueue(); upNextSoon(200);
  if (next) return spfPlayRow(next, true);
}

async function spfPlayBody(body) {
  if (!body) return;
  if (body.context_uri) {
    const uri = body.context_uri;
    const [, kind, id] = /^spotify:(\w+):(\w+)$/.exec(uri) || [];
    try {
      let tracks = [];
      if (kind === 'artist') {
        const j = await api(`/artists/${id}/top-tracks`);
        tracks = (j?.tracks || []).map(mapTrack).filter(Boolean);
      } else if (kind === 'album') {
        tracks = await tracksOf({ type: 'album', id, uri });
      } else if (kind === 'playlist') {
        tracks = await tracksOf({ type: 'playlist', id, uri });
      }
      if (!tracks.length) return showMsg('NO PLAYABLE SONGS FOUND', 2500);
      const start = body.offset?.uri ? Math.max(0, tracks.findIndex(t => t.uri === body.offset.uri)) : (body.offset?.position || 0);
      return playList(tracks, start);
    } catch (e) {
      return showMsg('COULD NOT PLAY: ' + e.message.toUpperCase(), 3500);
    }
  }
  if (Array.isArray(body.uris) && body.uris.length) {
    const pos = body.offset?.position || 0;
    const rows = body.uris.map(u => S.now.find(x => x.uri === u) || { type: 'track', uri: u, id: idOf(u), name: 'Spotify track', artists: [], dur: 0 });
    return playList(rows, pos);
  }
}

const spfPlayer = {
  connect() {}, addListener() {}, activateElement() {},
  disconnect() {
    clearInterval(SPF.poll); SPF.poll = 0;
    window.desktop?.ytm?.('pause').catch(() => {});
  },
  async togglePlay() {
    const st = await window.desktop.ytm('state').catch(() => null);
    if (st && st.ps === 1) { SPF.userPause = Date.now(); S.paused = true; renderStatus(); return window.desktop.ytm('pause'); }
    S.paused = false; S.ts = performance.now(); renderStatus();
    return window.desktop.ytm('play');
  },
  pause() { SPF.userPause = Date.now(); S.paused = true; renderStatus(); return window.desktop.ytm('pause'); },
  resume() { S.paused = false; S.ts = performance.now(); renderStatus(); return window.desktop.ytm('play'); },
  async seek(ms) {
    const t = Math.max(0, Math.round(ms));
    S.pos = t; S.ts = performance.now();
    return window.desktop.ytm('seek', [t]);
  },
  setVolume: f => window.desktop.ytm('vol', [Math.round(f * 100)]),
  getVolume: () => Promise.resolve(S.vol / 100),
  nextTrack() {
    if (S.repeat === 2 && SPF.track) { spfPlayer.seek(0); return spfPlayer.resume(); }
    if (QU.items.length) return spfPlayQueued();
    if (S.shuffle && S.now.length) {
      let pick = Math.floor(Math.random() * S.now.length);
      if (S.now.length > 1 && pick === S.plCur) pick = (pick + 1 + Math.floor(Math.random() * (S.now.length - 1))) % S.now.length;
      return spfPlayIndex(pick);
    }
    if (S.now[S.plCur + 1]) return spfPlayIndex(S.plCur + 1);
    if (S.repeat === 1 && S.now.length) return spfPlayIndex(0);
    showMsg('END OF PLAYLIST', 1500);
  },
  previousTrack() {
    if (S.track && curPos() > 3000) return spfPlayer.seek(0);
    if (S.plCur > 0) return spfPlayIndex(S.plCur - 1);
    return spfPlayer.seek(0);
  },
  async getCurrentState() {
    if (!SPF.track) return null;
    return { paused: S.paused, position: curPos(), duration: S.dur, shuffle: S.shuffle, repeat_mode: S.repeat, track_window: { current_track: SPF.track } };
  },
};

function spfStartPlayer() {
  S.player = spfPlayer;
  S.deviceId = 'spotify-free';
  S.activated = true;
  clearInterval(SPF.poll);
  let pollBusy = false;
  SPF.poll = setInterval(async () => {
    if (pollBusy || !spfOn() || !SPF.track || S.stopped) return;
    pollBusy = true;
    const gen = S.seekGen;
    try {
      const st = await window.desktop.ytm('state').catch(() => null);
      if (!st || !SPF.track || gen !== S.seekGen) return;
      const dur = Math.round(st.dur || 0);
      const pos = Math.round(st.pos || 0);
      if (dur > 0) { S.dur = dur; SPF.track.duration_ms = dur; }
      S.buffering = st.ps === 3;
      const now = performance.now();
      const keepSeekPos = S.seeking || (now < S.seekLockUntil && S.seekTarget != null);
      if (keepSeekPos) {
        if (!S.seeking && !S.buffering && Math.abs(pos - S.seekTarget) <= 1500) {
          S.seekLockUntil = 0; S.seekTarget = null;
          S.pos = pos; S.ts = now;
        }
      } else {
        S.pos = pos; S.ts = now;
      }
      let dirty = false;
      if (st.kbps && st.kbps !== S.kbps) { S.kbps = st.kbps; dirty = true; }
      if (st.khz && st.khz !== S.khz) { S.khz = st.khz; dirty = true; }
      const paused = st.ps !== 1;
      if (paused !== S.paused && st.ps !== 3) { S.paused = paused; dirty = true; }
      if (dirty) renderStatus();
      // Song finished (ps === 0 or within 0.6 s of end)
      if ((st.ps === 0 || (dur > 5000 && pos >= dur - 600 && !paused)) && Date.now() - SPF.advancing > 2500) {
        SPF.advancing = Date.now();
        spfPlayer.nextTrack();
      }
    } finally {
      pollBusy = false;
    }
  }, 500);
  audioListen('ytm');
  showMsg('SPOTIFY FREE READY (SOUND FROM YOUTUBE MUSIC)', 2800);
}

/* ------------------------------------------------------------------ "Wrong song? Pick another" dialog */
async function spfPickMatch(t) {
  if (!t || typeof idlWindow !== 'function') return;
  const id = t.id || idOf(t.uri);
  const want = spfWantOf(t);
  const w = idlWindow('spf-pick', 'Pick YouTube Music audio',
    `<div class="dlg-note">For: <b>${esc(t.name)}</b> — ${esc(want.artist)}</div>` +
    `<div class="idl-tools"><input class="spf-q" value="${esc((want.title + ' ' + want.artist).trim())}" placeholder="Search YouTube Music..." spellcheck="false" style="flex:1">` +
    `<button class="btn sm spf-go">Search</button></div>` +
    `<div class="idl-list spf-list"><div class="idl-empty">Searching YouTube Music...</div></div>` +
    `<div class="dlg-btns"><button class="btn spf-auto" title="Forget your pick and use the automatic match">Automatic match</button><button class="btn spf-close">Close</button></div>`);
  const qEl = $('.spf-q', w.back), listEl = $('.spf-list', w.back);
  const curVid = SPF.match?.videoId || '';

  const render = cands => {
    if (!cands?.length) { listEl.innerHTML = '<div class="idl-empty">No results found on YouTube Music.</div>'; return; }
    listEl.innerHTML = cands.map((c, idx) =>
      `<div class="spf-pick-row${c.videoId === curVid ? ' on' : ''}" data-i="${idx}">` +
      `<img src="${esc(c.img || '')}" alt="">` +
      `<div class="spf-pick-meta"><div class="spf-pick-t">${esc(c.title || '')}</div>` +
      `<div class="spf-pick-s">${esc((c.artists || []).join(', '))}${c.album ? ' · ' + esc(c.album) : ''}</div></div>` +
      `<span class="spf-pick-d">${fmt(c.dur || 0)}</span></div>`
    ).join('');
    $$('.spf-pick-row', listEl).forEach(el => {
      el.onclick = () => {
        const pick = cands[+el.dataset.i];
        if (!pick) return;
        SPF.picks[id] = pick;
        LS.set('spfPicks', SPF.picks);
        w.close();
        showMsg('SAVED PICK — PLAYING NOW', 2000);
        spfPlayRow(t, !!SPF.queuedId);
      };
    });
  };

  const search = async term => {
    listEl.innerHTML = '<div class="idl-empty">Searching YouTube Music...</div>';
    try {
      const [songs, vids] = await Promise.all([
        window.desktop.ytm('find', [term, 'songs']).catch(() => []),
        window.desktop.ytm('find', [term, 'videos']).catch(() => []),
      ]);
      const seen = new Set();
      const all = [...(songs || []), ...(vids || [])].filter(x => x?.videoId && !seen.has(x.videoId) && seen.add(x.videoId)).slice(0, 16);
      render(all);
    } catch { listEl.innerHTML = '<div class="idl-empty">Could not search YouTube Music right now.</div>'; }
  };

  $('.spf-go', w.back).onclick = () => search(qEl.value.trim());
  qEl.addEventListener('keydown', e => { if (e.key === 'Enter') search(qEl.value.trim()); });
  $('.spf-auto', w.back).onclick = () => {
    delete SPF.picks[id];
    LS.set('spfPicks', SPF.picks);
    DB.del('spf:m:' + id).catch(() => {});
    w.close();
    showMsg('BACK TO AUTOMATIC MATCH', 2000);
    spfPlayRow(t, !!SPF.queuedId);
  };
  $('.spf-close', w.back).onclick = () => w.close();

  // Start with idlFind candidates (fast if already cached)
  try {
    const r = await idlFind(want);
    if (r?.cands?.length) render(r.cands);
    else search(qEl.value.trim());
  } catch { search(qEl.value.trim()); }
}

/* ------------------------------------------------------------------ Sign-in UI & Settings switch */
function setSpotifyFreeMode(on) {
  if (!!on === SPF.on) return;
  SPF.on = !!on;
  LS.set('spFree', SPF.on);
  LS.del('me');
  // (the restart below stays on Spotify: no "Choose your music" in between)
  LS.set('service', 'spotify'); LS.set('serviceNow', 'spotify');
  if (SPF.on) {
    // (the Premium sign-in waits on the side: switching back needs no new sign-in)
    if (LS.get('token')) LS.set('tokenPremium', LS.get('token'));
    LS.del('token');
    try { S.player?.disconnect(); } catch {}
    showMsg('SWITCHING TO SPOTIFY FREE...', 2000);
    setTimeout(() => location.reload(), 300);
  } else {
    if (LS.get('tokenPremium') && !LS.get('token')) LS.set('token', LS.get('tokenPremium'));
    LS.del('tokenPremium');
    try { spfPlayer.disconnect(); } catch {}
    window.desktop?.ytm?.('stop');
    showMsg('SWITCHING TO SPOTIFY PREMIUM (CLIENT ID)...', 2000);
    setTimeout(() => location.reload(), 300);
  }
}

async function startSpotifyFreeLogin() {
  if (!window.desktop?.spw) return loginError('Spotify Free requires the Soranix desktop app.');
  const btn = $('#b-login-free');
  loginError('');
  if (btn) { btn.disabled = true; btn.textContent = 'Checking Spotify session...'; }
  try {
    SPW.on = true; SPW.checked = 0;
    let st = null;
    try { st = await window.desktop.spw('status'); } catch {}
    if (st?.signedIn) {
      SPF.on = true; LS.set('spFree', true); LS.del('me');
      if (btn) { btn.disabled = false; btn.textContent = 'Sign in with Spotify Free'; }
      return onConnected();
    }
    if (btn) btn.textContent = 'Waiting for Spotify sign-in...';
    await window.desktop.spw('login');
  } catch (e) {
    if (btn) { btn.disabled = false; btn.textContent = 'Sign in with Spotify Free'; }
    loginError('Could not open Spotify sign-in: ' + e.message);
  }
}

function setupSpotifyFree() {
  const tFree = $('#lt-free'), tPrem = $('#lt-prem'), pFree = $('#lp-free'), pPrem = $('#lp-prem'), bFree = $('#b-login-free');
  if (!tFree || !tPrem) return;
  const pickTab = which => {
    const isFree = which === 'free';
    tFree.classList.toggle('on', isFree);
    tPrem.classList.toggle('on', !isFree);
    pFree.classList.toggle('hidden', !isFree);
    pPrem.classList.toggle('hidden', isFree);
    loginError('');
  };
  tFree.onclick = () => pickTab('free');
  tPrem.onclick = () => pickTab('prem');
  // Default to Premium tab only if user already saved a Client ID and isn't in Spotify Free mode
  pickTab(LS.get('cid') && !LS.get('spFree', false) ? 'prem' : 'free');
  if (bFree) bFree.onclick = startSpotifyFreeLogin;

  window.desktop?.onSpw?.(async ev => {
    const btn = $('#b-login-free');
    if (btn) { btn.disabled = false; btn.textContent = 'Sign in with Spotify Free'; }
    if (ev === 'login-done') {
      SPF.on = true; LS.set('spFree', true); LS.del('me');
      SPW.on = true; SPW.checked = 0;
      showMsg('SIGNED IN TO SPOTIFY FREE', 2000);
      await onConnected();
    } else if (ev === 'login-cancel') {
      loginError('Spotify sign-in was cancelled.');
    } else if (ev === 'login-timeout') {
      loginError('Spotify sign-in timed out. Please try again.');
    }
  });
}

setupSpotifyFree();
