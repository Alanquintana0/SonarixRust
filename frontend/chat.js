/* ==========================================================================
   Song comments, IRC style (SoundCloud timed comments + YouTube Music video comments)
   - Window (#w-chat): Now Playing > Chat, or Main menu > Song comments
   - MilkDrop overlay (#md-chat): Settings > Comments on the MilkDrop visualizer (off by default)
   - Strictly read-only, asked once per song (none if skipped within 10 s), kept 1 day in DB.
   ========================================================================== */

const CHAT = {
  key: '',              // current track URI
  svc: '',              // 'sc' | 'ytm' | 'sp'
  raw: null,            // { disabled, timed, items }
  mine: [],             // user's own pinned timed comments for current track
  list: [],             // filtered + scheduled items: { id, showAt, displayTs, user, text, mine? }
  shown: 0,             // count of items from `list` currently rendered in #chat-log
  lastPos: -1,          // last playback pos (ms) to detect seeks
  lastMySec: -1,        // last second displayed in #chat-my-ts
  schedDur: 0,          // song duration (ms) used when scheduling untimed comments
  startedAt: 0,         // Date.now() when this track started
  waitTimer: 0,         // 10 s delay before network fetch
  loadTimer: 0,         // animated "Loading." -> "Loading. ." -> "Loading. . ." timer
  loadStep: 0,
  loading: false,
  atBottom: true,       // auto-scroll unless the user scrolled up
  filter: LS.get('chatFilter', true),
  mdOn: LS.get('mdComments', false),
  mdKey: '',            // last rendered MilkDrop overlay signature
  mdSize: 0,
  mem: new Map(),       // in-memory cache for this session: uri -> data
  ytItems: new Map(),   // id -> comment/reply item for YouTube like actions
  ytPosted: [],         // comments posted by the user in this session (shown at very top only when posted)
};

const CHAT_KEEP = 864e5; // 1 day
const CHAT_DELAY_WIN = 200; // instant feel when Comments window is open (tiny skip debounce)
const CHAT_DELAY_MD = 3000; // short wait when only MilkDrop overlay is active
const CHAT_MAX_LEN = 260;

// Classic IRC nickname colours (dark-bg friendly + paper-theme friendly)
const IRC_COLORS_DARK = [
  '#ff6b6b', '#ffa94d', '#ffd43b', '#69db7c', '#38d9a9', '#4dabf7', '#748ffc', '#da77f2',
  '#f783ac', '#a9e34b', '#66d9e8', '#ff8787', '#ffc078', '#b197fc', '#63e6be', '#74c0fc',
];
const IRC_COLORS_LIGHT = [
  '#b82525', '#b55600', '#8f6b00', '#1f7a32', '#0b7285', '#1864ab', '#364fc7', '#862e9c',
  '#a61e4d', '#5c940d', '#0c8599', '#c92a2a', '#d9480f', '#5f3dc4', '#087f5b', '#1971c2',
];

function chatNickColor(name) {
  let h = 2166136261;
  const s = String(name || '').toLowerCase();
  for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); }
  const light = chatActiveTheme() === 'paper';
  const pal = light ? IRC_COLORS_LIGHT : IRC_COLORS_DARK;
  return pal[(h >>> 0) % pal.length];
}

function chatPadTs(ms) {
  const s = Math.max(0, Math.floor((ms || 0) / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  const p = n => String(n).padStart(2, '0');
  return h ? `${h}:${p(m)}:${p(sec)}` : `${p(m)}:${p(sec)}`;
}

function chatChannelName(t) {
  if (!t) return '#soranix';
  const artist = t.artists?.[0]?.name || '';
  const raw = (artist ? artist + '-' : '') + (t.name || '');
  const slug = raw.toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 48);
  return '#' + (slug || 'music');
}

function chatTrackSvc(t) {
  if (!t?.uri) return '';
  if (t.uri.startsWith('sc:')) return 'sc';
  if (t.uri.startsWith('pd:')) return '';   // (Pandora: no song comments)
  if (t.uri.startsWith('ytm:') || t.uri.startsWith('yt:')) return 'ytm';
  if (typeof YT !== 'undefined' && YT.on) return YT.svc === 'sc' ? 'sc' : 'ytm';
  return 'sp';
}

const CHAT_LOAD_FRAMES = ['Loading.', 'Loading. .', 'Loading. . .'];
function chatStartLoadingAnim() {
  chatStopLoadingAnim();
  CHAT.loadStep = 0;
  const render = () => {
    const label = CHAT_LOAD_FRAMES[CHAT.loadStep % CHAT_LOAD_FRAMES.length];
    CHAT.loadStep++;
    const log = $('#chat-log');
    if (log) {
      let row = $('.chat-loading', log);
      if (!row) {
        row = document.createElement('div');
        row.className = 'chat-line chat-sys chat-loading';
        log.appendChild(row);
      }
      row.textContent = '* ' + label;
      if (CHAT.atBottom) log.scrollTop = log.scrollHeight;
    }
  };
  render();
  CHAT.loadTimer = setInterval(render, 450);
}
function chatStopLoadingAnim() {
  if (CHAT.loadTimer) { clearInterval(CHAT.loadTimer); CHAT.loadTimer = 0; }
  const log = $('#chat-log');
  if (log) $('.chat-loading', log)?.remove();
}

/* Spam filter: removes repeats, emoji/punctuation-only lines, link-only lines, and obvious promo bots */
const CHAT_URL_RE = /https?:\/\/\S+|www\.\S+|\b[a-z0-9-]+\.(?:com|net|org|io|co|me|ly|be|gg|tv|xyz|ru|de|uk)\/\S*/gi;
const CHAT_PROMO_RE = /\b(check out my (profile|page|track|music|beats?|channel|soundcloud|link)|follow\s*(for|4)\s*follow|f4f|sub\s*(for|4)\s*sub|sub4sub|repost\s*(for|4)\s*repost|buy\s+beats|free\s+beats|link\s+in\s+(my\s+)?bio)\b/i;

function chatIsSpam(text, seenNorm) {
  const clean = text.replace(/\s+/g, ' ').trim();
  if (!clean) return true;
  // normalized repeat check
  const norm = clean.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '');
  if (!norm) return true; // only emoji / symbols / punctuation
  if (seenNorm.has(norm)) return true;
  seenNorm.add(norm);
  // link-only check (strip URLs and see if any real text remains)
  const noUrl = clean.replace(CHAT_URL_RE, '').replace(/[^\p{L}\p{N}]+/gu, '');
  if (noUrl.length < 2) return true;
  // obvious promo spam
  if (CHAT_PROMO_RE.test(clean)) return true;
  return false;
}

