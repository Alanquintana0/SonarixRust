'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const {
  createDesktopBridge,
  wrapDeezerFetch,
  installHoverTracking,
  u8ToBase64,
  base64ToU8,
} = require('../frontend/tauri-bridge.js');

const EXPECTED_KEYS = [
  'minimize', 'quit', 'close', 'getDisplays', 'onDisplays', 'platform',
  'setLanguage', 'onLayerShown', 'canSpanDisplays', 'onFullscreenExit',
  'playerRect', 'layerShape', 'openLogin', 'onLoginProblem', 'setBalance',
  'setDuck', 'setOnTop', 'taskbarSong', 'songPopup', 'audioOut', 'startupSound',
  'ytm', 'onYtm', 'sc', 'scapi', 'ndapi', 'pxapi', 'rbapi', 'pdapi', 'tiapi',
  'discord', 'lastfm', 'spotifyEmbed', 'gpu', 'onGpu', 'spw', 'onSpw',
  'setEq', 'audioStats', 'limusicLyrics', 'ytComments', 'ytCommentsMore',
  'ytLikeComment', 'ytDeleteComment', 'ytPostComment', 'ytSubscribe', 'netease',
  'globalKeys', 'api', 'onApiAsk', 'apiAnswer', 'onThumbCmd', 'tray', 'skins',
  'presets', 'resolveLink', 'lrclibPublish', 'dl', 'captureTarget', 'onDl',
  'startLink', 'linkWatch', 'linkNotify', 'spotifyLinks', 'onLink', 'lf',
  'onLf', 'filePath', 'appVersion', 'onUpdate', 'checkUpdate', 'installUpdate',
  'updateManaged', 'updateProgress',
];

test('createDesktopBridge exposes 100% of Electron preload.js desktop API', () => {
  const calls = [];
  const listeners = new Map();
  const desktop = createDesktopBridge({
    platform: 'win32',
    invoke: async (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'skins_call' && args.fn === 'read') {
        return Buffer.from('PK\x03\x04skin').toString('base64');
      }
      if (cmd === 'startup_sound' && args.fn === 'get') {
        return {
          name: 'boot.wav',
          mime: 'audio/wav',
          dataBase64: Buffer.from('RIFF').toString('base64'),
        };
      }
      return { ok: true };
    },
    listen: (ev, cb) => {
      listeners.set(ev, cb);
      return () => listeners.delete(ev);
    },
  });

  for (const key of EXPECTED_KEYS) {
    assert.notEqual(desktop[key], undefined, `missing desktop.${key}`);
  }
  assert.equal(desktop.platform, 'win32');
  assert.equal(desktop.canSpanDisplays, true);

  const macDesktop = createDesktopBridge({
    platform: 'darwin',
    invoke: async () => null,
    listen: () => () => {},
  });
  assert.equal(macDesktop.canSpanDisplays, false);
});

test('binary marshaling for skins and startupSound works symmetrically', async () => {
  const calls = [];
  const desktop = createDesktopBridge({
    platform: 'linux',
    invoke: async (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === 'skins_call' && args.fn === 'read') {
        return u8ToBase64(new Uint8Array([80, 75, 3, 4]));
      }
      if (cmd === 'startup_sound' && args.fn === 'get') {
        return {
          name: 'ding.mp3',
          mime: 'audio/mpeg',
          dataBase64: u8ToBase64(new Uint8Array([1, 2, 3, 4])),
        };
      }
      return 'Classic.wsz';
    },
    listen: () => () => {},
  });

  const readBytes = await desktop.skins('read', 'Classic.wsz');
  assert.ok(readBytes instanceof Uint8Array);
  assert.deepEqual([...readBytes], [80, 75, 3, 4]);

  await desktop.skins('add', 'New.wsz', new Uint8Array([9, 8, 7]));
  const addCall = calls.find(c => c.cmd === 'skins_call' && c.args.fn === 'add');
  assert.deepEqual([...base64ToU8(addCall.args.bytesBase64)], [9, 8, 7]);

  const boot = await desktop.startupSound('get');
  assert.equal(boot.name, 'ding.mp3');
  assert.ok(boot.data instanceof Uint8Array);
  assert.deepEqual([...boot.data], [1, 2, 3, 4]);
});

test('onApiAsk unwraps id/command/value and events unsubscribe cleanly', () => {
  const handlers = {};
  const desktop = createDesktopBridge({
    platform: 'linux',
    invoke: async () => null,
    listen: (ev, cb) => {
      handlers[ev] = cb;
      return () => delete handlers[ev];
    },
  });

  let received = null;
  const unsub = desktop.onApiAsk((id, cmd, val) => {
    received = { id, cmd, val };
  });
  handlers['api-ask']({ id: 7, command: 'volume', value: 40 });
  assert.deepEqual(received, { id: 7, cmd: 'volume', val: 40 });
  unsub();
  assert.equal(handlers['api-ask'], undefined);
});

test('wrapDeezerFetch rewrites api.deezer.com to local proxy', async () => {
  let seenUrl = '';
  const f = wrapDeezerFetch(async url => {
    seenUrl = url;
    return { ok: true };
  });
  await f('https://api.deezer.com/search/artist?limit=10&q=daft');
  assert.equal(
    seenUrl,
    'http://127.0.0.1:8888/proxy/deezer/search/artist?limit=10&q=daft',
  );
  await f('https://api.spotify.com/v1/me');
  assert.equal(seenUrl, 'https://api.spotify.com/v1/me');
});

test('installHoverTracking toggles ui_hover on UI hit and miss', () => {
  const events = [];
  const winListeners = {};
  const docListeners = {};
  const mockWin = {
    location: { origin: 'http://127.0.0.1:8888' },
    addEventListener: (ev, fn) => { winListeners[ev] = fn; },
  };
  const mockDoc = {
    elementFromPoint: x => (x < 100 ? { closest: () => ({}) } : { closest: () => null }),
    addEventListener: (ev, fn) => { docListeners[ev] = fn; },
  };
  installHoverTracking(mockWin, mockDoc, (_cmd, args) => events.push(args.over));

  winListeners.mousemove({ buttons: 0, clientX: 50, clientY: 50 });
  winListeners.mousemove({ buttons: 0, clientX: 50, clientY: 50 }); // unchanged -> no dup
  winListeners.mousemove({ buttons: 0, clientX: 200, clientY: 50 });
  docListeners.mouseleave();

  assert.deepEqual(events, [true, false]);
});

test('Navidrome login exposes Tauri failures as readable errors', async () => {
  for (const [failure, expected] of [
    ['Certificate verification failed', 'Certificate verification failed'],
    [{ message: 'Login denied' }, 'Login denied'],
    [new Error('Connection timed out'), 'Connection timed out'],
    [undefined, 'Navidrome request failed.'],
  ]) {
    const desktop = createDesktopBridge({
      platform: 'linux',
      listen: () => {},
      invoke: async (command, payload) => {
        assert.equal(command, 'ndapi_call');
        assert.equal(payload.fn, 'setLogin');
        throw failure;
      },
    });
    await assert.rejects(desktop.ndapi('setLogin', []), { name: 'Error', message: expected });
  }
});
