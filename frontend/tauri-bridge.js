(function (root) {
  'use strict';

  function u8ToBase64(input) {
    const u8 = input instanceof Uint8Array
      ? input
      : input instanceof ArrayBuffer
        ? new Uint8Array(input)
        : ArrayBuffer.isView(input)
          ? new Uint8Array(input.buffer, input.byteOffset, input.byteLength)
          : new Uint8Array(input || 0);
    let bin = '';
    const chunk = 0x8000;
    for (let i = 0; i < u8.length; i += chunk) {
      bin += String.fromCharCode.apply(null, u8.subarray(i, i + chunk));
    }
    if (typeof btoa === 'function') return btoa(bin);
    return Buffer.from(u8).toString('base64');
  }

  function base64ToU8(b64) {
    if (typeof atob === 'function') {
      const bin = atob(b64 || '');
      const u8 = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
      return u8;
    }
    return new Uint8Array(Buffer.from(b64 || '', 'base64'));
  }

  function detectPlatform(nav) {
    const ua = String((nav && nav.userAgent) || '').toLowerCase();
    const plat = String((nav && nav.platform) || '').toLowerCase();
    if (plat.includes('win') || ua.includes('windows')) return 'win32';
    if (plat.includes('mac') || ua.includes('macintosh') || ua.includes('mac os')) return 'darwin';
    return 'linux';
  }

  function createDesktopBridge(runtime) {
    const invoke = runtime.invoke;
    const listen = runtime.listen;
    const platform = runtime.platform || detectPlatform(runtime.navigator);

    const sub = (eventName, cb) => {
      if (typeof cb !== 'function') return () => {};
      return listen(eventName, payload => cb(payload));
    };

    const desktop = {
      // Window & desktop shell
      minimize: () => { invoke('app_cmd', { cmd: 'minimize' }).catch(() => {}); },
      quit: () => { invoke('app_cmd', { cmd: 'quit' }).catch(() => {}); },
      close: () => { invoke('app_cmd', { cmd: 'close' }).catch(() => {}); },
      getDisplays: () => invoke('get_displays', {}),
      onDisplays: cb => sub('displays', cb),
      platform,
      setLanguage: language => invoke('set_language', { language: String(language || 'en') }),
      onLayerShown: cb => sub('layer-shown', cb),
      canSpanDisplays: platform !== 'darwin',
      onFullscreenExit: cb => sub('fullscreen-exit', () => cb()),
      playerRect: r => { invoke('player_rect', { rect: r || null }).catch(() => {}); },
      layerShape: (rects, fullscreen) => {
        invoke('layer_shape', { rects: rects || [], fullscreen: !!fullscreen }).catch(() => {});
      },

      // Spotify OAuth login popup
      openLogin: url => { invoke('open_login', { url: String(url || '') }).catch(() => {}); },
      onLoginProblem: cb => sub('login-problem', cb),

      // Audio balance, ducking, output, EQ, capture
      setBalance: v => { invoke('set_balance', { value: Number(v) || 0 }).catch(() => {}); },
      setDuck: v => { invoke('set_duck', { value: Number(v) || 0 }).catch(() => {}); },
      setOnTop: on => { invoke('set_on_top', { on: !!on }).catch(() => {}); },
      taskbarSong: s => { invoke('taskbar_song', { song: s || null }).catch(() => {}); },
      songPopup: s => { invoke('song_popup', { song: s || null }).catch(() => {}); },
      audioOut: name => invoke('audio_out', { name: String(name || '') }),
      startupSound: async fn => {
        const res = await invoke('startup_sound', { fn: String(fn || '') });
        if (fn === 'get' && res && typeof res.dataBase64 === 'string') {
          return {
            name: res.name,
            mime: res.mime,
            data: base64ToU8(res.dataBase64),
          };
        }
        return res;
      },
      setEq: s => invoke('set_eq', { settings: s || null }),
      audioStats: () => invoke('audio_stats', {}),
      captureTarget: which => invoke('capture_target', { which: String(which || 'page') }),

      // Hidden WebView & streaming services
      ytm: (fn, args) => invoke('ytm_call', { fn: String(fn || ''), args: args || [] }),
      onYtm: cb => sub('ytm-event', cb),
      sc: (fn, args) => invoke('sc_call', { fn: String(fn || ''), args: args || [] }),
      scapi: (fn, args) => invoke('scapi_call', { fn: String(fn || ''), args: args || [] }),
      ndapi: async (fn, args) => {
        try {
          return await invoke('ndapi_call', { fn: String(fn || ''), args: args || [] });
        } catch (err) {
          if (err instanceof Error) throw err;
          const message = typeof err === 'string' ? err : err?.message;
          throw new Error(message || 'Navidrome request failed.');
        }
      },
      pxapi: (fn, args) => invoke('pxapi_call', { fn: String(fn || ''), args: args || [] }),
      rbapi: (fn, args) => invoke('rbapi_call', { fn: String(fn || ''), args: args || [] }),
      pdapi: (fn, args) => invoke('pdapi_call', { fn: String(fn || ''), args: args || [] }),
      tiapi: (fn, args) => invoke('tiapi_call', { fn: String(fn || ''), args: args || [] }),
      spw: (fn, args) => invoke('spw_call', { fn: String(fn || ''), args: args || [] }),
      onSpw: cb => sub('spw-event', cb),
      spotifyEmbed: id => invoke('spotify_embed', { id: String(id || '') }),

      // Discord, Last.fm, GPU
      discord: (appId, activity) => invoke('discord_rpc', {
        appId: String(appId || ''),
        activity: activity || null,
      }),
      lastfm: (fn, args) => invoke('lastfm_call', { fn: String(fn || ''), args: args || {} }),
      gpu: (fn, arg) => invoke('gpu_call', { fn: String(fn || 'get'), arg: arg === undefined ? null : arg }),
      onGpu: cb => sub('gpu-event', cb),

      // Lyrics & YouTube comments
      limusicLyrics: id => invoke('limusic_lyrics', { id: String(id || '') }),
      ytComments: id => invoke('yt_comments', { id: String(id || '') }),
      ytCommentsMore: (ctx, token) => invoke('yt_comments_more', {
        ctx: ctx || {},
        token: String(token || ''),
      }),
      ytLikeComment: (action, ctx) => invoke('yt_like_comment', {
        action: String(action || ''),
        ctx: ctx || {},
      }),
      ytDeleteComment: (action, ctx) => invoke('yt_like_comment', {
        action: String(action || ''),
        ctx: ctx || {},
      }),
      ytPostComment: (id, body, ts, ctx) => invoke('yt_post_comment', {
        id: String(id || ''),
        body: String(body || ''),
        ts: ts == null ? null : Number(ts),
        ctx: ctx || {},
      }),
      ytSubscribe: (channelId, on, ctx) => invoke('yt_subscribe', {
        channelId: String(channelId || ''),
        on: !!on,
        ctx: ctx || {},
      }),
      netease: (fn, arg) => invoke('netease_lyrics', { fn: String(fn || ''), arg: String(arg || '') }),
      lrclibPublish: d => invoke('lrclib_publish', { payload: d || {} }),

      // Hotkeys, Local API, Tray
      globalKeys: on => invoke('global_keys', { on: !!on }),
      api: fn => invoke('local_api', { fn: String(fn || 'get') }),
      onApiAsk: cb => sub('api-ask', m => {
        if (m && typeof cb === 'function') cb(m.id, m.command, m.value);
      }),
      apiAnswer: (id, answer) => {
        invoke('api_answer', { id: Number(id), answer: answer || {} }).catch(() => {});
      },
      onThumbCmd: cb => sub('thumb-cmd', cb),
      tray: change => invoke('tray_config', { change: change || null }),

      // Skins & Presets
      skins: async (fn, name, bytes) => {
        if (fn === 'read') {
          const b64 = await invoke('skins_call', {
            fn: 'read',
            name: String(name || ''),
            bytesBase64: null,
          });
          return base64ToU8(b64);
        }
        if (fn === 'add') {
          return invoke('skins_call', {
            fn: 'add',
            name: String(name || ''),
            bytesBase64: bytes ? u8ToBase64(bytes) : null,
          });
        }
        return invoke('skins_call', {
          fn: String(fn || ''),
          name: name == null ? null : String(name),
          bytesBase64: null,
        });
      },
      presets: (fn, name, text) => invoke('presets_call', {
        fn: String(fn || ''),
        name: name == null ? null : String(name),
        text: text == null ? null : String(text),
      }),

      // Downloads & Links
      resolveLink: url => invoke('resolve_link', { url: String(url || '') }),
      dl: (fn, arg) => invoke('dl_call', { fn: String(fn || ''), arg: arg === undefined ? null : arg }),
      onDl: cb => sub('dl-event', cb),
      startLink: () => invoke('start_link', {}),
      linkWatch: on => invoke('link_watch', { on: !!on }),
      linkNotify: (title, body, text) => invoke('link_notify', {
        title: String(title || ''),
        body: String(body || ''),
        text: String(text || ''),
      }),
      spotifyLinks: on => invoke('spotify_links', { on: !!on }),
      onLink: cb => sub('link-event', cb),

      // Local music
      lf: (fn, arg) => invoke('lf_call', { fn: String(fn || ''), arg: arg === undefined ? null : arg }),
      onLf: cb => sub('lf-event', cb),
      filePath: f => {
        try {
          return (f && (f.__sxPath || f.path)) || '';
        } catch {
          return '';
        }
      },

      // App version & updates
      appVersion: () => invoke('app_version', {}),
      onUpdate: cb => sub('update', cb),
      checkUpdate: () => { invoke('update_check', {}).catch(() => {}); },
      installUpdate: () => { invoke('update_install', {}).catch(() => {}); },
      updateManaged: () => invoke('update_managed', {}),
      updateProgress: () => invoke('update_progress', {}),
    };

    return desktop;
  }

  function installHoverTracking(win, doc, invoke) {
    const OURS = win.location && win.location.origin === 'http://127.0.0.1:8888';
    let over = null;
    const setOver = v => {
      if (v !== over) {
        over = v;
        Promise.resolve(invoke('ui_hover', { over: !!v })).catch(() => {});
      }
    };
    if (!OURS) {
      setOver(true);
      return setOver;
    }
    const UI = '.win:not(.hidden), .menu, .dlg-back, .svcfly';
    const check = e => {
      if (e && e.buttons) return setOver(true);
      const el = doc.elementFromPoint(e.clientX, e.clientY);
      setOver(!!(el && el.closest(UI)));
    };
    win.addEventListener('mousemove', check, true);
    win.addEventListener('mouseup', check, true);
    doc.addEventListener('mouseleave', () => setOver(false));
    return setOver;
  }

  function wrapDeezerFetch(origFetch) {
    return function (input, init) {
      if (typeof input === 'string' && input.startsWith('https://api.deezer.com/')) {
        const rewritten = 'http://127.0.0.1:8888/proxy/deezer/' + input.slice('https://api.deezer.com/'.length);
        return origFetch.call(this, rewritten, init);
      }
      return origFetch.call(this, input, init);
    };
  }

  if (typeof window !== 'undefined' && (window.__TAURI__ || window.__TAURI_INTERNALS__)) {
    const tauri = window.__TAURI__;
    const invoke = (cmd, args) => {
      if (tauri && tauri.core && typeof tauri.core.invoke === 'function') {
        return tauri.core.invoke(cmd, args || {});
      }
      return window.__TAURI_INTERNALS__.invoke(cmd, args || {});
    };
    const listen = (eventName, cb) => {
      if (tauri && tauri.event && typeof tauri.event.listen === 'function') {
        let unlisten = null;
        let cancelled = false;
        tauri.event.listen(eventName, ev => cb(ev ? ev.payload : undefined)).then(fn => {
          if (cancelled) fn();
          else unlisten = fn;
        });
        return () => {
          cancelled = true;
          if (unlisten) unlisten();
        };
      }
      return () => {};
    };

    const desktop = createDesktopBridge({
      invoke,
      listen,
      navigator: window.navigator,
    });
    window.desktop = desktop;
    if (typeof window.fetch === 'function') {
      window.fetch = wrapDeezerFetch(window.fetch);
    }

    installHoverTracking(window, document, invoke);

    // Bridge OS file drops to local player (Tauri delivers absolute file paths)
    listen('tauri://drag-drop', payload => {
      const paths = payload && Array.isArray(payload.paths) ? payload.paths : [];
      if (paths.length) {
        invoke('lf_call', { fn: 'add-paths', arg: paths }).catch(() => {});
      }
    });
  }

  if (typeof module !== 'undefined' && module.exports) {
    module.exports = {
      createDesktopBridge,
      installHoverTracking,
      wrapDeezerFetch,
      u8ToBase64,
      base64ToU8,
      detectPlatform,
    };
  }
})(typeof globalThis !== 'undefined' ? globalThis : this);
