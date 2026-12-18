'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const source = name => fs.readFileSync(require.resolve('../frontend/' + name + '.js'), 'utf8');
const app = source('app');
const services = source('ytm');
const fn = (src, name) => src.match(new RegExp('function ' + name + '\\([^]*?\\n}'))[0];

test('switching services replaces the palette and ignores stale logo loads', () => {
  const classes = new Set(), callbacks = {};
  function style() {
    return { setProperty(k, v) { this[k] = v; }, removeProperty(k) { delete this[k]; } };
  }
  const root = style(), logo = { style: style() };
  const classList = {
    toggle: (c, on) => on ? classes.add(c) : classes.delete(c),
    contains: c => classes.has(c),
  };
  const apply = vm.runInNewContext(
    services.slice(services.indexOf('const WEB ='), services.indexOf('const W =')) +
    fn(services, 'applyServiceTheme') + '\napplyServiceTheme', {
      document: { documentElement: { style: root }, body: { classList } },
      $: () => logo, lastTimeKey: 'previous',
      redLogoUrl: (cb, svc) => { callbacks[svc] = cb; },
    });
  const colors = { ytm: '#ff0033', sc: '#ff9f27', nd: '#b07cff', lf: '#4cc9f0',
    px: '#e5a00d', rb: '#2ee6a8', pd: '#4f7bff', ti: '#14d8cc' };
  for (const [svc, color] of Object.entries(colors)) {
    apply(svc);
    assert.equal(root['--service-color'].toLowerCase(), color);
    assert.equal(classes.size, 2);
  }
  callbacks.ti('current');
  callbacks.nd('late');
  assert.equal(logo.style['--service-logo'], 'url(current)');
  apply('spotify');
  assert.equal(classes.size, 0);
  assert.equal(root['--service-color'], undefined);
  assert.equal(logo.style['--service-logo'], undefined);
});

test('skin accent detection accepts Classic palette and preserves neutral text', () => {
  const green = vm.runInNewContext(fn(source('skin'), 'skinGreen') + '\nskinGreen');
  assert.ok(green('rgb(0,226,0)'));
  assert.ok(green('#00FF00'));
  for (const c of ['#ffffff', '#141414', 'rgb(197,201,200)', '#ffa800']) assert.equal(green(c), false);
});

test('idle marquee stays still and resumes scrolling for a long track', () => {
  let writes = 0;
  const S = { marqBase: 'Idle hint', marqT: 0 };
  const box = { clientWidth: 100, removeAttribute(k) { delete this[k]; } };
  const span = { dataset: {}, offsetWidth: 600, style: { set transform(_) { writes++; } } };
  const draw = vm.runInNewContext(fn(app, 'drawMarquee') + '\ndrawMarquee', {
    S, YT: { on: true }, W: () => ({ up: 'NAVIDROME' }), updateBanner: () => null,
    $: selector => selector === '#marquee' ? box : span,
    setPx: (el, value) => { el.dataset.txt = value; },
  });
  for (let t = 0; t < 60000; t += 200) draw(t);
  assert.equal(writes, 1);
  assert.equal(span.dataset.txt, 'NAVIDROME');
  assert.equal(box.title, S.marqBase);
  S.track = {};
  S.marqBase = 'Artist - a long song title';
  draw(60000);
  draw(60200);
  assert.ok(writes > 1);
  assert.equal(box.title, undefined);
});

test('hiding suspends both render loops and showing schedules each only once', () => {
  const frames = new Set(), timers = new Set([10]);
  const MD = { vis: {}, raf: 0 };
  let seq = 0, hidden = false;
  const refresh = vm.runInNewContext(fn(app, 'refreshVisibility') + '\nrefreshVisibility', {
    frameStarted: true, frameTimer: 10, frameRaf: 0, MD, VZ: {}, lastTimeKey: '', visIdle: true,
    unseen: () => hidden, isShown: () => true, frame() {}, mdFrame() {},
    requestAnimationFrame: () => { frames.add(++seq); return seq; },
    cancelAnimationFrame: id => frames.delete(id), clearTimeout: id => timers.delete(id),
  });
  refresh(); refresh();
  assert.equal(frames.size, 2);
  hidden = true;
  refresh();
  assert.equal(frames.size + timers.size, 0);
  hidden = false;
  refresh();
  assert.equal(frames.size, 2);
});
