'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const PRELOAD_PATH = path.join(__dirname, '..', 'frontend', 'injected', 'spw-preload.js');
const PRELOAD_SRC = fs.readFileSync(PRELOAD_PATH, 'utf8');

function createHarness(hostname = 'open.spotify.com', fetchImpl) {
  function FakeXHR() {
    this._listeners = {};
  }
  FakeXHR.prototype.open = function () {};
  FakeXHR.prototype.setRequestHeader = function () {};
  FakeXHR.prototype.addEventListener = function (ev, fn) {
    (this._listeners[ev] ||= []).push(fn);
  };
  FakeXHR.prototype.send = function () {};
  FakeXHR.prototype.triggerLoad = function (text) {
    this.responseText = text;
    for (const fn of this._listeners.load || []) fn.call(this);
  };

  const defaultFetch = async () => ({
    ok: true,
    status: 200,
    headers: new Map(),
    json: async () => ({}),
    text: async () => '',
    clone() { return this; },
  });

  const sandbox = {
    location: {
      hostname,
      href: `https://${hostname}/`,
    },
    Navigator: { prototype: {} },
    document: {
      scripts: [],
      getElementById: () => null,
    },
    performance: {
      getEntriesByType: () => [],
    },
    localStorage: {
      getItem: () => null,
      setItem: () => {},
    },
    fetch: fetchImpl || defaultFetch,
    XMLHttpRequest: FakeXHR,
    DOMException: class extends Error {
      constructor(msg, name) {
        super(msg);
        this.name = name;
      }
    },
    Headers: Map,
    Request: class {},
    URL,
    Promise,
    Date,
    setTimeout,
    clearTimeout,
  };
  sandbox.window = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(PRELOAD_SRC, sandbox, { filename: 'spw-preload.js' });
  return sandbox;
}

test('spw-preload skips execution on non-open.spotify.com hosts', () => {
  const sb = createHarness('accounts.spotify.com');
  assert.equal(sb.window.__sxw, undefined);
});

test('spw-preload captures authorization and client-token from /api/token and clienttoken responses', async () => {
  const sb = createHarness('open.spotify.com', async (url) => {
    const payload = url.includes('/api/token')
      ? { accessToken: 'tok_user_123', isAnonymous: false }
      : url.includes('clienttoken')
        ? { granted_token: { token: 'ct_abc_456' } }
        : {};
    return {
      ok: true,
      status: 200,
      clone() {
        return {
          json: async () => payload,
        };
      },
    };
  });

  assert.equal(sb.window.__sxw.status().signedIn, false);
  await sb.window.fetch('https://open.spotify.com/api/token?reason=init');
  await sb.window.fetch('https://clienttoken.spotify.com/v1/clienttoken', { method: 'POST' });
  await new Promise(r => setTimeout(r, 20));

  const st = sb.window.__sxw.status();
  assert.equal(st.signedIn, true);
  assert.equal(st.hasAuth, true);
  assert.equal(st.hasClientToken, true);
  assert.equal(st.isAnonymous, false);
  assert.equal(sb.window.__sxw.h.authorization, 'Bearer tok_user_123');
  assert.equal(sb.window.__sxw.h['client-token'], 'ct_abc_456');
});

test('spw-preload captures headers from fetch (Headers, object, entries) and regional spclient XHR', () => {
  const sb = createHarness('open.spotify.com');

  const hdrs = new Map([
    ['authorization', 'Bearer from_headers_obj'],
    ['client-token', 'ct_from_headers'],
  ]);
  sb.window.fetch('https://api-partner.spotify.com/pathfinder/v2/query', { headers: hdrs });
  assert.equal(sb.window.__sxw.h.authorization, 'Bearer from_headers_obj');
  assert.equal(sb.window.__sxw.h['client-token'], 'ct_from_headers');

  sb.window.fetch('https://api.spotify.com/v1/me', {
    headers: { Authorization: 'Bearer from_plain_obj', 'Client-Token': 'ct_plain' },
  });
  assert.equal(sb.window.__sxw.h.authorization, 'Bearer from_plain_obj');
  assert.equal(sb.window.__sxw.h['client-token'], 'ct_plain');

  sb.window.fetch('https://api.spotify.com/v1/me', {
    headers: [['AUTHORIZATION', 'Bearer from_entries'], ['client-token', 'ct_entries']],
  });
  assert.equal(sb.window.__sxw.h.authorization, 'Bearer from_entries');
  assert.equal(sb.window.__sxw.h['client-token'], 'ct_entries');

  const xhr = new sb.window.XMLHttpRequest();
  xhr.open('GET', 'https://gue1-spclient.spotify.com/connect-state/v1/devices/hobs');
  xhr.setRequestHeader('Authorization', 'Bearer from_regional_xhr');
  assert.equal(sb.window.__sxw.h.authorization, 'Bearer from_regional_xhr');
});

