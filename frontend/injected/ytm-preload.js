// Runs in the hidden YouTube Music window before its pages.
// 1) The window introduces itself as Chrome (see main.js), so Google's sign-in accepts it. Electron
//    differs from real Chrome where Google looks: its brands say only "Chromium" (real Chrome adds
//    "Google Chrome") and window.chrome lacks app / loadTimes / csi. Both are made to match here.
// 2) No ads: YouTube's answer about each song lists the ads to play first (adPlacements,
//    playerAds, adSlots...). Only the web player acts on that list; clients that play the audio
//    themselves, like Limusic, never read it. Here the list is taken out of every answer
//    before the player reads it, so there is nothing to play but the song.
(() => {
  try {
    const ua = navigator.userAgentData, P = ua && Object.getPrototypeOf(ua);
    const major = ua && (ua.brands.find(b => b.brand === 'Chromium') || {}).version;
    if (P && major) {
      const brands = [{ brand: 'Google Chrome', version: major }, { brand: 'Chromium', version: major }, { brand: 'Not_A Brand', version: '24' }];
      Object.defineProperty(P, 'brands', { get: () => brands.map(b => ({ ...b })), configurable: true });
      const high = P.getHighEntropyValues;
      P.getHighEntropyValues = function (hints) {
        return high.call(this, hints).then(v => {
          const out = { ...v };
          if ('brands' in out) out.brands = brands.map(b => ({ ...b }));
          if (out.fullVersionList) {
            const full = (out.fullVersionList.find(b => b.brand === 'Chromium') || {}).version || major + '.0.0.0';
            out.fullVersionList = [{ brand: 'Google Chrome', version: full }, { brand: 'Chromium', version: full }, { brand: 'Not_A Brand', version: '24.0.0.0' }];
          }
          return out;
        });
      };
    }
    const c = window.chrome || (window.chrome = {});
    if (!c.app) c.app = { isInstalled: false, InstallState: { DISABLED: 'disabled', INSTALLED: 'installed', NOT_INSTALLED: 'not_installed' }, RunningState: { CANNOT_RUN: 'cannot_run', READY_TO_RUN: 'ready_to_run', RUNNING: 'running' }, getDetails: () => null, getIsInstalled: () => false };
    const t0 = performance.timeOrigin / 1000;
    if (!c.loadTimes) c.loadTimes = () => ({ requestTime: t0, startLoadTime: t0, commitLoadTime: t0, finishDocumentLoadTime: 0, finishLoadTime: 0, firstPaintTime: 0, firstPaintAfterLoadTime: 0, navigationType: 'Other', wasFetchedViaSpdy: true, wasNpnNegotiated: true, npnNegotiatedProtocol: 'h2', wasAlternateProtocolAvailable: false, connectionInfo: 'h2' });
    if (!c.csi) c.csi = () => ({ startE: Math.round(performance.timeOrigin), onloadT: Date.now(), pageT: performance.now(), tran: 15 });
  } catch (e) {}
  try {
    Object.defineProperty(document, 'hidden', { get: () => false, configurable: true });
    Object.defineProperty(document, 'visibilityState', { get: () => 'visible', configurable: true });
  } catch (e) {}
  // YouTube pauses after a long time without clicks or keys on its page ("Video paused. Continue
  // watching?"), and nobody clicks this hidden page: it's told someone was just here, every 30 s
  setInterval(() => { try { window._lact = Date.now(); } catch (e) {} }, 30000);
  const AD_KEYS = ['adPlacements', 'playerAds', 'adSlots', 'adBreakHeartbeatParams', 'adBreakParams'];
  window.__sxAdsRemoved = 0;
  const prune = o => {
    if (!o || typeof o !== 'object') return o;
    for (const k of AD_KEYS) if (k in o) { delete o[k]; window.__sxAdsRemoved++; }
    if (o.playerResponse) prune(o.playerResponse);
    if (Array.isArray(o)) for (const x of o) if (x && typeof x === 'object' && (x.playerResponse || x.adPlacements)) prune(x);
    return o;
  };
  const parse = JSON.parse;
  JSON.parse = function (...a) { return prune(parse.apply(this, a)); };
  const json = Response.prototype.json;
  Response.prototype.json = async function (...a) { return prune(await json.apply(this, a)); };
  let first;
  try { Object.defineProperty(window, 'ytInitialPlayerResponse', { configurable: true, get: () => first, set: v => { first = prune(v); } }); } catch (e) {}
})();