function chatCut(text) {
  const s = String(text || '').replace(/\r?\n+/g, ' ').replace(/\s{2,}/g, ' ').trim();
  return s.length > CHAT_MAX_LEN ? s.slice(0, CHAT_MAX_LEN - 1).trimEnd() + '\u2026' : s;
}

/* Escape text (links remain plain text, never clickable), and turn timestamps like 2:15 into seek spans for YouTube */
const CHAT_TIME_RE = /\b(\d{1,2}):([0-5]\d)(?::([0-5]\d))?\b/g;
function chatRenderText(text, linkTimes) {
  const safe = esc(chatCut(text));
  if (!linkTimes) return safe;
  const maxMs = (S.dur || S.track?.duration_ms || 7200000) + 1000;
  return safe.replace(CHAT_TIME_RE, (m, a, b, c) => {
    const ms = c != null ? (+a * 3600 + +b * 60 + +c) * 1000 : (+a * 60 + +b) * 1000;
    if (ms < 0 || ms > maxMs) return m;
    return `<span class="chat-jump" data-ms="${ms}" title="Jump to ${m}">${m}</span>`;
  });
}

function chatBuildSchedule(data) {
  const mineOut = (CHAT.mine || []).map(x => ({
    id: x.id, showAt: Math.max(0, +x.ts || 0), displayTs: Math.max(0, +x.ts || 0),
    user: x.user || 'you', text: x.text, mine: true,
  }));
  const seenNorm = new Set();
  const kept = [];
  if (data && Array.isArray(data.items)) {
    for (const x of data.items) {
      const text = String(x.text || '').trim();
      if (!text) continue;
      if (CHAT.filter && chatIsSpam(text, seenNorm)) continue;
      kept.push(x);
    }
  }
  if (!kept.length) return mineOut.sort((a, b) => a.showAt - b.showAt);

  const dur = Math.max(30000, S.dur || S.track?.duration_ms || 180000);
  if (data.timed) {
    // SoundCloud: sort by timestamp; comments without a timestamp are spread gently
    const timed = kept.filter(x => x.ts != null).sort((a, b) => a.ts - b.ts);
    const untimed = kept.filter(x => x.ts == null);
    const out = timed.map(x => ({
      id: x.id, showAt: Math.min(x.ts, dur), displayTs: x.ts, user: x.user || 'listener', text: x.text,
    }));
    if (untimed.length) {
      const step = Math.max(5000, Math.min(15000, Math.floor((dur * 0.88) / untimed.length)));
      untimed.forEach((x, i) => {
        const at = Math.min(dur - 1000, 2000 + i * step);
        out.push({ id: x.id, showAt: at, displayTs: at, user: x.user || 'listener', text: x.text });
      });
    }
    return [...out, ...mineOut].sort((a, b) => a.showAt - b.showAt);
  }

  // YouTube Music: spread all top comments evenly across the song so none get cut off at the end
  CHAT.schedDur = dur;
  const start = 1500;
  const end = Math.max(start + 10000, dur - 4000);
  const span = end - start;
  const step = kept.length > 1 ? Math.min(8000, span / (kept.length - 1)) : 0;
  const out = kept.map((x, i) => {
    const at = Math.round(start + i * step);
    return {
      id: x.id, showAt: at, displayTs: at, user: x.user || 'viewer', text: x.text,
      avatar: x.avatar || '', time: x.time || '', likes: x.likes || '', likesLiked: x.likesLiked || '',
      liked: !!x.liked, likeAction: x.likeAction || '', unlikeAction: x.unlikeAction || '',
      deleteAction: x.deleteAction || '', mine: !!x.mine,
      replies: x.replies || '', replyToken: x.replyToken || '',
    };
  });
  return [...out, ...mineOut].sort((a, b) => a.showAt - b.showAt);
}

function chatAppendSys(text) {
  const log = $('#chat-log'); if (!log) return;
  const div = document.createElement('div');
  div.className = 'chat-line chat-sys';
  div.textContent = '* ' + text;
  log.appendChild(div);
  if (CHAT.atBottom) log.scrollTop = log.scrollHeight;
}

function chatLineHTML(c, linkTimes) {
  const col = chatNickColor(c.user);
  return `<span class="chat-ts">[${chatPadTs(c.displayTs)}]</span>` +
    `<bdi class="chat-nick" dir="auto" style="color:${col}">&lt;${esc(c.user)}&gt;</bdi>` +
    `<bdi class="chat-text" dir="auto">${chatRenderText(c.text, linkTimes)}</bdi>`;
}

