(() => {
  if (!window.__sxErrors) {
    const errs = (window.__sxErrors = []);
    const push = (kind, msg) => {
      try {
        errs.push(`[${kind}] ${String(msg || '').slice(0, 500)}`);
        if (errs.length > 40) errs.splice(0, errs.length - 40);
      } catch {}
    };
    window.addEventListener('error', e => {
      push('error', `${e.message || e.type} (${e.filename || ''}:${e.lineno || 0})`);
    });
    window.addEventListener('unhandledrejection', e => {
      const r = e.reason;
      push('unhandledrejection', (r && (r.stack || r.message)) || r);
    });
    for (const level of ['error', 'warn']) {
      const orig = console[level];
      if (typeof orig === 'function') {
        console[level] = function (...args) {
          try {
            push(level, args.map(a => (typeof a === 'string' ? a : JSON.stringify(a))).join(' '));
          } catch {}
          return orig.apply(this, args);
        };
      }
    }
  }
  if (window.__sxEvalRpc) return;
  async function sendResult(payload) {
    const tauri = window.__TAURI_INTERNALS__;
    if (!tauri || typeof tauri.invoke !== 'function') {
      console.warn('[eval-rpc] __TAURI_INTERNALS__ missing');
      return;
    }
    try {
      await tauri.invoke('webview_eval_result', payload);
    } catch (err) {
      console.error('[eval-rpc]', err);
    }
  }
  window.__sxEvalRpc = async function (id, fn) {
    try {
      const value = await fn();
      await sendResult({
        id,
        ok: true,
        value: value === undefined ? null : value,
        error: null,
      });
    } catch (e) {
      await sendResult({
        id,
        ok: false,
        value: null,
        error: String((e && e.message) || e || 'eval failed'),
      });
    }
  };
})();
