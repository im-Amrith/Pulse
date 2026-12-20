'use strict';
// window.pulse: the page's way to talk to the Pulse app (Rust, through Tauri). Every call returns a promise
// that resolves with a value or rejects with an Error whose message the page can show.
(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const call = (channel, ...args) => invoke('pulse_call', { channel, args }).catch(e => { throw new Error(typeof e === 'string' ? e : e?.message || String(e)); });
  const on = channel => fn => { const un = listen(channel, e => fn(e.payload)); return () => un.then(f => f()); };

  // The window only takes the mouse over the island (elsewhere clicks reach the apps below), so the app needs
  // the island's visible outline. The island element fills the window and its shape is a clip-path inset
  // (see shape() in app.js), so the outline is the element's box minus those insets.
  let lastRect = '';
  // "inset(10px 234px 512px round 19px)" -> [top, right, bottom, left], following the CSS shorthand (1 to 4 values)
  const insets = clip => {
    const m = /inset\(([^)]*?)(?:\bround\b[^)]*)?\)/.exec(clip);
    const v = m ? m[1].trim().split(/\s+/).map(parseFloat).filter(Number.isFinite) : [];
    if (!v.length) return [0, 0, 0, 0];
    const [t, r = t, b = t, l = r] = v;
    return [t, r, b, l];
  };
  const sendRect = () => {
    const el = document.getElementById('island');
    if (!el) return;
    const box = el.getBoundingClientRect();
    const [t, r, b, l] = insets(el.style.clipPath || getComputedStyle(el).clipPath || '');
    const rect = [box.left + l, box.top + t, Math.max(0, box.width - l - r), Math.max(0, box.height - t - b)];
    const key = rect.map(Math.round).join(',');
    if (key === lastRect) return;
    lastRect = key;
    call('island:rect', ...rect).catch(() => {});
  };
  const watch = () => {
    const el = document.getElementById('island');
    if (!el) return;
    new MutationObserver(sendRect).observe(el, { attributes: true, attributeFilter: ['style', 'class'] });
    new ResizeObserver(sendRect).observe(el);
    setInterval(sendRect, 500);
    sendRect();
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', watch); else watch();
  // the app noticed the pointer left the window: the same as the page's own mouseleave
  listen('island:pointer-left', () => document.dispatchEvent(new MouseEvent('mouseleave')));

  window.pulse = {
    platform: window.__PULSE_PLATFORM__ || 'win32',
    state: () => call('state'),
    onState: on('state'),
    onOpen: on('island:open'),
    onToggle: on('island:toggle'),
    onBlur: on('island:blur'),
    onAttention: on('island:attention'),
    onFinished: on('island:finished'),
    onCursor: on('cursor'),
    onStats: on('stats'),
    onReminder: on('reminder'),
    onDownload: on('download'),
    onNotice: on('notice'),
    // files dragged over the window from other apps: { type: 'enter' | 'leave' | 'drop', paths }
    onFileDrag: on('file-drag'),
    interactive: v => { sendRect(); return call('island:interactive', Boolean(v)); },
    focus: () => call('island:focus'),

    connect: () => call('claude:connect'),
    disconnect: () => call('claude:disconnect'),
    setModel: m => call('claude:model', m),
    allow: id => call('session:allow', id),
    deny: id => call('session:deny', id),
    answer: (id, answers) => call('session:answer', id, answers),
    plan: (id, approve, feedback) => call('session:plan', id, approve, feedback),
    reply: (id, text) => call('session:reply', id, text),
    dismiss: id => call('session:dismiss', id),
    ack: () => call('session:ack'),
    openFolder: cwd => call('session:openFolder', cwd),
    clearHistory: () => call('history:clear'),

    media: cmd => call('media', cmd),
    copy: text => call('clip:copy', text),
    clearClipboard: () => call('clip:clear'),
    setPrefs: patch => call('prefs:set', patch),
    setLogin: v => call('login:set', v),

    ask: (prompt, screen) => call('ask', { prompt, screen }),
    cancelAsk: () => call('ask:cancel'),

    shelfAdd: paths => call('shelf:add', paths),
    shelfRemove: p => call('shelf:remove', p),
    shelfClear: () => call('shelf:clear'),
    shelfOpen: p => call('shelf:open', p),
    shelfReveal: p => call('shelf:reveal', p),
    shelfDrag: p => { call('shelf:drag', p).catch(() => {}); },
    pinAddPaths: paths => call('pins:add-paths', paths),
    pinPick: kind => call('pins:pick', kind),
    pinAddUrl: (name, url) => call('pins:add-url', name, url),
    pinSet: list => call('pins:set', list),
    pinOpen: id => call('pins:open', id),
    pinIcons: () => call('pins:icons'),
    phoneStart: () => call('phone:start'),
    phoneStop: () => call('phone:stop'),
    openTerms: () => call('app:terms'),
    openUpdate: () => call('app:update'),
    checkUpdate: () => call('app:check-update'),
    quit: () => call('quit'),
  };
})();