function chatAppendComment(c) {
  const log = $('#chat-log'); if (!log) return;
  const div = document.createElement('div');
  div.className = 'chat-line' + (c.mine ? ' chat-mine' : '');
  if (c.mine) div.dataset.mineId = c.id;
  div.innerHTML = chatLineHTML(c, CHAT.svc === 'ytm');
  log.appendChild(div);
  // keep DOM light on huge SoundCloud tracks
  while (log.children.length > 520) log.removeChild(log.firstChild);
  if (CHAT.atBottom) log.scrollTop = log.scrollHeight;
}

function chatSetTopic() {
  const el = $('#chat-topic');
  if (!el) return;
  const t = S.track;
  if (!t || S.stopped) {
    el.textContent = '* Not in a channel';
    return;
  }
  const ch = chatChannelName(t);
  el.textContent = `* Now talking in ${ch}`;
  el.title = `${t.artists?.map(a => a.name).join(', ') || ''} - ${t.name || ''}`;
}

function chatResetLog(withHeader = true) {
  const log = $('#chat-log'); if (!log) return;
  log.innerHTML = '';
  CHAT.shown = 0;
  CHAT.atBottom = true;
  if (!withHeader) return;
  const t = S.track;
  if (!t || S.stopped) {
    chatAppendSys('Play a song on SoundCloud or YouTube Music to see comments.');
    return;
  }
  const ch = chatChannelName(t);
  chatAppendSys(`Now talking in ${ch}`);
  const who = t.artists?.[0]?.name || 'Soranix';
  chatAppendSys(`${who} has joined ${ch} (${t.name})`);
}

function chatYtLikeLabel(c) {
  if (c.liked) {
    if (c.likesLiked) return c.likesLiked;
    const n = parseInt(c.likes, 10);
    return Number.isFinite(n) && String(n) === c.likes ? String(n + 1) : (c.likes || '1');
  }
  return c.likes || '';
}

function chatYtItemHTML(c, isReply = false) {
  if (c.id) CHAT.ytItems.set(c.id, c);
  const initial = esc((c.user || '?').replace(/^@/, '').slice(0, 1).toUpperCase() || '?');
  const ava = c.avatar
    ? `<img class="ytc-ava" src="${esc(c.avatar)}" alt="" loading="lazy">`
    : `<div class="ytc-ava-ph">${initial}</div>`;
  const likeCnt = chatYtLikeLabel(c);
  const likeBtn = c.id && (c.likeAction || c.unlikeAction || !c.mine)
    ? `<button class="ytc-like-btn${c.liked ? ' on' : ''}" data-like-id="${esc(c.id)}" title="${c.liked ? 'Unlike' : 'Like'}">&#x1F44D;${likeCnt ? ` <span class="ytc-like-cnt">${esc(likeCnt)}</span>` : ''}</button>`
    : '';
  const repLabel = c.replies ? (/repl/i.test(c.replies) ? c.replies : `${c.replies} replies`) : (c.replyToken ? 'View replies' : '');
  const repBtn = !isReply && c.replyToken
    ? `<button class="ytc-rep-btn" data-cid="${esc(c.id)}" data-rtok="${esc(c.replyToken)}" data-lbl="${esc(repLabel)}">${esc(repLabel)} &#9662;</button>`
    : (!isReply && repLabel ? `<span class="ytc-rep">${esc(repLabel)}</span>` : '');
  const delBtn = c.mine
    ? `<button class="ytc-del-btn" data-del-id="${esc(c.id)}" title="Delete comment">Delete</button>`
    : '';
  return `<div class="ytc-item${c.mine ? ' chat-mine' : ''}"${c.mine ? ` data-mine-id="${esc(c.id)}"` : ''}>${ava}<div class="ytc-main">` +
    `<div class="ytc-meta"><bdi class="ytc-user" dir="auto">${esc(c.user)}</bdi>` +
    (c.time ? `<span class="ytc-time">${esc(c.time)}</span>` : '') + delBtn + `</div>` +
    `<div class="ytc-text"><bdi dir="auto">${chatRenderText(c.text, true)}</bdi></div>` +
    (likeBtn || repBtn ? `<div class="ytc-stats">${likeBtn}${repBtn}</div>` : '') +
    (!isReply && c.replyToken ? `<div class="ytc-replies" data-rbox="${esc(c.id)}" hidden></div>` : '') +
    `</div></div>`;
}

function chatRelTime(at) {
  if (!at) return 'Just now';
  const s = Math.max(0, Math.floor((Date.now() - at) / 1000));
  if (s < 60) return 'Just now';
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  return `${Math.floor(s / 86400)}d ago`;
}