test('spw-preload treats isAnonymous: true as signed out and clears stale authorization', async () => {
  const sb = createHarness('open.spotify.com', async () => ({
    ok: true,
    status: 200,
    clone() {
      return {
        json: async () => ({ accessToken: 'tok_anon', isAnonymous: true }),
      };
    },
  }));

  await sb.window.fetch('https://open.spotify.com/api/token?reason=init');
  await new Promise(r => setTimeout(r, 20));

  const st = sb.window.__sxw.status();
  assert.equal(st.signedIn, false);
  assert.equal(st.isAnonymous, true);
  assert.equal(sb.window.__sxw.h.authorization, undefined);
  assert.equal(await sb.window.__sxw.waitAuth(500), false);
});

test('spw-preload waitAuth resolves true once a non-anonymous token arrives', async () => {
  const sb = createHarness('open.spotify.com', async () => ({
    ok: true,
    status: 200,
    clone() {
      return {
        json: async () => ({ accessToken: 'tok_delayed', isAnonymous: false }),
      };
    },
  }));

  setTimeout(() => {
    sb.window.fetch('https://open.spotify.com/api/token');
  }, 80);

  const ok = await sb.window.__sxw.waitAuth(2000);
  assert.equal(ok, true);
  assert.equal(sb.window.__sxw.status().signedIn, true);
});

test('spw-preload captures headers from fetch(new URL(...))', () => {
  const sb = createHarness('open.spotify.com');
  sb.window.fetch(new URL('https://api-partner.spotify.com/pathfinder/v2/query'), {
    headers: { authorization: 'Bearer from_url_obj', 'client-token': 'ct_url_obj' },
  });
  assert.equal(sb.window.__sxw.h.authorization, 'Bearer from_url_obj');
  assert.equal(sb.window.__sxw.h['client-token'], 'ct_url_obj');
});

test('spw-preload captures authorization, isAnonymous, and client-token from XHR load responses', () => {
  const sb = createHarness('open.spotify.com');

  const xTok = new sb.window.XMLHttpRequest();
  xTok.open('GET', 'https://open.spotify.com/api/token?reason=init');
  xTok.send();
  xTok.triggerLoad(JSON.stringify({ accessToken: 'tok_xhr_123', isAnonymous: false }));

  const xCt = new sb.window.XMLHttpRequest();
  xCt.open('POST', 'https://clienttoken.spotify.com/v1/clienttoken');
  xCt.send();
  xCt.triggerLoad(JSON.stringify({ granted_token: { token: 'ct_xhr_789' } }));

  const st = sb.window.__sxw.status();
  assert.equal(st.signedIn, true);
  assert.equal(st.hasClientToken, true);
  assert.equal(st.isAnonymous, false);
  assert.equal(sb.window.__sxw.h.authorization, 'Bearer tok_xhr_123');
  assert.equal(sb.window.__sxw.h['client-token'], 'ct_xhr_789');

  const xAnon = new sb.window.XMLHttpRequest();
  xAnon.open('GET', 'https://open.spotify.com/get_access_token');
  xAnon.send();
  xAnon.triggerLoad(JSON.stringify({ accessToken: 'tok_xhr_anon', isAnonymous: true }));
  assert.equal(sb.window.__sxw.status().signedIn, false);
  assert.equal(sb.window.__sxw.h.authorization, undefined);
});
