'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');
const fs = require('node:fs');
const vm = require('node:vm');

// Exercise the browser handlers without starting the music services.
const app = fs.readFileSync(require.resolve('../frontend/app.js'), 'utf8');
const handlers = ['sliderDrag', 'hDrag'].map(name =>
  app.match(new RegExp('function ' + name + '\\([^]*?\\n}'))[0]
).join('\n');

for (const id of ['seek', 'mseek']) {
  for (const reason of ['pointercancel', 'lostpointercapture']) {
    test(id + ' releases an interrupted drag on ' + reason, () => {
      const S = { seeking: false };
      const hDrag = vm.runInNewContext(handlers + '\nhDrag', { S, thumbOf: () => [100, 0] });
      const el = Object.assign(new EventTarget(), {
        id, setPointerCapture() {}, getBoundingClientRect: () => ({ left: 0, width: 100 }),
      });
      const fire = (type, pointerId, clientX) =>
        el.dispatchEvent(Object.assign(new Event(type), { button: 0, pointerId, clientX }));
      const moves = [], commits = [];
      hDrag(el, f => { S.seeking = true; moves.push(f); }, f => commits.push(f));
      fire('pointerdown', 1, 50);
      fire('pointermove', 2, 80);
      fire('pointerup', 2, 80);
      assert.equal(S.seeking, true);
      fire(reason, 1, 50);
      fire('pointermove', 1, 90);
      fire('pointerup', 1, 90);
      assert.equal(S.seeking, false);
      assert.deepEqual(moves, [0.5]);
      assert.deepEqual(commits, []);
      fire('pointerdown', 3, 20);
      fire('pointermove', 3, 30);
      fire('pointerup', 3, 40);
      assert.deepEqual(moves, [0.5, 0.2, 0.3]);
      assert.deepEqual(commits, [0.4]);
    });
  }
}