function chatRenderYouTube(preserveScroll = false) {
  const log = $('#chat-log'); if (!log) return;
  const prevTop = preserveScroll ? log.scrollTop : 0;
  const total = CHAT.raw?.total || (CHAT.list.length ? `${CHAT.list.length} Comments` : 'Comments');
  const ch = CHAT.raw?.channel;
  const subKey = ch?.id ? 'ytSub:' + ch.id : '';
  const isSub = ch?.id ? (LS.get(subKey, null) ?? !!ch.subscribed) : false;
  const chanHtml = ch?.id
    ? `<span class="ytc-chan"><span class="ytc-chan-name" title="${esc(ch.name)}">${esc(ch.name)}</span>` +
      `<button class="btn sm ytc-sub-btn${isSub ? ' on' : ''}" id="ytc-sub">${isSub ? 'Subscribed \u2713' : 'Subscribe'}</button></span>`
    : '';
  const postedRows = (CHAT.ytPosted || []).map(m => ({ id: m.id, user: m.user, text: m.text, time: chatRelTime(m.at), likes: '', replies: '', replyToken: '', avatar: m.avatar || '', deleteAction: m.deleteAction || '', mine: true }));
  const postedIds = new Set(postedRows.map(m => m.id));
  const fetched = CHAT.list.filter(x => !postedIds.has(x.id));
  const fetchedMine = fetched.filter(x => x.mine);
  const fetchedRest = fetched.filter(x => !x.mine);
  const all = [...postedRows, ...fetchedMine, ...fetchedRest];
  const headHtml = `<div class="ytc-head"><span>${esc(total)}</span>${chanHtml}</div>` +
    `<div class="ytc-box"><input class="ytc-in" id="ytc-in" placeholder="Add a comment..." maxlength="500" spellcheck="false" autocomplete="off">` +
    `<button class="btn sm" id="ytc-send">Comment</button></div>` +
    `<div class="chat-line chat-sys ytc-post-status" id="ytc-post-status" hidden></div>`;
  let bodyHtml = '';
  if (CHAT.loading || CHAT.waitTimer) {
    bodyHtml = `<div class="chat-line chat-sys chat-loading">* ${CHAT_LOAD_FRAMES[Math.max(0, CHAT.loadStep - 1) % CHAT_LOAD_FRAMES.length]}</div>`;
  } else if (CHAT.raw?.disabled && !all.length) {
    bodyHtml = `<div class="chat-line chat-sys">* Comments are turned off for this video.</div>`;
  } else if (!all.length) {
    bodyHtml = `<div class="chat-line chat-sys">* No comments on this video yet.</div>`;
  } else {
    bodyHtml = all.map(c => chatYtItemHTML(c, false)).join('');
    if (CHAT.raw?.nextToken) {
      bodyHtml += `<div class="ytc-more-wrap"><button class="btn sm" id="ytc-more">More comments</button></div>`;
    }
  }
  log.innerHTML = headHtml + bodyHtml;
  if (preserveScroll) log.scrollTop = prevTop;

  const yIn = $('#ytc-in'), ySend = $('#ytc-send');
  const submit = () => window.chatSubmitComment(yIn, ySend);
  if (ySend) ySend.onclick = submit;
  if (yIn) yIn.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') { e.preventDefault(); submit(); }
  });

  // Subscribe / Unsubscribe button
  const subBtn = $('#ytc-sub');
  if (subBtn && ch?.id) {
    subBtn.onclick = async () => {
      if (!YT.signedIn) return showMsg('SIGN IN TO YOUTUBE MUSIC TO SUBSCRIBE', 2500);
      const want = !subBtn.classList.contains('on');
      subBtn.disabled = true;
      try {
        await window.desktop.ytSubscribe(ch.id, want, CHAT.raw?.ctx);
        LS.set(subKey, want);
        ch.subscribed = want;
        subBtn.classList.toggle('on', want);
        subBtn.textContent = want ? 'Subscribed \u2713' : 'Subscribe';
        showMsg(want ? `SUBSCRIBED TO ${ch.name.toUpperCase()}` : `UNSUBSCRIBED FROM ${ch.name.toUpperCase()}`, 2000);
      } catch (e) {
        const msg = String(e?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
        showMsg('SUBSCRIBE FAILED: ' + msg.toUpperCase(), 3000);
      } finally { subBtn.disabled = false; }
    };
  }

  // Load more comments button
  const moreBtn = $('#ytc-more');
  if (moreBtn) {
    moreBtn.onclick = async () => {
      if (!CHAT.raw?.nextToken || !window.desktop?.ytCommentsMore) return;
      moreBtn.disabled = true;
      moreBtn.textContent = 'Loading...';
      try {
        const res = await window.desktop.ytCommentsMore(CHAT.raw.ctx, CHAT.raw.nextToken);
        const have = new Set((CHAT.raw.items || []).map(x => x.id));
        const fresh = (res?.items || []).filter(x => !have.has(x.id));
        CHAT.raw.items = [...(CHAT.raw.items || []), ...fresh];
        CHAT.raw.nextToken = res?.nextToken || '';
        CHAT.list = chatBuildSchedule(CHAT.raw);
        CHAT.shown = CHAT.list.length;
        chatRenderYouTube(true);
      } catch {
        moreBtn.disabled = false;
        moreBtn.textContent = 'More comments';
      }
    };
  }

  // Expand / collapse replies on any comment
  $$('.ytc-rep-btn', log).forEach(btn => {
    btn.onclick = async () => {
      const cid = btn.dataset.cid, lbl = btn.dataset.lbl;
      const rbox = $(`[data-rbox="${CSS.escape(cid)}"]`, log);
      if (!rbox) return;
      if (!rbox.hidden) { rbox.hidden = true; btn.innerHTML = `${esc(lbl)} &#9662;`; return; }
      rbox.hidden = false;
      btn.innerHTML = `${esc(lbl)} &#9652;`;
      if (rbox.dataset.loaded) return;
      rbox.innerHTML = '<div class="chat-line chat-sys">* Loading replies...</div>';
      const loadReplies = async (tok, append = false) => {
        try {
          const res = await window.desktop.ytCommentsMore(CHAT.raw?.ctx, tok);
          const html = (res?.items || []).map(r => chatYtItemHTML(r, true)).join('') || (append ? '' : '<div class="chat-line chat-sys">* No replies found.</div>');
          const more = res?.nextToken ? `<div class="ytc-more-wrap"><button class="btn sm ytc-rmore" data-rtok="${esc(res.nextToken)}">More replies</button></div>` : '';
          if (append) {
            $('.ytc-more-wrap', rbox)?.remove();
            rbox.insertAdjacentHTML('beforeend', html + more);
          } else {
            rbox.innerHTML = html + more;
          }
          rbox.dataset.loaded = '1';
          const rm = $('.ytc-rmore', rbox);
          if (rm) rm.onclick = () => { rm.disabled = true; rm.textContent = 'Loading...'; loadReplies(rm.dataset.rtok, true); };
        } catch {
          if (!append) rbox.innerHTML = '<div class="chat-line chat-sys">* Could not load replies.</div>';
        }
      };
      loadReplies(btn.dataset.rtok, false);
    };
  });
}

