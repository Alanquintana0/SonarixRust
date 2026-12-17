/* Soranix: what kind of service each one is, for whatever shows them outside the player's own
   windows (remote.js: the car with Android Auto, later the local API).
   kind: ondemand (songs and lists you pick), library (your own music: a server or files), live
   (radio stations, live), stations (Pandora: stations that pick the songs).
   buttons: the now-playing buttons of its own, most important first (a small car screen shows
   the first two, a large one more). liked: its own "liked" list's name.
   Loaded before remote.js; also used by Node (the tests). */
(function (root) {
  const SERVICES = {
    spotify: { name: 'Spotify', kind: 'ondemand', liked: 'Liked Songs', buttons: ['favorite', 'shuffle', 'like', 'repeat'] },
    ytm: { name: 'YouTube Music', kind: 'ondemand', liked: 'Liked music', buttons: ['favorite', 'shuffle', 'like', 'repeat'] },
    sc: { name: 'SoundCloud', kind: 'ondemand', liked: 'Likes', buttons: ['favorite', 'shuffle', 'like', 'repeat'] },
    lf: { name: 'Local player', kind: 'library', liked: 'All songs', buttons: ['favorite', 'shuffle', 'repeat', 'like'] },
    nd: { name: 'Navidrome', kind: 'library', liked: 'Starred songs', buttons: ['favorite', 'shuffle', 'like', 'repeat'] },
    px: { name: 'Plex', kind: 'library', liked: 'Top rated songs', buttons: ['favorite', 'shuffle', 'like', 'repeat'] },
    rb: { name: 'Radio', kind: 'live', liked: 'Favorite stations', buttons: ['favorite', 'like'] },
    ti: { name: 'TuneIn', kind: 'live', liked: 'Favorite stations', buttons: ['favorite', 'like', 'back15', 'forward30'] },
    pd: { name: 'Pandora', kind: 'stations', liked: 'Shuffle (all stations)', buttons: ['thumbsUp', 'thumbsDown', 'favorite', 'tired'] },
  };
  const serviceInfo = key => (Object.hasOwn(SERVICES, key) ? SERVICES[key] : null);
  if (typeof module === 'object' && module.exports) module.exports = { SERVICES, serviceInfo };
  else root.SxServices = { SERVICES, serviceInfo };
})(typeof window !== 'undefined' ? window : globalThis);
