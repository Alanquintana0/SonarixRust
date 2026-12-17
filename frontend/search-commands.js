// Search commands: what you can type in the library's search box to be exact, in every service.
//   artist:"Nas"  album:"Illmatic"  track:"One Love" (or song: / title:)  year:1994  year:1990-1999
// and, only where Spotify itself is asked: genre:"hip hop"  tag:new  tag:hipster  isrc:...  upc:...
// Spotify's Web API knows them. Everywhere else their words are searched and the results are kept
// to what was asked, with no extra requests.
const SEARCHCMD = (() => {
  const ALIAS = { song: 'track', title: 'track' };
  const OWN = ['artist', 'album', 'track', 'year'];   // the ones results can be checked for
  // (after a space or at the start; with a space after the colon only before a quote, so a song
  // called "Love Song: Part 2" is still just words)
  const RE = /(^|\s)(artist|album|track|song|title|year|genre|tag|isrc|upc):(?:\s*["“”]([^"“”]*)["“”]?|([^\s"“”]+))/gi;
  const plain = s => String(s ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
  const years = v => { const m = /^(\d{4})(?:\s*-\s*(\d{4}))?$/.exec(v); return m ? [+m[1], +(m[2] || m[1])].sort((a, b) => a - b) : null; };

  // what was typed: the commands, the other words, and all of it as plain words
  function parse(q) {
    const cmds = []; let rest = String(q || '');
    rest = rest.replace(RE, (all, lead, name, quoted, word) => {
      const v = (quoted ?? word ?? '').trim(), n = name.toLowerCase(), key = ALIAS[n] || n;
      if (!v) return lead;
      if (key === 'year' && !years(v)) return all;
      cmds.push({ name: key, value: v, exact: quoted !== undefined });
      return lead;
    });
    rest = rest.replace(/\s+/g, ' ').trim();
    const named = cmds.filter(c => c.name !== 'year' && c.name !== 'tag').map(c => c.value);
    return { cmds, rest, any: cmds.length > 0, words: [rest, ...named].filter(Boolean).join(' ') || cmds.map(c => c.value).join(' ') };
  }
  // as Spotify's Web API wants it (song: and title: are track: there)
  function forSpotify(q) {
    const p = parse(q);
    return p.any ? [p.rest, ...p.cmds.map(c => `${c.name}:${/^(year|tag|isrc|upc)$/.test(c.name) ? c.value.replace(/\s+/g, '') : `"${c.value}"`}`)].filter(Boolean).join(' ') : String(q || '').trim();
  }
  const has = (text, v) => (' ' + plain(text) + ' ').includes(' ' + plain(v) + ' ');
  const artistsOf = r => (r.type === 'artist' ? [r.name] : r.artists?.length ? r.artists.map(a => a.name) : [r.artist, ...String(r.artist || '').split(/,|&|\bfeat\.?|\bft\.?/i)]).filter(Boolean);
  // what a result says about a command's subject (undefined: nothing)
  const FIELD = {
    artist: r => { const a = artistsOf(r); return a.length ? a : undefined; },
    album: r => (r.type === 'album' ? r.name : r.album?.name ?? r.album) || undefined,
    track: r => (r.type === 'track' ? r.title || r.name : undefined) || undefined,
    year: r => +String(r.year || r.release_date || '').slice(0, 4) || undefined,
  };
  function matches(r, c) {
    const f = FIELD[c.name](r); if (f === undefined) return false;
    if (c.name === 'artist') return f.some(a => (c.exact ? plain(a) === plain(c.value) : has(a, c.value)));
    if (c.name === 'year') { const [from, to] = years(c.value); return f >= from && f <= to; }
    return has(f, c.value);
  }
  // The results that fit. A command the results say nothing about (the year in a list of songs
  // without years) can't be checked: it's left out and named in `unused`.
  function keep(rows, q) {
    const p = typeof q === 'string' ? parse(q) : q, unused = [];
    const use = p.cmds.filter(c => { const ok = OWN.includes(c.name) && (!rows.length || rows.some(r => FIELD[c.name](r) !== undefined)); if (!ok) unused.push(c.name); return ok; });
    return { rows: use.length ? rows.filter(r => use.every(c => matches(r, c))) : rows, unused };
  }
  // only Spotify's Web API can answer these (songs' years aren't in the web player's results)
  const onlyWebApi = (p, albums) => p.cmds.some(c => !OWN.includes(c.name) || (c.name === 'year' && !albums));
  const NOTE = "Some of these commands don't work here, so only their words were searched.";
  return { parse, forSpotify, keep, onlyWebApi, NOTE };
})();
if (typeof module !== 'undefined') module.exports = SEARCHCMD;