function chatRebuildToPos(pos) {
  if (CHAT.svc === 'ytm') {
    CHAT.shown = CHAT.list.length;
    chatRenderYouTube();
    return;
  }
  chatResetLog(true);
  if (!CHAT.raw && !CHAT.mine.length) return;
  if (CHAT.raw?.disabled && !CHAT.mine.length) { chatAppendSys('Comments are turned off for this song.'); return; }
  if (!CHAT.list.length) {
    chatAppendSys(CHAT.raw?.items?.length ? 'All comments were filtered out (turn Filter off to see them).' : 'No comments on this song yet.');
    return;
  }
  const log = $('#chat-log');
  const frag = document.createDocumentFragment();
  const linkTimes = CHAT.svc === 'ytm';
  let i = 0;
  while (i < CHAT.list.length && CHAT.list[i].showAt <= pos) {
    const c = CHAT.list[i];
    const div = document.createElement('div');
    div.className = 'chat-line' + (c.mine ? ' chat-mine' : '');
    if (c.mine) div.dataset.mineId = c.id;
    div.innerHTML = chatLineHTML(c, linkTimes);
    frag.appendChild(div);
    i++;
  }
  CHAT.shown = i;
  if (log) {
    log.appendChild(frag);
    if (CHAT.atBottom) log.scrollTop = log.scrollHeight;
  }
  chatSetTopic();
}

function chatApplyData(data) {
  chatStopLoadingAnim();
  CHAT.raw = data;
  CHAT.list = chatBuildSchedule(data);
  CHAT.lastPos = curPos();
  chatRebuildToPos(CHAT.lastPos);
  chatUpdateMdOverlay(true);
}

async function chatFetchNow(t) {
  const key = t.uri, svc = chatTrackSvc(t), id = idOf(key);
  if (!id || (svc !== 'sc' && svc !== 'ytm')) return;
  if (CHAT.mem.has(key)) {
    if (CHAT.key === key) chatApplyData(CHAT.mem.get(key));
    return;
  }
  const dbKey = `${svc}:cmt5:${id}`;
  if (svc === 'sc') {
    try {
      const cached = await DB.get(dbKey);
      if (cached && Date.now() - cached.at < CHAT_KEEP && cached.v) {
        CHAT.mem.set(key, cached.v);
        if (CHAT.key === key) chatApplyData(cached.v);
        return;
      }
    } catch {}
  }

  if (CHAT.key !== key) return;
  CHAT.loading = true;
  if (!CHAT.loadTimer) chatStartLoadingAnim();
  let data = null;
  try {
    if (svc === 'sc' && window.desktop?.scapi) data = await window.desktop.scapi('comments', [id]);
    else if (svc === 'ytm' && window.desktop?.ytComments) data = await window.desktop.ytComments(id);
  } catch { data = null; }
  CHAT.loading = false;
  if (CHAT.key !== key) return;
  chatStopLoadingAnim();
  if (!data) {
    chatAppendSys('Could not load comments right now.');
    chatSetTopic();
    return;
  }
  CHAT.mem.set(key, data);
  if (svc === 'sc') DB.set(dbKey, { at: Date.now(), v: data }).catch(() => {});
  chatApplyData(data);
}

function chatNeedActive() {
  return isShown('chat') || (CHAT.mdOn && isShown('md'));
}

async function chatOnTrack(t) {
  clearTimeout(CHAT.waitTimer);
  CHAT.waitTimer = 0;
  chatStopLoadingAnim();
  CHAT.loading = false;
  CHAT.raw = null;
  CHAT.mine = [];
  CHAT.list = [];
  CHAT.shown = 0;
  CHAT.lastPos = -1;
  CHAT.lastMySec = -1;
  CHAT.mdKey = '';
  CHAT.ytItems.clear();
  CHAT.ytPosted = [];

  if (!t || S.stopped) {
    CHAT.key = ''; CHAT.svc = '';
    chatSetTopic(); chatResetLog(true); chatUpdateMdOverlay(true);
    return;
  }

  CHAT.key = t.uri;
  CHAT.svc = chatTrackSvc(t);
  CHAT.startedAt = Date.now();
  $('#chat-body')?.classList.toggle('chat-yt', CHAT.svc === 'ytm');
  // Load user's own posted comments for this song (SoundCloud pinned + YouTube posted)
  try {
    const [savedMine, savedYt] = await Promise.all([
      DB.get('cmt-mine:' + t.uri),
      CHAT.svc === 'ytm' ? DB.get('yt-posted:' + t.uri) : null,
    ]);
    if (CHAT.key === t.uri) {
      if (Array.isArray(savedMine)) CHAT.mine = savedMine;
      if (Array.isArray(savedYt)) CHAT.ytPosted = savedYt;
    }
  } catch {}
  if (CHAT.key !== t.uri) return;
  CHAT.list = chatBuildSchedule(null);
  chatSetTopic();
  chatRebuildToPos(curPos());
  chatUpdateMdOverlay(true);

  if (CHAT.svc === 'sp') {
    chatAppendSys('Spotify does not have song comments.');
    chatAppendSys('Switch to SoundCloud or YouTube Music to see them.');
    return;
  }

  if (!chatNeedActive()) return;

  // Check memory cache (and 1-day DB cache for SoundCloud; YouTube always fetches fresh on new session)
  const key = t.uri, id = idOf(key);
  if (CHAT.mem.has(key)) { chatApplyData(CHAT.mem.get(key)); return; }
  if (CHAT.svc === 'sc') {
    try {
      const cached = await DB.get(`${CHAT.svc}:cmt5:${id}`);
      if (CHAT.key !== key) return;
      if (cached && Date.now() - cached.at < CHAT_KEEP && cached.v) {
        CHAT.mem.set(key, cached.v);
        chatApplyData(cached.v);
        return;
      }
    } catch {}
  }

  // Fetch almost immediately when the Comments window is open; short delay for background MilkDrop overlay
  const delay = isShown('chat') ? CHAT_DELAY_WIN : CHAT_DELAY_MD;
  const waited = Math.max(curPos(), Date.now() - CHAT.startedAt);
  const left = Math.max(0, delay - waited);
  chatStartLoadingAnim();
  if (left === 0) {
    chatFetchNow(t);
  } else {
    CHAT.waitTimer = setTimeout(() => {
      CHAT.waitTimer = 0;
      if (CHAT.key === key && !S.stopped && chatNeedActive()) chatFetchNow(t);
      else chatStopLoadingAnim();
    }, left);
  }
}

