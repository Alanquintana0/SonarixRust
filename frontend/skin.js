/* ---------- Skins: classic Winamp 2 skins (.wsz) ----------
   A .wsz is a ZIP of pictures (BMP) and a few text files. Soranix's player, equalizer and playlist
   copy Winamp 2's layout, so a skin's pictures go straight onto them, at Winamp's own positions
   (the same sprite map Winamp, Webamp and spotifast use). The other windows (library, lyrics,
   queue...) wear the skin's general window frame (gen.bmp) and colours (genex.bmp, pledit.txt),
   as Winamp's own extra windows did; a skin without those keeps Soranix's frame, in its colours.
   Skins live in the Skins folder (main menu > Skins > Open the skins folder), or drop a .wsz on Soranix.
   Loaded before app.js; started from boot (skinStart). */
const SKIN = { on: false, name: '', img: {}, url: {}, cut: {}, colors: {}, vis: [], ready: null };

/* ---- reading a .wsz: ZIP (stored or deflated), names without folders, any case */
async function unzipSkin(buf) {
  const v = new DataView(buf), u8 = new Uint8Array(buf), files = {};
  let e = buf.byteLength - 22;
  while (e >= 0 && v.getUint32(e, true) !== 0x06054b50) e--;
  if (e < 0) throw new Error('not a ZIP file');
  let p = v.getUint32(e + 16, true);
  const n = v.getUint16(e + 10, true);
  for (let i = 0; i < n; i++) {
    if (v.getUint32(p, true) !== 0x02014b50) break;
    const method = v.getUint16(p + 10, true), size = v.getUint32(p + 20, true), nameLen = v.getUint16(p + 28, true);
    const extra = v.getUint16(p + 30, true), comment = v.getUint16(p + 32, true), local = v.getUint32(p + 42, true);
    const name = new TextDecoder().decode(u8.subarray(p + 46, p + 46 + nameLen));
    p += 46 + nameLen + extra + comment;
    if (name.endsWith('/')) continue;
    const start = local + 30 + v.getUint16(local + 26, true) + v.getUint16(local + 28, true);
    const raw = u8.subarray(start, start + size);
    let data;
    if (method === 0) data = raw.slice();
    else if (method === 8) data = new Uint8Array(await new Response(new Blob([raw]).stream().pipeThrough(new DecompressionStream('deflate-raw'))).arrayBuffer());
    else continue;
    files[name.split('/').pop().toLowerCase()] = data;
  }
  return files;
}
const skinText = b => b ? new TextDecoder('latin1').decode(b) : '';
// pledit.txt: [Text] Normal=#00FF00 ...
function skinIni(t) {
  const o = {};
  for (const l of t.split(/\r?\n/)) { const m = /^\s*([A-Za-z]+)\s*=\s*(#?[0-9a-fA-F]{6})/.exec(l); if (m) o[m[1].toLowerCase()] = '#' + m[2].replace('#', ''); }
  return o;
}
// viscolor.txt: 24 lines "r,g,b"
const skinVisColors = t => t.split(/\r?\n/).map(l => (/^\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/.exec(l) || []).slice(1).map(Number)).filter(c => c.length === 3).map(([r, g, b]) => `rgb(${r},${g},${b})`);

/* ---- pictures: every BMP as a URL (whole sheets, used with background-position), plus cut-out
   pieces for the frames that repeat (CSS can't crop one sheet into several layers) */
async function skinLoadImages(files) {
  const img = {}, url = {};
  for (const [n, b] of Object.entries(files)) {
    if (!/\.(bmp|png)$/.test(n)) continue;
    const key = n.replace(/\.(bmp|png)$/, '');
    const blob = new Blob([b], { type: n.endsWith('.png') ? 'image/png' : 'image/bmp' });
    try { img[key] = await createImageBitmap(blob); url[key] = URL.createObjectURL(blob); } catch {}
  }
  return { img, url };
}
function skinCut(bm, x, y, w, h) {
  if (!bm || x + w > bm.width || y + h > bm.height) return '';
  const c = document.createElement('canvas'); c.width = w; c.height = h;
  c.getContext('2d').drawImage(bm, x, y, w, h, 0, 0, w, h);
  return c.toDataURL();
}
function skinPixel(bm, x, y) {
  if (!bm || x >= bm.width || y >= bm.height) return '';
  const c = document.createElement('canvas'); c.width = c.height = 1;
  const g = c.getContext('2d'); g.drawImage(bm, x, y, 1, 1, 0, 0, 1, 1);
  const [r, gg, b] = g.getImageData(0, 0, 1, 1).data;
  return `rgb(${r},${gg},${b})`;
}
// the colours in a part of a skin picture, most common first (["r,g,b", count])
function skinColors(bm, x, y, w, h) {
  if (!bm || x >= bm.width || y >= bm.height) return [];
  w = Math.min(w, bm.width - x); h = Math.min(h, bm.height - y);
  const c = document.createElement('canvas'); c.width = w; c.height = h;
  const g = c.getContext('2d'); g.drawImage(bm, x, y, w, h, 0, 0, w, h);
  const d = g.getImageData(0, 0, w, h).data, n = {};
  for (let i = 0; i < d.length; i += 4) { const k = `${d[i]},${d[i + 1]},${d[i + 2]}`; n[k] = (n[k] || 0) + 1; }
  return Object.entries(n).sort((a, b) => b[1] - a[1]);
}
// the colour of the skin's own LCD letters (text.bmp): in its top row of letters the background is
// the most common colour, the letters the most common of the rest that stands apart from it (not a
// second background shade). Soranix draws the title on main.bmp's display, so it has to read there
// too: if it doesn't, another of text.bmp's colours, or green, white or black, that does.
function skinTextColor(bm, main) {
  const n = skinColors(bm, 0, 0, 155, 6);
  const rgb = ([k]) => `rgb(${k})`, rest = n.slice(1).map(rgb);
  // (no text.bmp, or one without letters: Soranix's green, checked the same way)
  let col = n.length ? rest.find(c => skinContrast(c, rgb(n[0])) >= 2) || rest[0] || '#00e000' : '#00e000';
  const under = skinColors(main, 111, 27, 154, 6)[0];
  if (under && !(skinContrast(col, rgb(under)) >= 2))
    col = [...rest, '#00e000', '#ffffff', '#000000'].find(c => skinContrast(c, rgb(under)) >= 3) || col;
  return col;
}

function skinGreen(color) {
  const [r, g, b] = /^#[0-9a-f]{6}$/i.test(color)
    ? [1, 3, 5].map(i => parseInt(color.slice(i, i + 2), 16))
    : (color.match(/\d+/g) || []).map(Number);
  return g > Math.max(r, b) && g - Math.min(r, b) >= g * 0.25;
}

// how well two colours (#rrggbb or rgb()) stand apart: 1 = the same, 21 = black on white
function skinContrast(a, b) {
  const lum = c => {
    const v = /^#[0-9a-f]{6}/i.test(c) ? [1, 3, 5].map(k => parseInt(c.slice(k, k + 2), 16)) : (String(c).match(/\d+/g) || []).slice(0, 3).map(Number);
    const [R, G, B] = v.map(x => (x /= 255) <= .03928 ? x / 12.92 : ((x + .055) / 1.055) ** 2.4);
    return v.length === 3 ? .2126 * R + .7152 * G + .0722 * B : NaN;
  };
  const x = lum(a), y = lum(b);
  return (Math.max(x, y) + .05) / (Math.min(x, y) + .05);
}
// the search tab you're on (Songs / Artists...): in the skin's selection colour, or in the buttons'
// colours turned round when that is too close to the other tabs' colour; its text one that reads there
function skinTabOn(col) {
  const bg = !col.headBg || skinContrast(col.selBg, col.headBg) >= 1.25 ? col.selBg : col.btnText;
  const text = [col.itemFg, col.headBg, '#ffffff', '#000000'].find(t => t && skinContrast(t, bg) >= 3) || col.itemFg;
  return { tabOnBg: bg, tabOnText: text };
}

/* ---- wearing a skin */
async function skinApply(name) {
  const bytes = await window.desktop.skins('read', name);
  const files = await unzipSkin(bytes.buffer ? bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) : bytes);
  if (!files['main.bmp']) throw new Error('this isn\'t a classic Winamp 2 skin (no main.bmp)');
  skinOff(true);
  const { img, url } = await skinLoadImages(files);
  const pl = skinIni(skinText(files['pledit.txt']));
  const gx = img.genex;
  const col = {
    text: skinTextColor(img.text, img.main) || '#00e000',
    plNormal: pl.normal || '#00ff00', plCurrent: pl.current || '#ffffff', plBg: pl.normalbg || '#000000', plSel: pl.selectedbg || '#0000c6',
    // genex.bmp: the colours of Winamp's general windows (media library) at fixed pixels
    itemBg: skinPixel(gx, 48, 0), itemFg: skinPixel(gx, 50, 0), winBg: skinPixel(gx, 52, 0), btnText: skinPixel(gx, 54, 0),
    winText: skinPixel(gx, 56, 0), divider: skinPixel(gx, 58, 0), selBg: skinPixel(gx, 60, 0), headBg: skinPixel(gx, 62, 0), headText: skinPixel(gx, 64, 0),
    scrollFg: skinPixel(gx, 74, 0), scrollBg: skinPixel(gx, 76, 0),
  };
  // without genex.bmp: the playlist's colours stand in
  if (!gx) Object.assign(col, { itemBg: col.plBg, itemFg: col.plNormal, winBg: col.plBg, btnText: col.plNormal, winText: col.plNormal, divider: col.plNormal, selBg: col.plSel, headBg: col.plBg, headText: col.plNormal, scrollFg: col.plNormal, scrollBg: col.plBg });
  // a skin's button text is meant for its own button picture; Soranix draws buttons in the list
  // header's colour, so text that can't be read on it becomes the header's own text colour (or white / black)
  if (col.headBg && !(skinContrast(col.btnText, col.headBg) >= 3))
    col.btnText = [col.headText, '#ffffff', '#000000'].find(t => t && skinContrast(t, col.headBg) >= 4.5) || col.headText;
  Object.assign(col, skinTabOn(col));
  const eq = img.eqmain;
  col.eqLine = skinPixel(eq, 115, 294 + 9) || '#f0d020';
  const g = img.gen, p = img.pledit;
  const cut = {
    // playlist frame (pledit.bmp): active (top row) and inactive pieces
    plTL: skinCut(p, 0, 0, 25, 20), plTitle: skinCut(p, 26, 0, 100, 20), plTop: skinCut(p, 127, 0, 25, 20), plTR: skinCut(p, 153, 0, 25, 20),
    plTLi: skinCut(p, 0, 21, 25, 20), plTitlei: skinCut(p, 26, 21, 100, 20), plTopi: skinCut(p, 127, 21, 25, 20), plTRi: skinCut(p, 153, 21, 25, 20),
    plL: skinCut(p, 0, 42, 12, 29), plR: skinCut(p, 31, 42, 20, 29), plBL: skinCut(p, 0, 72, 125, 38), plBR: skinCut(p, 126, 72, 150, 38), plB: skinCut(p, 179, 0, 25, 38),
    plThumb: skinCut(p, 52, 53, 8, 18), plThumbOn: skinCut(p, 61, 53, 8, 18),
    // general windows (gen.bmp)
    gTL: skinCut(g, 0, 0, 25, 20), gTLE: skinCut(g, 26, 0, 25, 20), gTC: skinCut(g, 52, 0, 25, 20), gTRE: skinCut(g, 78, 0, 25, 20), gTF: skinCut(g, 104, 0, 25, 20), gTR: skinCut(g, 130, 0, 25, 20),
    gTLi: skinCut(g, 0, 21, 25, 20), gTLEi: skinCut(g, 26, 21, 25, 20), gTCi: skinCut(g, 52, 21, 25, 20), gTREi: skinCut(g, 78, 21, 25, 20), gTFi: skinCut(g, 104, 21, 25, 20), gTRi: skinCut(g, 130, 21, 25, 20),
    gBL: skinCut(g, 0, 42, 125, 14), gBR: skinCut(g, 0, 57, 125, 14), gB: skinCut(g, 127, 72, 25, 14),
    gL: skinCut(g, 127, 42, 11, 29), gR: skinCut(g, 139, 42, 8, 29), gClose: skinCut(g, 148, 42, 9, 9),
  };
  Object.assign(SKIN, { on: true, name, img, url, cut, colors: col, vis: skinVisColors(skinText(files['viscolor.txt'])) });
  const r = document.documentElement.style;
  for (const [k, u] of Object.entries(url)) r.setProperty('--sk-' + k, `url(${u})`);
  for (const [k, u] of Object.entries(cut)) if (u) r.setProperty('--sc-' + k, `url(${u})`);
  // A skin can finish loading before or after service selection. Keep the
  // reference live so that either order gives the same text colour.
  const foregrounds = new Set(['text', 'plNormal', 'itemFg', 'headText', 'winText', 'btnText', 'tabOnText', 'plCurrent']);
  for (const [k, c] of Object.entries(col)) {
    if (!c) continue;
    const accent = foregrounds.has(k) && skinGreen(c);
    r.setProperty('--sk-c-' + k, accent ? `var(--service-color, ${c})` : c);
  }
  let st = $('#skin-css'); if (!st) { st = document.createElement('style'); st.id = 'skin-css'; document.head.appendChild(st); }
  st.textContent = SKIN_CSS;
  document.body.classList.add('skinned');
  document.body.classList.toggle('sk-gen', !!g && !!cut.gTL);
  document.body.classList.toggle('sk-pl', !!p && !!cut.plTL);
  document.body.classList.toggle('sk-eq', !!eq);
  document.body.classList.toggle('sk-ownlogo', !LS.get('skinBadge', false));
  skinRefresh();
  LS.set('skin', name);
  // the lyrics take the skin's colours too (unless another lyrics theme was picked)
  if (typeof setLyricsTheme === 'function') { const t = LS.get('lyrTheme', 'green'); setLyricsTheme(t === 'green' ? 'skin' : t, true); }
  if (typeof setChatTheme === 'function') { const t = LS.get('chatTheme') || LS.get('lyrTheme', 'green'); setChatTheme(t === 'green' ? 'skin' : t, true); }
}
// Settings > Soranix's logo on skins (off: the skin shows its own). Only the picture changes: a
// click in that corner still switches the music service
function setSkinBadge(on) {
  LS.set('skinBadge', on);
  document.body.classList.toggle('sk-ownlogo', SKIN.on && !on);
  showMsg(on ? 'LOGO: SORANIX' : "LOGO: THE SKIN'S OWN", 1500);
}
function skinOff(keepName) {
  if (!SKIN.on && !$('#skin-css')) return;
  for (const u of Object.values(SKIN.url)) URL.revokeObjectURL(u);
  const r = document.documentElement.style;
  for (const k of [...r]) if (k.startsWith('--sk-') || k.startsWith('--sc-')) r.removeProperty(k);
  $('#skin-css')?.remove();
  document.body.classList.remove('skinned', 'sk-gen', 'sk-pl', 'sk-eq', 'sk-ownlogo');
  Object.assign(SKIN, { on: false, name: '', img: {}, url: {}, cut: {}, colors: {}, vis: [] });
  if (typeof setLyricsTheme === 'function' && LS.get('lyrTheme', 'green') === 'skin') setLyricsTheme('skin', true);   // (shows Default)
  if (typeof setChatTheme === 'function' && (LS.get('chatTheme') || LS.get('lyrTheme', 'green')) === 'skin') setChatTheme('skin', true);
  if (!keepName) { LS.set('skin', ''); skinRefresh(); }
}
// redraw what JavaScript draws (sliders, time, EQ curve)
function skinRefresh() {
  lastTimeKey = ''; try { drawTime(); } catch {}
  try { setVol(S.vol, true, true); } catch {}
  try { setBal(LS.get('bal', 0)); } catch {}
  try { eqDraw(); } catch {}
  try { updateSeek?.(); } catch {}
}
// slider backgrounds follow their value, as in Winamp (28 pictures each)
function skinSliders() {
  if (!SKIN.on) return;
  const vol = $('#vol'), bal = $('#bal');
  vol.style.backgroundPosition = `0 ${-15 * Math.round(S.vol / 100 * 27)}px`;
  bal.style.backgroundPosition = `-9px ${-15 * Math.round(Math.abs(LS.get('bal', 0)) / 100 * 27)}px`;
}
function skinEqSliders() {
  if (!SKIN.on) return;
  $$('#eqz-body .vs').forEach(s => {
    const i = +s.dataset.i, v = i < 0 ? EQS.pre : EQS.bands[i], n = Math.max(0, Math.min(27, Math.round((v + 12) / 24 * 27)));
    s.style.backgroundPosition = `${-(13 + (n % 14) * 15)}px ${-(164 + Math.floor(n / 14) * 65)}px`;
  });
}
// the time in the skin's digits (numbers.bmp, or nums_ex.bmp); false = no digits: Soranix's own
function skinTime(c, m, s, lit, minus) {
  const bm = SKIN.img.nums_ex || SKIN.img.numbers; if (!SKIN.on || !bm) return false;
  c.clearRect(0, 0, c.canvas.width, c.canvas.height);
  if (!lit) return true;   // (paused: blinks, like Winamp)
  const str = String(m).padStart(2, '0') + String(s).padStart(2, '0');
  [12, 24, 42, 54].forEach((x, i) => c.drawImage(bm, +str[i] * 9, 0, 9, 13, x, 1, 9, 13));
  if (minus) { if (SKIN.img.nums_ex) c.drawImage(bm, 99, 0, 9, 13, 0, 1, 9, 13); else c.drawImage(bm, 20, 6, 5, 1, 2, 7, 5, 1); }
  return true;
}
// the equalizer's curve, in the skin's colours over its graph
function skinEqCurve(c, W, H, pts) {
  if (!SKIN.on || !SKIN.img.eqmain) return false;
  c.clearRect(0, 0, W, H);
  c.drawImage(SKIN.img.eqmain, 0, 294, 113, 19, 0, 0, W, H);
  // preamp line
  const pre = Math.round((H - 2) * (12 - EQS.pre) / 24 + 1);
  c.drawImage(SKIN.img.eqmain, 0, 314, 113, 1, 0, pre, W, 1);
  for (let x = 0; x < W; x++) {
    let k = 0; while (k < 8 && pts[k + 1][0] < x) k++;
    const [x0, y0] = pts[k], [x1, y1] = pts[k + 1], t = Math.max(0, Math.min(1, (x - x0) / (x1 - x0))), sm = t * t * (3 - 2 * t);
    const yy = Math.max(0, Math.min(H - 1, Math.round(y0 + (y1 - y0) * sm)));
    // each height has its own colour in the skin (eqmain.bmp, a 1-pixel column)
    c.drawImage(SKIN.img.eqmain, 115, 294 + Math.min(18, yy), 1, 1, x, yy, 1, 1);
  }
  return true;
}

/* ---- main menu > Skins, and dropping a .wsz on Soranix */
let SKIN_LIST = [], SKIN_BUILTIN = [];
// the skin Soranix wears until you pick another (one of the skins that come with it)
const SKIN_DEFAULT = 'Classic.wsz';
async function skinItems() {
  try { SKIN_LIST = await window.desktop.skins('list'); } catch { SKIN_LIST = []; }
  try { SKIN_BUILTIN = await window.desktop.skins('builtin'); } catch { SKIN_BUILTIN = []; }
  const item = n => ({ label: n.replace(/\.(wsz|zip)$/i, '').replace(/_/g, ' '), check: SKIN.name === n, fn: () => skinUse(n) });
  const mine = SKIN_LIST.filter(n => !SKIN_BUILTIN.includes(n));
  return [
    { label: 'Soranix (no skin)', check: !SKIN.on, fn: () => { skinOff(); showMsg('SKIN: SORANIX', 1500); } },
    // the classic one and its colours first, then the rest that come with Soranix
    ...SKIN_BUILTIN.filter(n => /^Classic\b/i.test(n)).sort((a, b) => (b === SKIN_DEFAULT) - (a === SKIN_DEFAULT)).map(item),
    ...SKIN_BUILTIN.filter(n => !/^Classic\b/i.test(n)).map(item),
    ...(mine.length ? ['-', ...mine.map(item)] : []),
    '-',
    { label: 'Get skins (Winamp Skin Museum)...', fn: () => window.open('https://skins.webamp.org/', '_blank') },
    { label: 'Load a skin file (.wsz)...', fn: skinPickFile },
    { label: 'Open the skins folder', fn: () => window.desktop.skins('folder') },
    SKIN.on && SKIN_LIST.includes(SKIN.name) && { label: `Remove "${SKIN.name.replace(/\.(wsz|zip)$/i, '')}"...`, fn: skinRemove },
  ].filter(Boolean);
}
async function skinUse(n) {
  try { await skinApply(n); showMsg('SKIN: ' + n.replace(/\.(wsz|zip)$/i, '').replace(/_/g, ' ').toUpperCase(), 2000); }
  catch (e) { skinOff(); winAlert('This skin could not be used: ' + e.message, { title: 'SKIN' }); }
}
async function skinAdd(file) {
  if (!/\.(wsz|zip)$/i.test(file.name)) return showMsg('NOT A SKIN (.WSZ) FILE', 2500);
  try { const n = await window.desktop.skins('add', file.name, new Uint8Array(await file.arrayBuffer())); await skinUse(n); }
  catch (e) { winAlert('This skin could not be added: ' + e.message, { title: 'SKIN' }); }
}
function skinPickFile() {
  const i = document.createElement('input'); i.type = 'file'; i.accept = '.wsz,.zip';
  i.onchange = () => i.files[0] && skinAdd(i.files[0]); i.click();
}
async function skinRemove() {
  const n = SKIN.name; if (!n) return;
  if (!await winConfirm(`Remove the skin "${n}" from Soranix's skins folder?`, { title: 'SKIN', ok: 'Remove' })) return;
  skinOff(); await window.desktop.skins('remove', n).catch(() => {}); showMsg('SKIN REMOVED', 1500);
}
function skinStart() {
  if (!window.desktop?.skins) return;
  // a .wsz dropped on Soranix: installed and worn
  addEventListener('dragover', e => { if ([...(e.dataTransfer?.types || [])].includes('Files')) { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; } });
  addEventListener('drop', e => {
    const f = [...(e.dataTransfer?.files || [])].find(f => /\.(wsz|zip)$/i.test(f.name)); if (!f) return;
    e.preventDefault(); e.stopPropagation(); skinAdd(f);
  }, true);
  // (the windows stay hidden until it's on: no flash of Soranix's own look on start or when
  // switching service, which restarts the page)
  // Soranix wears the Classic skin by default (once for everyone; "Soranix (no skin)" in
  // Skins still takes it off, and that choice stays)
  if (!LS.get('skinDefV1')) { LS.set('skinDefV1', true); if (!LS.get('skin', '')) LS.set('skin', SKIN_DEFAULT); }
  const n = LS.get('skin', ''); if (n) SKIN.ready = skinApply(n).catch(e => { console.warn('skin:', e); window.__skinErr = String(e?.stack || e); skinOff(); });
}

/* ---- the skin's look. Positions are Winamp 2's (the body starts under the 14 px title bar). */
const SKIN_CSS = `
body.skinned .classic .zoom, body.skinned .classic .title, body.skinned .classic .body{image-rendering:pixelated}
/* ===== main window (main.bmp, titlebar.bmp, cbuttons.bmp...) ===== */
body.skinned #w-main:not(.minibar):not(.shaded) .zoom{background:var(--sk-main) 0 0 no-repeat;border:none;box-shadow:none;height:116px}
body.skinned #w-main:not(.minibar) .title{position:relative;padding:0;background:var(--sk-titlebar) -27px 0 no-repeat}
body.skinned #w-main:not(.active):not(.minibar) .title{background-position:-27px -15px}
body.skinned #w-main.shaded .title{background-position:-27px -29px}
body.skinned #w-main:not(.active).shaded .title{background-position:-27px -42px}
body.skinned #w-main:not(.minibar) .title .ridge, body.skinned #w-main:not(.minibar) .title .tname{visibility:hidden}
body.skinned #w-main:not(.minibar) .tbtn{position:absolute;top:3px;background:none;border:none;box-shadow:none;color:transparent}
body.skinned #w-main .tbtn[data-act=menu]{left:6px} body.skinned #w-main .tbtn[data-act=menu]:active{background:var(--sk-titlebar) 0 -9px}
body.skinned #w-main .tbtn[data-act=minimize]{left:244px} body.skinned #w-main .tbtn[data-act=minimize]:active{background:var(--sk-titlebar) -9px -9px}
body.skinned #w-main .tbtn[data-act=shade]{left:254px} body.skinned #w-main .tbtn[data-act=shade]:active{background:var(--sk-titlebar) 0 -27px}
body.skinned #w-main .tbtn[data-act=close]{left:264px} body.skinned #w-main .tbtn[data-act=close]:active{background:var(--sk-titlebar) -18px -9px}
body.skinned #w-main .tbtn[data-act=mini]{left:234px;width:9px;opacity:0}
body.skinned #w-main .main-body{height:102px;background:none}
body.skinned #w-main .lcd{background:none;box-shadow:none;border:none}
body.skinned #w-main .clutter{left:1px;top:0;height:43px;background:var(--sk-titlebar) -304px 0 no-repeat;box-shadow:none;border:none}
body.skinned #w-main .clutter i{color:transparent}
/* each letter at its own spot; lit while it's on (A: always on top, D: double size) or pressed,
   from the skin's lit letters (titlebar.bmp, the staircase under the bar) */
body.skinned #w-main .clutter{display:block}
body.skinned #w-main .clutter i{position:absolute;left:0;width:8px;transform:none!important}
body.skinned #w-main .clutter i[data-cl=o]{top:3px;height:8px} body.skinned #w-main .clutter i[data-cl=a]{top:11px;height:7px}
body.skinned #w-main .clutter i[data-cl=i]{top:18px;height:7px} body.skinned #w-main .clutter i[data-cl=d]{top:25px;height:8px}
body.skinned #w-main .clutter i[data-cl=v]{top:33px;height:7px}
body.skinned #w-main .clutter i[data-cl=o]:active{background:var(--sk-titlebar) -304px -47px}
body.skinned #w-main .clutter i[data-cl=a].on,body.skinned #w-main .clutter i[data-cl=a]:active{background:var(--sk-titlebar) -312px -55px}
body.skinned #w-main .clutter i[data-cl=i]:active{background:var(--sk-titlebar) -320px -62px}
body.skinned #w-main .clutter i[data-cl=d].on,body.skinned #w-main .clutter i[data-cl=d]:active{background:var(--sk-titlebar) -328px -69px}
body.skinned #w-main .clutter i[data-cl=v]:active{background:var(--sk-titlebar) -336px -77px}
body.skinned #w-main .playstate{left:17px;top:6px;width:9px;height:9px;border:none;background:var(--sk-playpaus) 0 0 no-repeat}
body.skinned #w-main .playstate.paused{background-position:-9px 0}
body.skinned #w-main .playstate.stopped{background-position:-18px 0}
body.skinned #w-main .marquee{background:none;box-shadow:none;border:none;color:var(--sk-c-text);top:10px}
body.skinned #w-main .marquee *{color:var(--sk-c-text);fill:var(--sk-c-text)}
body.skinned #w-main .lcdbox{background:none;box-shadow:none;border:none;color:var(--sk-c-text);top:28px}
body.skinned #w-main .lcdbox *{fill:var(--sk-c-text)}
body.skinned #w-main #kbps{left:111px;width:15px;padding:0} body.skinned #w-main #khz{left:156px;width:10px;padding:0}
body.skinned #w-main .lbl{visibility:hidden}
body.skinned #w-main .ind{color:transparent;top:27px;height:12px;background:var(--sk-monoster) no-repeat}
body.skinned #w-main .ind *{visibility:hidden}
body.skinned #w-main #ind-stereo{left:239px;width:29px;background-position:0 -12px} body.skinned #w-main #ind-stereo.on{background-position:0 0}
body.skinned #w-main #ind-mono{left:212px;width:27px;background-position:-29px -12px} body.skinned #w-main #ind-mono.on{background-position:-29px 0}
body.skinned #w-main .hslider{border:none;box-shadow:none}
body.skinned #w-main .hslider::before{display:none}
body.skinned #w-main #vol{left:107px;top:43px;width:68px;height:13px;background:var(--sk-volume) 0 0 no-repeat}
body.skinned #w-main #bal{left:177px;top:43px;width:38px;height:13px;background:var(--sk-balance) -9px 0 no-repeat}
body.skinned #w-main #vol .hthumb{top:1px;border:none;box-shadow:none;background:var(--sk-volume) -15px -422px no-repeat}
body.skinned #w-main #vol .hthumb:active{background-position:0 -422px}
body.skinned #w-main #bal .hthumb{top:1px;border:none;box-shadow:none;background:var(--sk-balance) -15px -422px no-repeat}
body.skinned #w-main #bal .hthumb:active{background-position:0 -422px}
body.skinned #w-main .hthumb::after,body.skinned #w-main .posthumb::after{display:none}
body.skinned #w-main .posbar{left:16px;top:58px;width:248px;height:10px;border:none;box-shadow:none;background:var(--sk-posbar) 0 0 no-repeat}
body.skinned #w-main .posthumb{top:0;height:10px;border:none;box-shadow:none;background:var(--sk-posbar) -248px 0 no-repeat}
body.skinned #w-main .posthumb:active{background-position:-278px 0}
body.skinned #w-main .tb{border:none;box-shadow:none;background:var(--sk-cbuttons) no-repeat}
body.skinned #w-main .tb svg{display:none}
body.skinned #w-main #b-prev{left:16px;top:74px;background-position:0 0} body.skinned #w-main #b-prev:active{background-position:0 -18px}
body.skinned #w-main #b-play{left:39px;top:74px;background-position:-23px 0} body.skinned #w-main #b-play:active{background-position:-23px -18px}
body.skinned #w-main #b-pause{left:62px;top:74px;background-position:-46px 0} body.skinned #w-main #b-pause:active{background-position:-46px -18px}
body.skinned #w-main #b-stop{left:85px;top:74px;background-position:-69px 0} body.skinned #w-main #b-stop:active{background-position:-69px -18px}
body.skinned #w-main #b-next{left:108px;top:74px;width:22px;background-position:-92px 0} body.skinned #w-main #b-next:active{background-position:-92px -18px}
body.skinned #w-main #b-eject{left:136px;top:75px;width:22px;height:16px;background-position:-114px 0} body.skinned #w-main #b-eject:active{background-position:-114px -16px}
body.skinned #w-main .led-btn{border:none;box-shadow:none;padding:0;background:var(--sk-shufrep) no-repeat}
body.skinned #w-main .led-btn > *{visibility:hidden}
body.skinned #w-main #tog-shuf{left:164px;top:75px;width:47px;height:15px;background-position:-28px 0}
body.skinned #w-main #tog-shuf:active{background-position:-28px -15px}
body.skinned #w-main #tog-shuf.on{background-position:-28px -30px} body.skinned #w-main #tog-shuf.on:active{background-position:-28px -45px}
body.skinned #w-main #tog-rep{left:210px;top:75px;width:28px;height:15px;background-position:0 0}
body.skinned #w-main #tog-rep:active{background-position:0 -15px}
body.skinned #w-main #tog-rep.on{background-position:0 -30px} body.skinned #w-main #tog-rep.on:active{background-position:0 -45px}
body.skinned #w-main #tog-eqz{left:219px;top:44px;width:23px;height:12px;background-position:0 -61px}
body.skinned #w-main #tog-eqz:active{background-position:-46px -61px}
body.skinned #w-main #tog-eqz.on{background-position:0 -73px} body.skinned #w-main #tog-eqz.on:active{background-position:-46px -73px}
body.skinned #w-main #tog-pl{left:242px;top:44px;width:23px;height:12px;background-position:-23px -61px}
body.skinned #w-main #tog-pl:active{background-position:-69px -61px}
body.skinned #w-main #tog-pl.on{background-position:-23px -73px} body.skinned #w-main #tog-pl.on:active{background-position:-69px -73px}
/* mini mode: the skin's own windowshade bar (titlebar.bmp 27,29; inactive 27,42), one 14px strip.
   Soranix's mini controls sit on the skin's pictures: song + time in its black display, the five
   small buttons, the position slot (thumb: titlebar.bmp 20,36); the shade button goes back to the
   full player. The volume has no place in it (the mouse wheel still sets it). */
body.skinned #w-main.minibar .zoom{border:none;box-shadow:none;background:none;height:14px}
body.skinned #w-main.minibar .title{position:relative;padding:0;background:var(--sk-titlebar) -27px -29px no-repeat}
body.skinned #w-main.minibar:not(.active) .title{background-position:-27px -42px}
body.skinned #w-main.minibar .title .ridge,body.skinned #w-main.minibar .title .tname{visibility:hidden}
body.skinned #w-main.minibar .tbtn{position:absolute;top:3px;background:none;border:none;box-shadow:none;color:transparent}
body.skinned #w-main.minibar .tbtn[data-act=shade]{display:none}
body.skinned #w-main.minibar .tbtn[data-act=mini]{left:254px;opacity:1}
body.skinned #w-main.minibar .tbtn[data-act=mini]:active{background:var(--sk-titlebar) -9px -27px}
body.skinned #w-main.minibar .mini-body{position:absolute;left:0;top:0;width:275px;height:14px;pointer-events:none}
body.skinned #w-main.minibar .mini-body > *{pointer-events:auto}
body.skinned #w-main.minibar .mini-marq{left:80px;top:3px;width:46px;height:8px;background:none}
body.skinned #w-main.minibar .mini-marq span{top:1px;color:var(--sk-c-text);fill:var(--sk-c-text)}
body.skinned #w-main.minibar .mini-marq span.pxfallback{top:0;font-size:7px;line-height:8px}
body.skinned #w-main.minibar .mini-time{left:128px;top:3px;width:30px;height:8px;padding-top:1px;color:var(--sk-c-text);
  background:var(--sk-titlebar) -125px -32px no-repeat}   /* (a blank piece of the same display, over the skin's own colon) */
body.skinned #w-main.minibar .mini-time *{fill:var(--sk-c-text)}
body.skinned #w-main.minibar .mb{top:2px;height:10px;border:none;background:none}
body.skinned #w-main.minibar .mb svg{display:none}
body.skinned #w-main.minibar .mb:active{background:#fff3}
body.skinned #w-main.minibar .mb[data-m=prev]{left:167px;width:9px} body.skinned #w-main.minibar .mb[data-m=play]{left:177px;width:9px}
body.skinned #w-main.minibar .mb[data-m=pause]{left:187px;width:8px} body.skinned #w-main.minibar .mb[data-m=stop]{left:196px;width:8px}
body.skinned #w-main.minibar .mb[data-m=next]{left:205px;width:9px}
body.skinned #w-main.minibar .mini-vol{display:none}
body.skinned #w-main.minibar .mini-seek{left:226px;top:4px;right:auto;bottom:auto;width:17px;height:7px;background:none}
body.skinned #w-main.minibar .mini-seek i{background:none;min-width:3px}
body.skinned #w-main.minibar .mini-seek i::after{content:"";position:absolute;right:0;top:0;width:3px;height:7px;background:var(--sk-titlebar) -20px -36px no-repeat}
/* (Soranix's own Up Next and Discord buttons are in the library's header, in the skin's colours) */
/* the service badge (click: switch Spotify / YouTube Music / SoundCloud / Local) is the skin's
   own logo, or Soranix's in the service's colour drawn over it (Settings > Soranix's logo on skins) */
body.skinned #w-main .badge{left:247px;top:73px}
body.skinned #w-main .badge::after{display:none}
body.skinned.sk-ownlogo #w-main #acct.badge{background:none!important;filter:none}
/* ===== equalizer (eqmain.bmp) ===== */
body.skinned.sk-eq #w-eqz:not(.shaded) .zoom{background:var(--sk-eqmain) 0 0 no-repeat;border:none;box-shadow:none;height:116px}
body.skinned.sk-eq #w-eqz .title{position:relative;padding:0;background:var(--sk-eqmain) 0 -134px no-repeat}
body.skinned.sk-eq #w-eqz:not(.active) .title{background-position:0 -149px}
body.skinned.sk-eq #w-eqz .title .ridge,body.skinned.sk-eq #w-eqz .title .tname{visibility:hidden}
body.skinned.sk-eq #w-eqz .tbtn{position:absolute;top:3px;background:none;border:none;box-shadow:none;color:transparent}
body.skinned.sk-eq #w-eqz .tbtn[data-act=shade]{left:254px}
body.skinned.sk-eq #w-eqz .tbtn[data-act=close]{left:264px} body.skinned.sk-eq #w-eqz .tbtn[data-act=close]:active{background:var(--sk-eqmain) 0 -125px}
body.skinned.sk-eq #w-eqz .eq-body{background:none}
body.skinned.sk-eq #w-eqz .eqguides,body.skinned.sk-eq #w-eqz .db,body.skinned.sk-eq #w-eqz .eqlbl{visibility:hidden}
body.skinned.sk-eq #w-eqz .led-btn,body.skinned.sk-eq #w-eqz .plain-btn{border:none;box-shadow:none;padding:0;background-color:transparent;background-image:var(--sk-eqmain);background-repeat:no-repeat}
/* (picture and repeat only: each button's own rule below sets where in eqmain.bmp it is) */
body.skinned.sk-eq #w-eqz .led-btn > *,body.skinned.sk-eq #w-eqz .plain-btn > *{visibility:hidden}
body.skinned.sk-eq #eq-on{left:14px;top:4px;width:26px;height:12px;background-position:-10px -119px}
body.skinned.sk-eq #eq-on:active{background-position:-128px -119px}
body.skinned.sk-eq #eq-on.on{background-position:-69px -119px} body.skinned.sk-eq #eq-on.on:active{background-position:-187px -119px}
body.skinned.sk-eq #eq-auto{left:40px;top:4px;width:32px;height:12px;background-position:-36px -119px}
body.skinned.sk-eq #eq-auto:active{background-position:-154px -119px}
body.skinned.sk-eq #eq-auto.on{background-position:-95px -119px} body.skinned.sk-eq #eq-auto.on:active{background-position:-213px -119px}
body.skinned.sk-eq #eq-presets{left:217px;top:4px;width:44px;height:12px;background-position:-224px -164px}
body.skinned.sk-eq #eq-presets:active{background-position:-224px -176px}
body.skinned.sk-eq #eqcv{left:86px;top:3px;border:none;box-shadow:none;background:none}
body.skinned.sk-eq #w-eqz .vs{top:24px;width:14px;height:63px;background:var(--sk-eqmain) -13px -164px no-repeat}
body.skinned.sk-eq #w-eqz .vs::before{display:none}
body.skinned.sk-eq #w-eqz .vthumb{left:1px;width:11px;height:11px;border:none;box-shadow:none;background:var(--sk-eqmain) 0 -164px no-repeat}
body.skinned.sk-eq #w-eqz .vthumb::after{display:none}
body.skinned.sk-eq #w-eqz .vs:active .vthumb{background-position:0 -176px}
/* ===== playlist (pledit.bmp, pledit.txt) ===== */
body.skinned.sk-pl #w-pl .zoom{border:none;box-shadow:none;background:none}
body.skinned.sk-pl #w-pl .title{height:20px;padding:0;position:relative;
  background:var(--sc-plTL) left top no-repeat,var(--sc-plTR) right top no-repeat,var(--sc-plTitle) center top no-repeat,var(--sc-plTop) 0 0 repeat-x}
body.skinned.sk-pl #w-pl:not(.active) .title{background:var(--sc-plTLi) left top no-repeat,var(--sc-plTRi) right top no-repeat,var(--sc-plTitlei) center top no-repeat,var(--sc-plTopi) 0 0 repeat-x}
body.skinned.sk-pl #w-pl .title .ridge,body.skinned.sk-pl #w-pl .title .tname{visibility:hidden}
body.skinned.sk-pl #w-pl .tbtn{position:absolute;top:3px;background:none;border:none;box-shadow:none;color:transparent}
body.skinned.sk-pl #w-pl .tbtn[data-act=shade]{right:12px} body.skinned.sk-pl #w-pl .tbtn[data-act=close]{right:2px}
body.skinned.sk-pl #w-pl .pl-body{padding:0 20px 0 12px;background:var(--sc-plL) left top repeat-y,var(--sc-plR) right top repeat-y}
body.skinned.sk-pl #w-pl .pllist{background:var(--sk-c-plBg);color:var(--sk-c-plNormal);border:none;box-shadow:none;margin-right:-15px;
  scrollbar-color:var(--sk-c-plNormal) transparent}
body.skinned.sk-pl #w-pl .pllist::-webkit-scrollbar{width:8px}
body.skinned.sk-pl #w-pl .pllist::-webkit-scrollbar-track{background:transparent}
body.skinned.sk-pl #w-pl .pllist::-webkit-scrollbar-thumb{background:var(--sc-plThumb) center/8px 18px no-repeat;border:none;min-height:18px}
body.skinned.sk-pl #w-pl .plrow.sel{background:var(--sk-c-plSel)}
body.skinned.sk-pl #w-pl .plrow.cur{color:var(--sk-c-plCurrent)}
body.skinned.sk-pl #w-pl .plempty{color:var(--sk-c-plNormal)}
body.skinned.sk-pl #w-pl .plfoot{position:relative;border:none;margin:0 -20px 0 -12px;padding:0;
  background:var(--sc-plBL) left top no-repeat,var(--sc-plBR) right top no-repeat,var(--sc-plB) 0 0 repeat-x}
body.skinned.sk-pl #w-pl .plfoot > *{position:absolute}
body.skinned.sk-pl #w-pl .pb{border:none;box-shadow:none;background:none;color:transparent;width:22px;height:18px;top:10px}
body.skinned.sk-pl #w-pl .pb *{visibility:hidden}
body.skinned.sk-pl #w-pl .pb:active{background:#fff2}
body.skinned.sk-pl #pl-add{left:14px} body.skinned.sk-pl #pl-rem{left:43px} body.skinned.sk-pl #pl-sel{left:72px} body.skinned.sk-pl #pl-misc{left:101px}
body.skinned.sk-pl #pl-list{right:22px;left:auto}
/* (My lists has no picture in a skin: it's in the List menu) */
body.skinned.sk-pl #pl-my{display:none}
body.skinned.sk-pl #w-pl .plmid{right:0;top:0;width:150px;height:38px}
body.skinned.sk-pl #w-pl .pltime{position:absolute;left:7px;top:10px;color:var(--sk-c-text);background:none;border:none;box-shadow:none;font:7px/6px var(--mono)}
body.skinned.sk-pl #w-pl .mini{position:absolute;left:3px;top:22px;width:60px;height:10px;background:none;border:none}
body.skinned.sk-pl #w-pl .mini span{opacity:0}
body.skinned.sk-pl #plcur{right:40px;left:auto;top:23px;color:var(--sk-c-text);background:none;border:none;box-shadow:none;font:7px/6px var(--mono)}
/* ===== every other window (pop-ups too): the skin's general frame (gen.bmp) and colours (genex.bmp) ===== */
body.skinned.sk-gen :is(.win.lib,.win.dlg),body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .zoom{border:none;box-shadow:0 6px 24px #0008;
  background:var(--sc-gBL) left bottom no-repeat,var(--sc-gBR) right bottom no-repeat,var(--sc-gB) 0 100% repeat-x,
    var(--sc-gL) left top repeat-y,var(--sc-gR) right top repeat-y,var(--sk-c-winBg);padding:0 8px 14px 11px}
body.skinned.sk-gen :is(.win.lib,.win.dlg) > .title,body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .title{height:20px;margin:0 -8px 0 -11px;padding:0 6px 0 25px;position:relative;
  background:var(--sc-gTL) left top no-repeat,var(--sc-gTR) right top no-repeat,var(--sc-gTF) 0 0 repeat-x}
body.skinned.sk-gen :is(.win.lib,.win.dlg):not(.active) > .title,body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz):not(.active) .title{
  background:var(--sc-gTLi) left top no-repeat,var(--sc-gTRi) right top no-repeat,var(--sc-gTFi) 0 0 repeat-x}
body.skinned.sk-gen :is(.win.lib,.win.dlg) > .title .ridge,body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .title .ridge{visibility:hidden}
body.skinned.sk-gen :is(.win.lib,.win.dlg) > .title .tname,body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .title .tname{flex:none;margin:auto;padding:0 25px;color:var(--sk-c-winText);
  background:var(--sc-gTLE) left top no-repeat,var(--sc-gTRE) right top no-repeat,var(--sc-gTC) 0 0 repeat-x;height:20px;line-height:20px;font:bold 8px/20px var(--font)}
body.skinned.sk-gen :is(.win.lib,.win.dlg) > .title .tbtn,body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .title .tbtn{position:absolute;top:4px;background:none;border:none;box-shadow:none;color:transparent;width:9px;height:9px}
body.skinned.sk-gen :is(.win.lib,.win.dlg) > .title .tbtn[data-act=close],body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .title .tbtn[data-act=close]{right:3px}
body.skinned.sk-gen :is(.win.lib,.win.dlg) > .title .tbtn[data-act=close]:active,body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .title .tbtn[data-act=close]:active{background:var(--sc-gClose)}
body.skinned.sk-gen :is(.win.lib,.win.dlg) > .title .tbtn:not([data-act=close]),body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .title .tbtn:not([data-act=close]){right:14px;opacity:.4}
body.skinned.sk-gen .classic:is(#w-eq,#w-qu,#w-vz) .body{background:none}
/* colours inside: lists, tables, buttons, boxes */
body.skinned :is(.win.lib,.win.dlg),body.skinned :is(.win.lib,.win.dlg) .body{color:var(--sk-c-winText)}
body.skinned .tree,body.skinned .tablewrap,body.skinned .treehead,body.skinned .upn-list,body.skinned .lyr-body .lyr-text,body.skinned .chat-body:not([class*="lyrth-"]) .chat-log,body.skinned .chat-body.lyrth-green .chat-log{background:var(--sk-c-itemBg);color:var(--sk-c-itemFg);border-color:var(--sk-c-divider)}
body.skinned .chat-body:not([class*="lyrth-"]) .chat-topic,body.skinned .chat-body.lyrth-green .chat-topic{background:var(--sk-c-headBg);color:var(--sk-c-headText);border-color:var(--sk-c-divider)}
body.skinned .grid{color:var(--sk-c-itemFg)}
body.skinned .grid th{background:var(--sk-c-headBg);color:var(--sk-c-headText);border-color:var(--sk-c-divider)}
body.skinned .grid tr.sel td,body.skinned .tree .node.sel{background:var(--sk-c-selBg);color:var(--sk-c-itemFg)}
body.skinned .tree .node:hover{background:color-mix(in srgb,var(--sk-c-selBg) 40%,transparent)}
body.skinned .tree .grp{color:var(--sk-c-itemFg)}
body.skinned .viewhead,body.skinned .viewhead .sub{color:var(--sk-c-winText)}
body.skinned :is(.win.lib,.win.dlg) .btn,body.skinned .classic:is(#w-eq,#w-qu,#w-vz) .pb{background:var(--sk-c-headBg);color:var(--sk-c-btnText);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .win.lib .tabs .btn.on{background:var(--sk-c-tabOnBg);color:var(--sk-c-tabOnText);border-color:var(--sk-c-tabOnText)}
body.skinned :is(.win.lib,.win.dlg) input{background:var(--sk-c-itemBg);color:var(--sk-c-itemFg);border-color:var(--sk-c-divider)}
body.skinned :is(.win.lib,.win.dlg) ::-webkit-scrollbar-thumb{background:var(--sk-c-scrollFg)}
body.skinned :is(.win.lib,.win.dlg) ::-webkit-scrollbar-track{background:var(--sk-c-scrollBg)}
/* pop-ups (Search lyrics, Edit playlist, messages...): the same frame; their close button is data-x */
body.skinned.sk-gen .win.dlg > .title .tbtn[data-x]{right:3px;opacity:1}
body.skinned.sk-gen .win.dlg > .title .tbtn[data-x]:active{background:var(--sc-gClose)}
body.skinned .win.dlg{background-color:var(--sk-c-winBg);color:var(--sk-c-winText)}
body.skinned .dlg-f,body.skinned .dlg-note,body.skinned .lyrs-for,body.skinned .svc-remember{color:var(--sk-c-winText)}
body.skinned .dlg-msg,body.skinned .lyrs-list{background:var(--sk-c-itemBg);color:var(--sk-c-itemFg);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .win.dlg .btn:not(.yellow){background:var(--sk-c-headBg);color:var(--sk-c-btnText);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .win.dlg .btn:not(.yellow):active{filter:brightness(1.3)}
body.skinned .win.dlg .btn.yellow{background:var(--sk-c-selBg);color:var(--sk-c-itemFg);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .win.dlg .lyru-text{background:var(--sk-c-itemBg);color:var(--sk-c-itemFg);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .win.dlg input:not([type]){background:var(--sk-c-itemBg);color:var(--sk-c-itemFg);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .win.dlg input:not([type]):focus{box-shadow:inset 0 0 0 1px var(--sk-c-selBg)}
body.skinned .lyrs-row{color:var(--sk-c-itemFg);border-bottom-color:color-mix(in srgb,var(--sk-c-divider) 50%,transparent)}
body.skinned .lyrs-row:hover,body.skinned .lyrs-row:focus{background:color-mix(in srgb,var(--sk-c-selBg) 45%,transparent)}
body.skinned .lyrs-row.on{background:var(--sk-c-selBg)}
body.skinned .lyrs-a,body.skinned .lyrs-d,body.skinned .lyrs-k,body.skinned .lyrs-msg{color:color-mix(in srgb,var(--sk-c-itemFg) 75%,var(--sk-c-itemBg))}
body.skinned .lyrs-k.synced{color:var(--sk-c-itemFg)}
body.skinned .lyrs-list::-webkit-scrollbar-thumb,body.skinned .dlg-msg::-webkit-scrollbar-thumb{background:var(--sk-c-scrollFg)}
body.skinned .lyrs-list::-webkit-scrollbar-track,body.skinned .dlg-msg::-webkit-scrollbar-track{background:var(--sk-c-scrollBg)}
body.skinned .lyrs-list,body.skinned .dlg-msg{scrollbar-color:var(--sk-c-scrollFg) var(--sk-c-scrollBg)}
/* About Soranix: tabs and boxes in the skin's colours */
body.skinned .about-tab{background:var(--sk-c-headBg);color:var(--sk-c-btnText);border-color:var(--sk-c-divider)}
body.skinned .about-tab.on{background:var(--sk-c-selBg);color:var(--sk-c-itemFg)}
body.skinned .about-box{background:var(--sk-c-itemBg);color:var(--sk-c-itemFg);border-color:var(--sk-c-divider);box-shadow:none;scrollbar-color:var(--sk-c-scrollFg) var(--sk-c-scrollBg)}
body.skinned .about-box h4,body.skinned .about-ver,body.skinned .about-keys tr.kh td{color:var(--sk-c-winText)}
body.skinned .about-keys td:first-child,body.skinned .about-box code{color:var(--sk-c-itemFg)}
body.skinned .about-date{color:var(--sk-c-winText)}
body.skinned .mdg-status,body.skinned .mdg-row.have .lyrs-t{color:var(--sk-c-winText)}
/* lyrics, Skin theme: the skin's playlist colours (pledit.txt): its background, its normal text,
   the playing line in its "current" colour */
body.skinned .lyrth-skin .lyr-text{background:var(--sk-c-plBg);border-color:#000;scrollbar-color:var(--sk-c-plNormal) var(--sk-c-plBg)}
body.skinned .lyrth-skin .lyr-line{color:var(--sk-c-plNormal);opacity:.7}
body.skinned .lyrth-skin .lyr-line.past{color:var(--sk-c-plNormal);opacity:.4}
body.skinned .lyrth-skin .lyr-line.next{color:var(--sk-c-plNormal);opacity:.9}
body.skinned .lyrth-skin .lyr-line:hover{color:var(--sk-c-plCurrent);opacity:1}
body.skinned .lyrth-skin .lyr-line.on span,body.skinned .lyrth-skin .lyr-line.on.words > span,body.skinned .lyrth-skin .lyr-line.on.words .w,body.skinned .lyrth-skin .lyr-line.on.words .w.ar{
  color:var(--sk-c-plCurrent);background:none;filter:none;text-shadow:0 0 6px color-mix(in srgb,var(--sk-c-plCurrent) 35%,transparent)}
body.skinned .lyrth-skin .lyr-plain{color:var(--sk-c-plNormal)}
body.skinned .lyrth-skin .lyr-msg{color:color-mix(in srgb,var(--sk-c-plNormal) 70%,var(--sk-c-plBg))}
body.skinned .lyr-song{color:var(--sk-c-winText)}
body.skinned .lyr-src{color:color-mix(in srgb,var(--sk-c-winText) 70%,transparent)}
body.skinned .lcdtag{background:var(--sk-c-plBg);color:var(--sk-c-plNormal);box-shadow:none;border-color:#000}
/* Up Next / Discord in the library header: the skin's button colours, its text colour for the light */
body.skinned .th-tog i{background:var(--sk-c-itemBg);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .th-tog.on i{background:var(--sk-c-itemFg);box-shadow:0 0 3px var(--sk-c-itemFg)}
/* Now Playing's Cover art / Lyrics / Video / Comments switches and the download icon: the skin's buttons too */
body.skinned .npbtn{background:var(--sk-c-headBg);color:var(--sk-c-btnText);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .npbtn:active{background:var(--sk-c-selBg)}
body.skinned .npbtn i{background:var(--sk-c-itemBg);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .npbtn.on i{background:var(--sk-c-itemFg);box-shadow:0 0 3px var(--sk-c-itemFg)}
body.skinned .np-dl{background:var(--sk-c-headBg);color:var(--sk-c-btnText);border-color:var(--sk-c-divider);box-shadow:none}
body.skinned .np-dl:hover{color:var(--sk-c-itemFg)}
body.skinned .np-dl:active{background:var(--sk-c-selBg)}
/* MilkDrop fullscreen: no skin frame at the edges, just the picture */
body.skinned .win.mdwin.md-full{background:#000!important;padding:0!important;box-shadow:none!important;border:none!important}
/* the logo's service switch: the skin's window colours (each service keeps its own lit colour) */
body.skinned .svcfly-in{background:var(--sk-c-winBg);border-color:#000;box-shadow:inset 1px 1px 0 var(--sk-c-divider),0 6px 18px #000a}
body.skinned .svcfly-title{color:var(--sk-c-winText)}
body.skinned .svc-toggle{background:var(--sk-c-itemBg);box-shadow:inset 1px 1px 0 #000,1px 1px 0 var(--sk-c-divider)}
body.skinned .svc-toggle span{color:color-mix(in srgb,var(--sk-c-itemFg) 55%,var(--sk-c-itemBg))}
body.skinned .svc-toggle span:hover{color:var(--sk-c-itemFg)}
body.skinned .svc-toggle .knob{background:var(--sk-c-selBg);box-shadow:inset 1px 1px 0 color-mix(in srgb,var(--sk-c-selBg),#fff 30%)}
`;
