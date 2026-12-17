/* Soranix: the commands a remote control gives the player (the car, with Android Auto; later the
   local API): the services, Recent, Favorites, playing a list or a station (switching service
   first when it's another one's, then playing it once that service is ready), the queue.
   command(name, value) answers with an object, or { error } with a reason: nothing pops up in
   the player. Recent and Favorites are kept on this device (localStorage).
   An item: { svc, kind, id, name, sub?, img? }, kind one of KINDS; a favorite is opened fresh
   each time (a playlist's current songs), never a saved copy of its songs.
   create(deps) is the part without the page (the tests give it stand-ins); at the end, in the
   page, it's given the player's own functions. Loaded after services.js. */
(function (root) {
  const { SERVICES, serviceInfo } = typeof module === 'object' && module.exports ? require('./services') : root.SxServices;
  const KINDS = ['liked', 'playlist', 'album', 'artist', 'station', 'podcast', 'view'];
  const RECENT = 'sxRecent', FAVS = 'sxFavorites', FILLED = 'sxFavFilled', PENDING = 'sxRemotePending';
  const KEEP_RECENT = 30, SHOW_RECENT = 12, RESUME_WITHIN = 60000;

  const keyOf = it => `${it.svc}:${it.kind}:${it.id}`;
  const valid = it => !!(it && serviceInfo(it.svc) && KINDS.includes(it.kind) && typeof it.id === 'string' && it.id);
  // (only what an item is: nothing else from wherever it came)
  const clean = it => ({ key: keyOf(it), svc: it.svc, kind: it.kind, id: it.id, name: String(it.name || ''), sub: String(it.sub || ''), img: String(it.img || ''),
    ...(Array.isArray(it.covers) && it.covers.length ? { covers: it.covers.filter(c => typeof c === 'string' && c).slice(0, 4) } : {}) });
  // a list's look when it has no cover of its own: its first songs' covers (up to 4, each once)
  const coversOf = rows => [...new Set((rows || []).map(r => r?.imgLarge || r?.img).filter(c => typeof c === 'string' && c))].slice(0, 4);

  function create(d) {
    const favs = () => d.ls.get(FAVS, []);

    function recentAdd(item, index = null, rows = null) {
      if (!valid(item)) return;
      const covers = rows ? coversOf(rows) : [];
      const it = { ...clean({ ...item, ...(covers.length ? { covers } : {}) }), at: d.now(), index: index == null ? null : index };
      d.ls.set(RECENT, [it, ...d.ls.get(RECENT, []).filter(x => x.key !== it.key)].slice(0, KEEP_RECENT));
      // (the same list among the Favorites: its covers as they are now)
      if (covers.length && favs().some(x => x.key === it.key)) d.ls.set(FAVS, favs().map(x => (x.key === it.key ? { ...x, covers } : x)));
    }

    // a list played from the library: what it was (a search or a mix isn't something to go back to)
    function noteFromView(view, tracks, i) {
      const svc = d.current(), t = tracks?.[i];
      if (serviceInfo(svc)?.kind === 'live') {
        if (t?.id) recentAdd({ svc, kind: 'station', id: String(t.id), name: t.name, img: t.imgLarge || t.img });
        return;
      }
      const node = String(view?.node || ''), m = /^(?:yt)?pl:(.+)$/.exec(node);
      const base = { svc, name: view?.title, img: view?.img };
      if (node === 'liked' || node === 'ytliked') recentAdd({ ...base, kind: 'liked', id: 'liked' }, i, tracks);
      else if (m) recentAdd({ ...base, kind: 'playlist', id: m[1] }, i, tracks);
    }

    // the first time: each service's own liked list; a live radio's favourite stations themselves
    async function firstFill() {
      if (d.ls.get(FILLED, false)) return;
      d.ls.set(FILLED, true);
      const out = [];
      for (const svc of d.services()) {
        const s = serviceInfo(svc); if (!s) continue;
        if (s.kind !== 'live') { out.push(clean({ svc, kind: 'liked', id: 'liked', name: s.liked })); continue; }
        try {
          for (const st of await d.stations(svc)) if (st?.videoId) out.push(clean({ svc, kind: 'station', id: String(st.videoId), name: st.title, img: st.imgLarge || st.img }));
        } catch { /* (offline: that service's stations aren't added) */ }
      }
      const have = new Set(favs().map(x => x.key));
      d.ls.set(FAVS, [...favs(), ...out.filter(x => !have.has(x.key))]);
    }

    function importFavorites({ text, replace = false } = {}) {
      let j;
      try { j = JSON.parse(text); } catch { return { error: 'bad_file' }; }
      if (!j || j.soranixFavorites !== 1 || !Array.isArray(j.items)) return { error: 'bad_file' };
      const incoming = j.items.filter(valid).map(clean);
      const base = replace ? [] : favs(), have = new Set(base.map(x => x.key));
      const list = [...base, ...incoming.filter(x => !have.has(x.key) && have.add(x.key))];
      d.ls.set(FAVS, list); d.ls.set(FILLED, true);
      return { count: list.length };
    }

    async function playItem({ item, start = 0, shuffle = false } = {}) {
      if (!valid(item)) return { error: 'bad_item' };
      if (!d.services().includes(item.svc)) return { error: 'not_set_up' };
      if (item.svc !== d.current()) {
        // another service: the page reloads in it; resume() plays this once it's ready
        d.ls.set(PENDING, { item: clean(item), start, shuffle, at: d.now() });
        d.switchTo(item.svc);
        return { switching: item.svc };
      }
      if (!d.ready()) return { error: 'player_not_ready' };
      let rows;
      try { rows = await d.load(item.svc, item); } catch (e) { return { error: 'could_not_load', message: String(e?.message || e) }; }
      if (!rows?.length) return { error: 'nothing_to_play' };
      if (shuffle) { rows = d.shuffle(rows); start = 0; }
      await d.playRows(rows, start);
      recentAdd(item, item.kind === 'station' ? null : start, item.kind === 'station' ? null : rows);
      return {};
    }

    const COMMANDS = {
      services: () => ({ services: d.services().filter(serviceInfo).map(key => ({ key, name: SERVICES[key].name, kind: SERVICES[key].kind, current: key === d.current() })) }),
      recent: () => ({ items: d.ls.get(RECENT, []).slice(0, SHOW_RECENT) }),
      favorites: async () => { await firstFill(); return { items: favs() }; },
      favorite: item => {
        if (!valid(item)) return { error: 'bad_item' };
        const it = clean(item);
        if (!favs().some(x => x.key === it.key)) d.ls.set(FAVS, [...favs(), it]);
        return {};
      },
      unfavorite: ({ key } = {}) => { d.ls.set(FAVS, favs().filter(x => x.key !== key)); return {}; },
      moveFavorite: ({ key, to } = {}) => {
        const list = favs(), i = list.findIndex(x => x.key === key);
        if (i < 0) return { error: 'not_found' };
        const [it] = list.splice(i, 1);
        list.splice(Math.max(0, Math.min(list.length, Number(to) || 0)), 0, it);
        d.ls.set(FAVS, list);
        return {};
      },
      exportFavorites: () => ({ text: JSON.stringify({ soranixFavorites: 1, items: favs() }) }),
      importFavorites,
      play_item: playItem,
      queue: () => ({ items: d.queue() }),
    };

    async function command(name, value) {
      if (!Object.hasOwn(COMMANDS, name)) return { error: 'unknown_command' };
      try { return await COMMANDS[name](value); } catch (e) { return { error: 'failed', message: String(e?.message || e) }; }
    }

    // the page is ready in a service it switched to for play_item: play what was asked
    async function resume() {
      const p = d.ls.get(PENDING, null);
      if (!p) return;
      d.ls.del(PENDING);
      if (d.now() - p.at > RESUME_WITHIN || p.item.svc !== d.current()) return;
      await playItem(p);
    }

    return { command, recentAdd, noteFromView, resume };
  }

  if (typeof module === 'object' && module.exports) { module.exports = { create }; return; }

  // ---- in the page: the player's own functions (looked up when used: app.js loads later)
  const store = {
    get: (k, dflt) => { try { const v = localStorage.getItem(k); return v == null ? dflt : JSON.parse(v); } catch { return dflt; } },
    set: (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch {} },
    del: k => { try { localStorage.removeItem(k); } catch {} },
  };
  const current = () => (YT.on ? YT.svc : 'spotify');
  // a service's songs, as the library's rows
  const station = it => ({ kind: 'track', videoId: it.id, url: '', type: '', title: it.name || it.id, artists: [], album: 'Live radio', dur: 0, img: it.img || '', imgLarge: it.img || '', live: true });
  async function webRows(svc, it) {
    const list = it.kind === 'station' ? [station(it)]
      : await webCall(svc, it.kind === 'liked' ? 'liked' : it.kind === 'album' ? 'album' : 'playlist', ...(it.kind === 'liked' ? [] : [it.id]));
    // (an album's own songs often come without its name, artist and cover: as the library fills them in)
    const full = it.kind !== 'album' ? x => x : x => ({ ...x, album: x.album || it.name, artists: x.artists?.length ? x.artists : [it.sub].filter(Boolean), img: x.img || it.img, imgLarge: x.imgLarge || it.img });
    return (list || []).map(x => ytRow(full(x))).filter(Boolean);
  }
  async function spotifyRows(it) {
    if (it.kind === 'liked') return ((await api('/me/tracks?limit=50')).items || []).map(x => mapTrack(x.track)).filter(Boolean);
    if (it.kind === 'album') return tracksOf({ type: 'album', id: it.id, name: it.name, uri: 'spotify:album:' + it.id });
    return tracksOf({ type: 'playlist', id: it.id, ...(plById(it.id) || {}) });
  }
  function shuffled(rows) {
    const a = rows.slice();
    for (let i = a.length - 1; i > 0; i--) { const j = Math.floor(Math.random() * (i + 1)); [a[i], a[j]] = [a[j], a[i]]; }
    return a;
  }
  let playing = false;   // (play_item adds to Recent itself: not from whatever the library shows)
  const remote = create({
    ls: store, now: () => Date.now(), current,
    // (Android: only the services the app has)
    services: () => { const have = root.desktop?.services; return svcShown().filter(k => !have || have.includes(k)); },
    ready: () => (YT.on ? !!YT.ready : !!(S.deviceId || (typeof spfOn === 'function' && spfOn()))),
    load: (svc, it) => (svc === 'spotify' ? spotifyRows(it) : webRows(svc, it)),
    playRows: (rows, i) => { playing = true; try { return playList(rows, i); } finally { playing = false; } },
    // (a switch from the library's Favorites or Recent: back there once the other service is ready,
    //  not on that service's start page)
    switchTo: svc => {
      const node = (typeof L === 'object' && L?.view?.node) || '';   // (app.js's own const, not on window)
      if (/^sx(fav|recent)$/.test(node)) store.set('sxReturnTo', { node, at: Date.now() });
      switchService(svc);
    },
    queue: () => [...QU.items, ...S.now.slice(S.plCur + 1)].slice(0, 10).map(t => ({ name: t.name || '', artist: t.artist || '', img: t.imgLarge || t.img || '' })),
    stations: svc => webCall(svc, 'liked'),
    shuffle: shuffled,
  });
  root.SxRemote = remote;
  root.remoteCommand = (name, value) => remote.command(name, value);
  root.remoteResume = async () => {
    await remote.resume();
    const back = store.get('sxReturnTo', null);
    if (!back) return;
    store.del('sxReturnTo');
    if (Date.now() - back.at < 60000 && typeof openNode === 'function') openNode(back.node);
  };
  root.remoteNote = (tracks, i) => { if (!playing) remote.noteFromView(L.view, tracks, i); };
})(typeof window !== 'undefined' ? window : globalThis);