/* MilkDrop IRC comments overlay: shows the last 4 revealed comments at the bottom */
function chatUpdateMdOverlay(force = false) {
  const box = $('#md-chat'), ov = $('#md-overlays');
  if (!box || !ov) return;
  const active = CHAT.mdOn && isShown('md') && !!S.track && !S.stopped && CHAT.svc !== 'sp' && CHAT.shown > 0;
  if (!active) {
    if (box.classList.contains('on')) { box.classList.remove('on'); ov.classList.remove('has-chat'); }
    CHAT.mdKey = '';
    return;
  }
  const h = ov.clientHeight || 300;
  const size = Math.round(Math.max(11, Math.min(22, h / 32)));
  if (size !== CHAT.mdSize) { CHAT.mdSize = size; box.style.setProperty('--md-chat-size', size + 'px'); }

  const start = Math.max(0, CHAT.shown - 4);
  const slice = CHAT.list.slice(start, CHAT.shown);
  const sig = `${CHAT.key}:${start}:${CHAT.shown}`;
  if (!force && sig === CHAT.mdKey) return;
  CHAT.mdKey = sig;

  box.innerHTML = slice.map(c => `<div class="md-chat-line">${chatLineHTML(c, false)}</div>`).join('');
  box.classList.add('on');
  ov.classList.add('has-chat');
}

/* Called from frame() in app.js (~30fps, very cheap) */
function chatTick() {
  const t = S.track && !S.stopped ? S.track : null;
  const wantKey = t ? t.uri : '';
  if (wantKey !== CHAT.key) {
    chatOnTrack(t);
    return;
  }
  if (!t || !chatNeedActive()) {
    chatUpdateMdOverlay();
    return;
  }
  // If the user opened Chat or MilkDrop overlay after the song started, trigger load
  if (!CHAT.raw && !CHAT.loading && !CHAT.waitTimer && CHAT.svc !== 'sp') {
    chatOnTrack(t);
    return;
  }
  // Update the live [mm:ss] timestamp next to the comment input box once per second
  if (isShown('chat')) {
    const posNow = curPos(), sec = Math.floor(posNow / 1000);
    if (sec !== CHAT.lastMySec) {
      CHAT.lastMySec = sec;
      const el = $('#chat-my-ts');
      if (el) el.textContent = `[${chatPadTs(posNow)}]`;
    }
  }
  if (!CHAT.list.length) {
    chatUpdateMdOverlay();
    return;
  }
  // If real song duration arrived after untimed YouTube comments were scheduled, spread again cleanly
  if (CHAT.raw && !CHAT.raw.timed && S.dur > 10000 && Math.abs(S.dur - CHAT.schedDur) > 3000) {
    CHAT.list = chatBuildSchedule(CHAT.raw);
    CHAT.lastPos = curPos();
    chatRebuildToPos(CHAT.lastPos);
    chatUpdateMdOverlay(true);
    return;
  }
  const pos = curPos();
  // Detect backward seek or large forward jump (> 15 s)
  if (CHAT.lastPos >= 0 && (pos < CHAT.lastPos - 1500 || pos > CHAT.lastPos + 15000)) {
    CHAT.lastPos = pos;
    chatRebuildToPos(pos);
    chatUpdateMdOverlay(true);
    return;
  }
  CHAT.lastPos = pos;
  let added = false;
  while (CHAT.shown < CHAT.list.length && CHAT.list[CHAT.shown].showAt <= pos) {
    chatAppendComment(CHAT.list[CHAT.shown]);
    CHAT.shown++;
    added = true;
  }
  if (added) { chatSetTopic(); chatUpdateMdOverlay(); }
}

/* Theme support: reuses Lyrics themes where they fit */
function chatActiveTheme() {
  const k = LS.get('chatTheme') || LS.get('lyrTheme', 'green');
  return k === 'skin' && !SKIN.on ? 'green' : k;
}

function setChatTheme(k, quiet = false) {
  if (!LYR_THEMES.some(([x]) => x === k)) k = 'green';
  LS.set('chatTheme', k);
  const b = $('#chat-body'); if (!b) return;
  const shown = k === 'skin' && !SKIN.on ? 'green' : k;
  for (const [x] of LYR_THEMES) b.classList.toggle('lyrth-' + x, x === shown);
  const btn = $('#chat-theme');
  if (btn) btn.title = 'Comments theme: ' + LYR_THEMES.find(([x]) => x === k)[1] + ' (click to pick another)';
  // Re-render nicknames if switching to/from paper theme (contrast)
  if (CHAT.raw && CHAT.list.length) chatRebuildToPos(curPos());
  if (!quiet) showMsg('COMMENTS THEME: ' + LYR_THEMES.find(([x]) => x === k)[1].toUpperCase(), 1500);
}

