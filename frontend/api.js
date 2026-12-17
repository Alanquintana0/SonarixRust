/* ==========================================================================
   Local API (Settings > Local API): the player's side
   - api-main.js listens on this computer and asks here: what plays, or press a button.
   - Same buttons as the player's own (T, setVol), but nothing pops up when they can't work:
     the caller gets the reason instead.
   ========================================================================== */

// the player can take a command (as ready(), without its messages and windows)
function apiReady() {
  if (YT.on) return !!YT.ready;
  if (typeof spfOn === 'function' && spfOn()) return !!S.deviceId;
  return !!(LS.get('token') && S.deviceId);
}
function apiStatus() {
  const t = S.track, cover = (t?.album?.images || []).find(i => i?.url)?.url;
  return {
    version: APP_VERSION,
    ready: apiReady(),
    state: !t || S.stopped ? 'stopped' : S.paused ? 'paused' : 'playing',
    service: ROW_SVC[t ? svcOfRow(t) : curRow()],
    track: t ? {
      uri: t.uri, title: t.name, artists: (t.artists || []).map(a => a.name), album: t.album?.name || '',
      cover: cover ? new URL(cover, location.href).href : null,
    } : null,
    position_ms: t ? Math.max(0, Math.round(curPos())) : 0,
    duration_ms: t ? Math.round(S.dur || 0) : 0,   // (0: a live station)
    volume: S.vol,
    shuffle: !!S.shuffle,
    repeat: ['off', 'all', 'one'][S.repeat] || 'off',
  };
}
async function apiCommand(command, value) {
  if (command === 'status') return { status: apiStatus() };
  if (command === 'volume') { setVol(value); return {}; }
  if (!apiReady()) return { error: 'player_not_ready' };
  S.activeAt = Date.now();
  const playing = S.track && !S.paused;
  if (command === 'toggle') command = playing ? 'pause' : 'play';
  if (command === 'play') {
    if (playing) return {};   // (T.play would start the song again)
    if (!S.track && !S.cue && !S.pl.length) return { error: 'nothing_to_play' };
    await T.play();
  } else if (command === 'pause') { if (playing) await T.pause(); }
  else if (command === 'stop') await T.stop();
  else if (command === 'next' || command === 'prev') {
    if (!S.track) return { error: 'nothing_to_play' };
    await T[command]();
  }
  return {};
}
window.desktop?.onApiAsk?.(async (id, command, value) => {
  let answer;
  try { answer = await apiCommand(command, value); }
  catch (e) { console.error('[api]', command, e); answer = { error: 'player_error' }; }
  window.desktop.apiAnswer(id, answer);
});

/* Settings > Local API */
const APIS = { on: false, running: false, error: '', url: '', mcp: '' };
async function setApi(fn) {
  Object.assign(APIS, (await window.desktop.api(fn)) || {});
  if (fn === 'copy-token') return showMsg('API TOKEN COPIED', 1500);
  if (fn.startsWith('copy-mcp:')) return showMsg('COPIED, WITH THE TOKEN: PASTE IT IN YOUR AGENT', 2500);
  if (fn === 'new-token') return showMsg('NEW API TOKEN - THE OLD ONE NO LONGER WORKS', 3000);
  if (APIS.error === 'port') return winAlert('The local API could not start: another program already uses its port (8889).', { title: 'LOCAL API' });
  if (APIS.error) return winAlert('The local API could not start.', { title: 'LOCAL API' });
  showMsg(APIS.on ? 'LOCAL API ON' : 'LOCAL API OFF', 2000);
}
const apiItems = () => [
  { label: 'On: programs on this computer that have the token can control Soranix', check: APIS.on, fn: () => setApi('on') },
  { label: 'Off', check: !APIS.on, fn: () => setApi('off') },
  '-',
  { label: 'Copy the address', disabled: !APIS.running, fn: () => copyText(APIS.url, 'ADDRESS') },
  { label: 'Copy the token', disabled: !APIS.running, fn: () => setApi('copy-token') },
  { label: 'Make a new token (the old one stops working)', disabled: !APIS.on, fn: () => setApi('new-token') },
  '-',
  { label: 'MCP, for AI agents (Claude Code, Codex, Copilot...)', disabled: !APIS.running, sub: mcpItems },
];
// what to paste in each agent (main.js copies it: the page never sees the token)
const mcpItems = () => [
  { label: 'Copy the command for Claude Code', fn: () => setApi('copy-mcp:claude') },
  { label: 'Copy the command for GitHub Copilot CLI', fn: () => setApi('copy-mcp:copilot') },
  { label: 'Copy the command for Gemini CLI', fn: () => setApi('copy-mcp:gemini') },
  { label: 'Copy the lines for Codex (in ~/.codex/config.toml)', fn: () => setApi('copy-mcp:codex') },
  { label: 'Copy the JSON for VS Code, Cursor and others', fn: () => setApi('copy-mcp:json') },
  '-',
  { label: 'Copy the MCP address', fn: () => copyText(APIS.mcp, 'ADDRESS') },
];
window.desktop?.api?.('get').then(s => Object.assign(APIS, s || {})).catch(() => {});
