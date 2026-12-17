'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ROOT = path.resolve(__dirname, '..');

function collectInvokes(filePath) {
  const src = fs.readFileSync(filePath, 'utf8');
  const out = new Set();
  for (const m of src.matchAll(/invoke\(\s*['"]([a-zA-Z0-9_]+)['"]/g)) {
    out.add(m[1]);
  }
  return out;
}

test('every invoke() in frontend/tauri-bridge.js and eval-rpc.js exists in commands.rs and generate_handler!', () => {
  const bridgeInvokes = collectInvokes(path.join(ROOT, 'frontend/tauri-bridge.js'));
  const evalInvokes = collectInvokes(path.join(ROOT, 'frontend/injected/eval-rpc.js'));
  const allInvoked = new Set([...bridgeInvokes, ...evalInvokes]);

  assert.ok(allInvoked.size >= 55, `Expected >= 55 invoked commands, got ${allInvoked.size}`);

  const commandsRs = fs.readFileSync(path.join(ROOT, 'src-tauri/src/commands.rs'), 'utf8');
  const defined = new Set();
  for (const m of commandsRs.matchAll(/#\[tauri::command\]\s*(?:pub\s+)?(?:async\s+)?fn\s+([a-zA-Z0-9_]+)\s*\(/g)) {
    defined.add(m[1]);
  }

  const libRs = fs.readFileSync(path.join(ROOT, 'src-tauri/src/lib.rs'), 'utf8');
  const ghMatch = /tauri::generate_handler!\[([^\]]+)\]/s.exec(libRs);
  assert.ok(ghMatch, 'tauri::generate_handler![] not found in lib.rs');
  const registered = new Set(
    ghMatch[1]
      .split(',')
      .map(s => s.trim())
      .filter(Boolean),
  );

  for (const cmd of allInvoked) {
    assert.ok(defined.has(cmd), `Command "${cmd}" invoked in frontend is missing from src-tauri/src/commands.rs`);
    assert.ok(registered.has(cmd), `Command "${cmd}" invoked in frontend is missing from tauri::generate_handler![] in lib.rs`);
  }

  for (const cmd of defined) {
    assert.ok(registered.has(cmd), `Command "${cmd}" defined in commands.rs is not registered in generate_handler![]`);
  }
});

test('all frontend event listeners in tauri-bridge.js have matching Rust emit() calls', () => {
  const bridgeSrc = fs.readFileSync(path.join(ROOT, 'frontend/tauri-bridge.js'), 'utf8');
  const listened = new Set();
  for (const m of bridgeSrc.matchAll(/sub\(\s*['"]([a-zA-Z0-9_-]+)['"]/g)) {
    listened.add(m[1]);
  }
  assert.ok(listened.size >= 10);

  const rustFiles = [
    'src-tauri/src/lib.rs',
    'src-tauri/src/commands.rs',
    'src-tauri/src/windowing.rs',
    'src-tauri/src/webviews.rs',
    'src-tauri/src/tray.rs',
    'src-tauri/src/shortcuts.rs',
  ].map(rel => fs.readFileSync(path.join(ROOT, rel), 'utf8')).join('\n');

  for (const ev of listened) {
    assert.ok(
      rustFiles.includes(`"${ev}"`),
      `Event "${ev}" listened in tauri-bridge.js is never emitted in src-tauri/src/`,
    );
  }
});

test('frontend/index.html loads tauri-bridge.js before desktop check', () => {
  const html = fs.readFileSync(path.join(ROOT, 'frontend/index.html'), 'utf8');
  const bridgeIdx = html.indexOf('<script src="tauri-bridge.js"></script>');
  const checkIdx = html.indexOf('if (window.desktop) document.documentElement.classList.add(\'desktop\')');
  assert.ok(bridgeIdx >= 0, 'tauri-bridge.js tag missing in frontend/index.html');
  assert.ok(checkIdx > bridgeIdx, 'tauri-bridge.js must load before window.desktop check');
});

test('frontend/injected/*.js have no require() calls and parse cleanly as browser JS', () => {
  const dir = path.join(ROOT, 'frontend/injected');
  const files = fs.readdirSync(dir).filter(f => f.endsWith('.js')).sort();
  assert.ok(files.length >= 5);
  for (const f of files) {
    const src = fs.readFileSync(path.join(dir, f), 'utf8');
    assert.ok(!/\brequire\s*\(/.test(src), `Injected script "${f}" must not contain Node require() calls`);
    assert.doesNotThrow(() => new vm.Script(src, { filename: f }), `Injected script "${f}" has invalid syntax`);
  }
});

test('every command in generate_handler![] is allowed in src-tauri/permissions/soranix-app.toml', () => {
  const libRs = fs.readFileSync(path.join(ROOT, 'src-tauri/src/lib.rs'), 'utf8');
  const ghMatch = /tauri::generate_handler!\[([^\]]+)\]/s.exec(libRs);
  assert.ok(ghMatch, 'tauri::generate_handler![] not found in lib.rs');
  const registered = ghMatch[1]
    .split(',')
    .map(s => s.trim())
    .filter(Boolean);

  const permToml = fs.readFileSync(path.join(ROOT, 'src-tauri/permissions/soranix-app.toml'), 'utf8');
  const blockMatch = /identifier = "allow-soranix-commands"[\s\S]*?commands\.allow = \[([\s\S]*?)\]/m.exec(permToml);
  assert.ok(blockMatch, 'allow-soranix-commands permission block not found');
  const allowed = new Set([...blockMatch[1].matchAll(/"([a-zA-Z0-9_]+)"/g)].map(m => m[1]));

  for (const cmd of registered) {
    assert.ok(allowed.has(cmd), `Command "${cmd}" from generate_handler![] missing in allow-soranix-commands`);
  }
});