function toggleChatWin(on = !isShown('chat')) {
  if (on && !YT.on) return;
  showWin('chat', on);
  $('#np-chat')?.classList.toggle('on', on);
  if (!on) return;
  const w = winEl('chat');
  if (!wasMoved('chat')) placeFree(w); else fitOnScreen(w);
  // If a song is playing and we haven't loaded yet, start now
  if (S.track && !S.stopped && !CHAT.raw && !CHAT.loading && !CHAT.waitTimer) chatOnTrack(S.track);
  else if (CHAT.atBottom) { const log = $('#chat-log'); if (log) log.scrollTop = log.scrollHeight; }
}

function setMdComments(on) {
  CHAT.mdOn = !!on;
  LS.set('mdComments', CHAT.mdOn);
  chatUpdateMdOverlay(true);
  if (CHAT.mdOn && isShown('md') && S.track && !S.stopped && !CHAT.raw && !CHAT.loading && !CHAT.waitTimer) {
    chatOnTrack(S.track);
  }
  showMsg(CHAT.mdOn ? 'COMMENTS ON MILKDROP: ON' : 'COMMENTS ON MILKDROP: OFF', 2000);
}

function setupChat() {
  const log = $('#chat-log');
  if (!log) return;

  // Pause auto-scroll if user scrolls up; resume when scrolled back to bottom
  log.addEventListener('scroll', () => {
    CHAT.atBottom = log.scrollTop + log.clientHeight >= log.scrollHeight - 16;
  });

  // Clickable timestamps in YouTube comments jump to that moment; like buttons toggle like on comments & replies
  log.addEventListener('click', async e => {
    const j = e.target.closest('.chat-jump');
    if (j && S.track && S.player) {
      const ms = +j.dataset.ms;
      if (Number.isFinite(ms)) (typeof seekTo === 'function' ? seekTo(ms) : S.player.seek(ms));
      return;
    }
    const db = e.target.closest('.ytc-del-btn');
    if (db && !db.disabled) {
      const cid = db.dataset.delId;
      const item = CHAT.ytPosted.find(x => x.id === cid) || CHAT.ytItems.get(cid);
      if (!item) return;
      db.disabled = true;
      db.textContent = 'Deleting...';
      try {
        if (item.deleteAction && window.desktop?.ytDeleteComment) {
          await window.desktop.ytDeleteComment(item.deleteAction, CHAT.raw?.ctx);
        }
        CHAT.ytPosted = CHAT.ytPosted.filter(x => x.id !== cid);
        if (CHAT.key) {
          DB.set('yt-posted:' + CHAT.key, CHAT.ytPosted).catch(() => {});
          CHAT.mem.delete(CHAT.key);
        }
        if (CHAT.raw?.items) {
          CHAT.raw.items = CHAT.raw.items.filter(x => x.id !== cid);
          CHAT.list = chatBuildSchedule(CHAT.raw);
        }
        chatRenderYouTube(true);
        showMsg('COMMENT DELETED', 2000);
      } catch (err) {
        db.disabled = false;
        db.textContent = 'Delete';
        const msg = String(err?.message || err).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
        showMsg('DELETE FAILED: ' + msg.toUpperCase(), 2500);
      }
      return;
    }
    const lb = e.target.closest('.ytc-like-btn');
    if (lb && !lb.disabled) {
      if (!YT.signedIn) return showMsg('SIGN IN TO YOUTUBE MUSIC TO LIKE COMMENTS', 2500);
      const cid = lb.dataset.likeId;
      const item = CHAT.ytItems.get(cid);
      if (!item) return;
      const want = !item.liked;
      const action = want ? item.likeAction : item.unlikeAction;
      if (!action) return showMsg('RELOAD COMMENTS TO LIKE THIS', 2500);
      lb.disabled = true;
      item.liked = want;
      const updateBtn = () => {
        lb.classList.toggle('on', item.liked);
        lb.title = item.liked ? 'Unlike' : 'Like';
        const cnt = chatYtLikeLabel(item);
        lb.innerHTML = `&#x1F44D;${cnt ? ` <span class="ytc-like-cnt">${esc(cnt)}</span>` : ''}`;
      };
      updateBtn();
      try {
        await window.desktop.ytLikeComment(action, CHAT.raw?.ctx);
        // Keep raw item in sync so re-renders / cache preserve the liked state
        const rawItem = CHAT.raw?.items?.find(x => x.id === cid);
        if (rawItem) rawItem.liked = item.liked;
      } catch (err) {
        item.liked = !want;
        updateBtn();
        const msg = String(err?.message || err).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
        showMsg('LIKE FAILED: ' + msg.toUpperCase(), 2500);
      } finally { lb.disabled = false; }
    }
  });

  // Right-click one of your own pinned comments -> Delete
  log.addEventListener('contextmenu', e => {
    const row = e.target.closest('.chat-line.chat-mine[data-mine-id]');
    if (!row) return;
    const cid = row.dataset.mineId;
    openMenu(e, [
      ['Delete my comment', () => {
        CHAT.mine = CHAT.mine.filter(x => x.id !== cid);
        if (CHAT.key) DB.set('cmt-mine:' + CHAT.key, CHAT.mine).catch(() => {});
        CHAT.list = chatBuildSchedule(CHAT.raw);
        chatRebuildToPos(curPos());
        chatUpdateMdOverlay(true);
      }],
    ]);
  });

  // IRC / YouTube comment submitter: posts directly to SoundCloud / YouTube (only saved if post succeeds)
  let posting = false;
  window.chatSubmitComment = async (inp, sendBtn) => {
    if (posting || !inp || !S.track || S.stopped || (CHAT.svc !== 'sc' && CHAT.svc !== 'ytm')) return;
    const text = inp.value.trim();
    if (!text) return;
    const ts = Math.max(0, Math.round(curPos()));
    const key = S.track.uri;
    const svc = CHAT.svc;
    const setPostStatus = msg => {
      if (svc === 'ytm') {
        const st = $('#ytc-post-status');
        if (st) { st.textContent = msg ? '* ' + msg : ''; st.hidden = !msg; return; }
      }
      if (msg) chatAppendSys(msg);
    };
    if (!YT.signedIn) {
      setPostStatus(`Sign in to ${svc === 'sc' ? 'SoundCloud' : 'YouTube Music'} to post comments.`);
      return;
    }
    posting = true;
    inp.disabled = true;
    if (sendBtn) sendBtn.disabled = true;
    setPostStatus(`Posting to ${svc === 'sc' ? 'SoundCloud' : 'YouTube'}...`);
    try {
      let postedUser = (YT.acct?.name || S.me?.display_name || 'you').trim();
      let postedAvatar = YT.acct?.avatar || '';
      let postedId = '';
      let postedDel = '';
      if (svc === 'sc' && window.desktop?.scapi) {
        const res = await window.desktop.scapi('postComment', [idOf(key), text, ts]);
        if (res?.user) postedUser = res.user;
      } else if (svc === 'ytm' && window.desktop?.ytPostComment) {
        const res = await window.desktop.ytPostComment(idOf(key), text, ts, CHAT.raw?.ctx);
        if (res?.user) postedUser = res.user;
        if (res?.avatar) postedAvatar = res.avatar;
        if (res?.id) postedId = res.id;
        if (res?.deleteAction) postedDel = res.deleteAction;
      } else {
        throw new Error('posting is not available');
      }
      inp.value = '';
      const entry = { id: postedId || ('m-' + Date.now() + '-' + Math.random().toString(36).slice(2, 6)), ts, at: Date.now(), user: postedUser, avatar: postedAvatar, deleteAction: postedDel, text };
      if (CHAT.key === key) {
        if (svc === 'ytm') {
          CHAT.ytPosted.unshift(entry);
          DB.set('yt-posted:' + key, CHAT.ytPosted).catch(() => {});
          chatRenderYouTube(false);
          const log = $('#chat-log');
          if (log) log.scrollTop = 0;
        } else {
          CHAT.mine.push(entry);
          DB.set('cmt-mine:' + key, CHAT.mine).catch(() => {});
          CHAT.list = chatBuildSchedule(CHAT.raw);
          chatRebuildToPos(Math.max(curPos(), ts));
          chatUpdateMdOverlay(true);
          chatAppendSys(`Posted to SoundCloud at [${chatPadTs(ts)}].`);
        }
      }
      showMsg(svc === 'sc' ? `POSTED AT ${chatPadTs(ts)}` : 'COMMENT POSTED TO YOUTUBE', 2000);
    } catch (e) {
      const msg = String(e?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
      console.log(`[${svc}-comment]`, msg);
      setPostStatus(`Could not post to ${svc === 'sc' ? 'SoundCloud' : 'YouTube'} (${msg}).`);
      showMsg('COULD NOT POST COMMENT', 3000);
    } finally {
      posting = false;
      inp.disabled = false;
      if (sendBtn) sendBtn.disabled = false;
      inp.focus();
    }
  };
  const inp = $('#chat-in'), sendBtn = $('#chat-send');
  if (sendBtn) sendBtn.onclick = () => window.chatSubmitComment(inp, sendBtn);
  if (inp) inp.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') { e.preventDefault(); window.chatSubmitComment(inp, sendBtn); }
  });

  // Now Playing > Chat button
  const npBtn = $('#np-chat');
  if (npBtn) {
    npBtn.onclick = () => toggleChatWin();
    npBtn.classList.toggle('on', isShown('chat'));
  }

  // Filter toggle
  const flt = $('#chat-filter');
  if (flt) {
    flt.classList.toggle('on', CHAT.filter);
    flt.onclick = () => {
      CHAT.filter = !CHAT.filter;
      LS.set('chatFilter', CHAT.filter);
      flt.classList.toggle('on', CHAT.filter);
      if (CHAT.raw) {
        CHAT.list = chatBuildSchedule(CHAT.raw);
        chatRebuildToPos(curPos());
        chatUpdateMdOverlay(true);
      }
      showMsg(CHAT.filter ? 'COMMENTS SPAM FILTER: ON' : 'COMMENTS SPAM FILTER: OFF', 1500);
    };
  }

  // Theme picker (reuses LYR_THEMES)
  const thBtn = $('#chat-theme');
  if (thBtn) {
    thBtn.onclick = () => {
      const r = thBtn.getBoundingClientRect();
      const cur = LS.get('chatTheme') || LS.get('lyrTheme', 'green');
      openMenu({ clientX: r.left, clientY: r.bottom }, LYR_THEMES.filter(([k]) => k !== 'skin' || SKIN.on)
        .map(([k, n]) => ({ label: n, check: cur === k, fn: () => setChatTheme(k) })));
    };
  }
  setChatTheme(LS.get('chatTheme') || LS.get('lyrTheme', 'green'), true);

  // Hide button
  const hideBtn = $('#chat-hide');
  if (hideBtn) hideBtn.onclick = () => toggleChatWin(false);

  // Initial empty state
  chatResetLog(true);
  chatSetTopic();

  // Reopen if it was open last time (YouTube Music / SoundCloud only)
  if (LS.get('shown', {}).chat) {
    winEl('chat').classList.add('hidden');
    S.svcChosen.then(() => { if (YT.on) Promise.race([S.displaysReady, sleep(1500)]).then(() => toggleChatWin(true)); });
  }
}

setupChat();
