'use strict';

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const ROW = 30;

const S = {
  collection: null,      // { path, name, track_count, tree }
  expanded: new Set(),
  playlistId: null,      // '' = all tracks, null = none
  playlistKind: null,    // 'all' | 'playlist' | 'smartlist'
  playlistName: '',
  rows: [],              // all rows of the current list
  view: [],              // indices into rows after filtering
  sel: -1,               // selected index into rows
  details: null,
  search: null,          // { q, key, token }
  searchToken: 0,
  coverUrl: null,
  undoable: false,
};

// ---------------------------------------------------------------- utilities

function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

let toastTimer;
function toast(text, { error = false, action = null, onAction = null, ms = 3200 } = {}) {
  const t = $('toast');
  $('toastText').textContent = text;
  t.classList.toggle('error', error);
  const a = $('toastAction');
  a.hidden = !action;
  a.textContent = action || '';
  a.onclick = action ? () => { hideToast(); onAction && onAction(); } : null;
  t.hidden = false;
  t.style.animation = 'none'; void t.offsetWidth; t.style.animation = '';
  clearTimeout(toastTimer);
  toastTimer = setTimeout(hideToast, action ? Math.max(ms, 6000) : ms);
}
function hideToast() { $('toast').hidden = true; }

function errText(e) { return typeof e === 'string' ? e : (e && e.message) || String(e); }

async function call(cmd, args, opts) {
  try {
    return await invoke(cmd, args, opts);
  } catch (e) {
    toast(errText(e), { error: true, ms: 5000 });
    throw e;
  }
}

function displayName(r) {
  if (!r) return '';
  if (r.artist && r.title) return `${r.artist} - ${r.title}`;
  return r.artist || r.title || '(untitled)';
}

// ---------------------------------------------------------------- theme

$('btnTheme').onclick = () => {
  const t = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
  document.documentElement.dataset.theme = t;
  localStorage.setItem('meta-theme', t);
};

// ---------------------------------------------------------------- opening

function showScreen(which) {
  $('welcome').hidden = which !== 'welcome';
  $('columns').hidden = which !== 'app';
}

async function openPath(path) {
  if (!path) return;
  $('loading').hidden = false;
  try {
    const info = await invoke('open_collection', { path });
    S.collection = info;
    S.expanded = new Set();
    collectFolders(info.tree, 0);
    $('collName').innerHTML = `<b>${esc(info.name)}</b> · ${info.track_count.toLocaleString()} tracks`;
    $('collName').title = info.path;
    $('banner').hidden = true;
    $('saveState').textContent = '';
    S.undoable = S.redoable = false;
    updateUndoButtons();
    showScreen('app');
    renderTree();
    // Start on the first playlist if there is one, otherwise the whole collection.
    const first = firstPlaylist(info.tree);
    await selectPlaylist(first ? first.id : '', first ? 'playlist' : 'all', first ? first.name : 'All tracks');
  } catch (e) {
    toast(errText(e), { error: true, ms: 6000 });
    if (!S.collection) showScreen('welcome');
  } finally {
    $('loading').hidden = true;
  }
}

function collectFolders(nodes, depth) {
  for (const n of nodes) {
    if (n.kind === 'folder') {
      if (depth < 1) S.expanded.add(n.id);
      collectFolders(n.children, depth + 1);
    }
  }
}

function firstPlaylist(nodes) {
  for (const n of nodes) {
    if (n.kind === 'playlist') return n;
    if (n.kind === 'folder') { const f = firstPlaylist(n.children); if (f) return f; }
  }
  return null;
}

async function pickAndOpen() {
  const path = await call('pick_collection');
  if (path) await openPath(path);
}
$('btnOpen').onclick = pickAndOpen;
$('btnOpenWelcome').onclick = pickAndOpen;

listen('open-file', (e) => openPath(e.payload));
listen('drop-rejected', () => toast('Drop a Traktor .nml collection file.', { error: true }));

// Drag-and-drop highlight (the native handler delivers the file paths).
try {
  window.__TAURI__.webview.getCurrentWebview().onDragDropEvent((e) => {
    const t = e.payload.type;
    $('dropzone').classList.toggle('show', t === 'enter' || t === 'over');
  });
} catch (_) { /* not fatal */ }

// ---------------------------------------------------------------- saving state

let savedTimer;
listen('save-state', (e) => {
  const { state, message } = e.payload;
  const el = $('saveState');
  el.dataset.state = state;
  clearTimeout(savedTimer);
  if (state === 'saving') el.textContent = 'Saving…';
  else if (state === 'saved') { el.textContent = 'Saved'; savedTimer = setTimeout(() => { el.textContent = ''; }, 2500); }
  else if (state === 'error') { el.textContent = 'Not saved'; toast(message, { error: true, ms: 7000 }); }
  else if (state === 'conflict') {
    el.textContent = 'Not saved';
    $('bannerText').textContent = message;
    $('banner').hidden = false;
  }
});
$('bannerReload').onclick = () => S.collection && openPath(S.collection.path);

// ---------------------------------------------------------------- tree

const ICONS = {
  chev: '<svg class="chev" viewBox="0 0 20 20"><path d="m8 5 5 5-5 5"/></svg>',
  folder: '<svg class="ico" viewBox="0 0 20 20"><path d="M2.5 6.5v8a2 2 0 0 0 2 2h11a2 2 0 0 0 2-2v-6a2 2 0 0 0-2-2H10L8.2 4.3a1 1 0 0 0-.8-.3H4.5a2 2 0 0 0-2 2.5Z"/></svg>',
  playlist: '<svg class="ico" viewBox="0 0 20 20"><path d="M3 5h10M3 10h10M3 15h6"/><circle cx="14.5" cy="14.5" r="2"/><path d="M16.5 14.5V7.5l1.5.5"/></svg>',
  smartlist: '<svg class="ico" viewBox="0 0 20 20"><path d="M3 5h8M3 10h6M3 15h5"/><path d="m14.5 6 .9 2.1 2.1.9-2.1.9-.9 2.1-.9-2.1-2.1-.9 2.1-.9z"/></svg>',
  all: '<svg class="ico" viewBox="0 0 20 20"><ellipse cx="10" cy="5.5" rx="6.5" ry="2.5"/><path d="M3.5 5.5v9c0 1.4 2.9 2.5 6.5 2.5s6.5-1.1 6.5-2.5v-9M3.5 10c0 1.4 2.9 2.5 6.5 2.5s6.5-1.1 6.5-2.5"/></svg>',
};

function renderTree() {
  const tree = $('tree');
  const parts = [];
  const allSel = S.playlistId === '' ? ' selected' : '';
  parts.push(`<div class="node${allSel}" data-id="" data-kind="all" data-name="All tracks" style="padding-left:6px"><span class="chev-space"></span>${ICONS.all}<span class="name">All tracks</span><span class="n">${S.collection.track_count.toLocaleString()}</span></div>`);
  parts.push('<div class="tree-sep"></div>');
  const walk = (nodes, depth) => {
    for (const n of nodes) {
      const pad = 6 + depth * 14;
      const sel = S.playlistId === n.id ? ' selected' : '';
      if (n.kind === 'folder') {
        const open = S.expanded.has(n.id);
        parts.push(`<div class="node folder${open ? ' open' : ''}${sel}" data-id="${esc(n.id)}" data-kind="folder" style="padding-left:${pad}px">${ICONS.chev}${ICONS.folder}<span class="name">${esc(n.name)}</span></div>`);
        if (open) walk(n.children, depth + 1);
      } else {
        const smart = n.kind === 'smartlist';
        parts.push(`<div class="node${smart ? ' smart' : ''}${sel}" data-id="${esc(n.id)}" data-kind="${n.kind}" data-name="${esc(n.name)}" style="padding-left:${pad}px"><span class="chev-space"></span>${ICONS[n.kind]}<span class="name">${esc(n.name)}</span>${smart ? '' : `<span class="n">${n.count}</span>`}</div>`);
      }
    }
  };
  walk(S.collection.tree, 0);
  tree.innerHTML = parts.join('');
}

$('tree').addEventListener('click', (e) => {
  const node = e.target.closest('.node');
  if (!node) return;
  const { id, kind, name } = node.dataset;
  if (kind === 'folder') {
    S.expanded.has(id) ? S.expanded.delete(id) : S.expanded.add(id);
    renderTree();
    return;
  }
  selectPlaylist(id, kind, name);
});

$('tree').addEventListener('keydown', (e) => {
  const nodes = [...$('tree').querySelectorAll('.node')];
  let i = nodes.findIndex((n) => n.classList.contains('selected'));
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    i = Math.max(0, Math.min(nodes.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)));
    const n = nodes[i];
    if (!n) return;
    if (n.dataset.kind === 'folder') {
      nodes.forEach((x) => x.classList.remove('selected'));
      n.classList.add('selected');
    } else selectPlaylist(n.dataset.id, n.dataset.kind, n.dataset.name);
    n.scrollIntoView({ block: 'nearest' });
  } else if ((e.key === 'ArrowRight' || e.key === 'ArrowLeft' || e.key === 'Enter') && nodes[i]?.dataset.kind === 'folder') {
    const id = nodes[i].dataset.id;
    if (e.key === 'ArrowRight') S.expanded.add(id);
    else if (e.key === 'ArrowLeft') S.expanded.delete(id);
    else S.expanded.has(id) ? S.expanded.delete(id) : S.expanded.add(id);
    renderTree();
    $('tree').querySelector(`.node[data-id="${CSS.escape(id)}"]`)?.classList.add('selected');
  } else if (e.key === 'Enter' || e.key === 'ArrowRight') {
    $('tracklist').focus();
  }
});

function updateTreeCount(id, count) {
  const walk = (nodes) => { for (const n of nodes) { if (n.id === id) n.count = count; if (n.children) walk(n.children); } };
  walk(S.collection.tree);
  const el = $('tree').querySelector(`.node[data-id="${CSS.escape(id)}"] .n`);
  if (el) el.textContent = count;
}

// ---------------------------------------------------------------- playlist / tracks

let listToken = 0;
async function selectPlaylist(id, kind, name) {
  const token = ++listToken;
  S.playlistId = id;
  S.playlistKind = kind;
  S.playlistName = name;
  $('tree').querySelectorAll('.node').forEach((n) => n.classList.toggle('selected', n.dataset.id === id && n.dataset.kind !== 'folder'));
  $('plName').textContent = name;
  $('filter').value = '';
  selectTrack(-1);
  if (kind === 'smartlist') {
    setRows([]);
    $('tracksEmpty').textContent = 'Smartlists are evaluated by Traktor and can’t be shown here.';
    $('tracksEmpty').hidden = false;
    $('plCount').textContent = '';
    return;
  }
  try {
    const rows = await invoke('get_tracks', { id });
    if (token !== listToken) return;
    setRows(rows);
    $('tracklist').scrollTop = 0;
  } catch (e) {
    if (token === listToken) { setRows([]); toast(errText(e), { error: true }); }
  }
}

function setRows(rows) {
  S.rows = rows;
  applyFilter();
}

function applyFilter() {
  const q = $('filter').value.trim().toLowerCase();
  const words = q ? q.split(/\s+/) : [];
  S.view = [];
  for (let i = 0; i < S.rows.length; i++) {
    if (!words.length) { S.view.push(i); continue; }
    const hay = displayName(S.rows[i]).toLowerCase();
    if (words.every((w) => hay.includes(w))) S.view.push(i);
  }
  const n = S.rows.length;
  $('plCount').textContent = S.playlistKind === 'smartlist' ? '' :
    (words.length ? `${S.view.length.toLocaleString()} of ${n.toLocaleString()}` : `${n.toLocaleString()} track${n === 1 ? '' : 's'}`);
  $('tracksEmpty').hidden = S.view.length > 0;
  $('tracksEmpty').textContent = n ? 'No matching tracks' : (S.playlistId === null ? 'Select a playlist' : 'This playlist is empty');
  $('tlSizer').style.height = `${S.view.length * ROW + 12}px`;
  renderRows(true);
}

$('filter').addEventListener('input', () => applyFilter());
$('filter').addEventListener('keydown', (e) => {
  if (e.key === 'Escape') { $('filter').value = ''; applyFilter(); $('tracklist').focus(); }
  if (e.key === 'ArrowDown' || e.key === 'Enter') { e.preventDefault(); $('tracklist').focus(); if (S.view.length) selectTrack(S.view[0]); }
});

// Virtualised rendering: only rows in view exist in the DOM.
const rowEls = new Map(); // view position -> element
let renderQueued = false;
function renderRows(force = false) {
  const list = $('tracklist');
  if (force) { rowEls.forEach((el) => el.remove()); rowEls.clear(); }
  const top = list.scrollTop, h = list.clientHeight || 600;
  const start = Math.max(0, Math.floor(top / ROW) - 8);
  const end = Math.min(S.view.length, Math.ceil((top + h) / ROW) + 8);
  for (const [pos, el] of rowEls) {
    if (pos < start || pos >= end) { el.remove(); rowEls.delete(pos); }
  }
  const frag = document.createDocumentFragment();
  for (let pos = start; pos < end; pos++) {
    if (rowEls.has(pos)) continue;
    const idx = S.view[pos];
    const r = S.rows[idx];
    const el = document.createElement('div');
    el.className = 'row' + (r.missing ? ' missing' : '') + (idx === S.sel ? ' selected' : '');
    el.style.top = `${6 + pos * ROW}px`;
    el.dataset.pos = pos;
    const name = r.artist && r.title
      ? `<span class="a">${esc(r.artist)}</span><span class="sep"> - </span>${esc(r.title)}`
      : esc(displayName(r));
    el.innerHTML = `<span class="i">${idx + 1}</span><span class="t">${name}</span>`;
    if (r.missing) el.title = 'This track is not in the collection (file key: ' + r.key + ')';
    frag.appendChild(el);
    rowEls.set(pos, el);
  }
  list.appendChild(frag);
}
$('tracklist').addEventListener('scroll', () => {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => { renderQueued = false; renderRows(); });
}, { passive: true });
new ResizeObserver(() => renderRows()).observe($('tracklist'));

function markSelection() {
  for (const [pos, el] of rowEls) el.classList.toggle('selected', S.view[pos] === S.sel);
}

function scrollToSel() {
  const pos = S.view.indexOf(S.sel);
  if (pos < 0) return;
  const list = $('tracklist');
  const y = 6 + pos * ROW;
  if (y < list.scrollTop) list.scrollTop = y - 6;
  else if (y + ROW > list.scrollTop + list.clientHeight) list.scrollTop = y + ROW - list.clientHeight + 6;
}

let detailsToken = 0;
async function selectTrack(idx) {
  if (idx === S.sel && idx >= 0) return;
  S.sel = idx;
  markSelection();
  resetBrowser();
  commitPending = null;
  const token = ++detailsToken;
  const r = S.rows[idx];
  if (!r || r.missing) {
    S.details = null;
    renderDetails(null, r && r.missing ? 'This track is missing from the collection.' : undefined);
    return;
  }
  try {
    const d = await invoke('get_details', { key: r.key });
    if (token !== detailsToken) return;
    S.details = d;
    renderDetails(d);
    loadCover(d.key, token);
  } catch (e) {
    if (token === detailsToken) { S.details = null; renderDetails(null, errText(e)); }
  }
}

$('tracklist').addEventListener('pointerdown', (e) => {
  const row = e.target.closest('.row');
  if (!row) return;
  const idx = S.view[+row.dataset.pos];
  if (e.button === 0) {
    selectTrack(idx);
    beginDrag(e, +row.dataset.pos);
  } else if (e.button === 2) {
    selectTrack(idx);
  }
});

$('tracklist').addEventListener('keydown', (e) => {
  if (!S.view.length) return;
  let pos = S.view.indexOf(S.sel);
  const page = Math.max(1, Math.floor($('tracklist').clientHeight / ROW) - 1);
  const go = (p) => { e.preventDefault(); selectTrack(S.view[Math.max(0, Math.min(S.view.length - 1, p))]); scrollToSel(); };
  switch (e.key) {
    case 'ArrowDown': go(pos < 0 ? 0 : pos + 1); break;
    case 'ArrowUp': go(pos < 0 ? 0 : pos - 1); break;
    case 'PageDown': go(pos + page); break;
    case 'PageUp': go(pos - page); break;
    case 'Home': go(0); break;
    case 'End': go(S.view.length - 1); break;
    case 'Delete': if (S.sel >= 0) { e.preventDefault(); removeSelected(); } break;
    case 'ArrowLeft': e.preventDefault(); $('tree').focus(); break;
  }
});

// ---------------------------------------------------------------- drag to reorder

function canReorder() {
  return S.playlistKind === 'playlist' && !$('filter').value.trim() && S.rows.length > 1;
}

function beginDrag(down, fromPos) {
  if (!canReorder()) return;
  const list = $('tracklist');
  const startY = down.clientY;
  let dragging = false, ghost = null, gap = fromPos, raf = 0, lastY = startY;
  const drop = $('tlDrop');

  const computeGap = (clientY) => {
    const rect = list.getBoundingClientRect();
    const y = clientY - rect.top + list.scrollTop - 6;
    return Math.max(0, Math.min(S.view.length, Math.round(y / ROW)));
  };
  const autoscroll = () => {
    const rect = list.getBoundingClientRect();
    const edge = 36;
    let dy = 0;
    if (lastY < rect.top + edge) dy = -Math.ceil((rect.top + edge - lastY) / 3);
    else if (lastY > rect.bottom - edge) dy = Math.ceil((lastY - rect.bottom + edge) / 3);
    if (dy) { list.scrollTop += dy; update(lastY); }
    raf = requestAnimationFrame(autoscroll);
  };
  const update = (clientY) => {
    gap = computeGap(clientY);
    drop.style.display = 'block';
    drop.style.top = `${6 + gap * ROW - 1}px`;
  };
  const onMove = (e) => {
    lastY = e.clientY;
    if (!dragging) {
      if (Math.abs(e.clientY - startY) < 5) return;
      dragging = true;
      document.body.classList.add('is-dragging');
      ghost = document.createElement('div');
      ghost.className = 'ghost';
      ghost.textContent = displayName(S.rows[S.view[fromPos]]);
      document.body.appendChild(ghost);
      rowEls.get(fromPos)?.classList.add('dragging');
      raf = requestAnimationFrame(autoscroll);
    }
    ghost.style.left = `${e.clientX + 12}px`;
    ghost.style.top = `${e.clientY - ROW / 2}px`;
    update(e.clientY);
  };
  const finish = async (commit) => {
    window.removeEventListener('pointermove', onMove);
    window.removeEventListener('pointerup', onUp);
    window.removeEventListener('keydown', onKey, true);
    cancelAnimationFrame(raf);
    if (!dragging) return;
    document.body.classList.remove('is-dragging');
    ghost.remove();
    drop.style.display = 'none';
    rowEls.get(fromPos)?.classList.remove('dragging');
    const to = gap > fromPos ? gap - 1 : gap;
    if (!commit || to === fromPos) return;
    // Optimistic local reorder, then persist.
    const [moved] = S.rows.splice(fromPos, 1);
    S.rows.splice(to, 0, moved);
    S.sel = to;
    applyFilter();
    try {
      const rows = await invoke('move_track', { id: S.playlistId, from: fromPos, to });
      S.rows = rows; applyFilter();
      setUndoable();
    } catch (err) {
      toast(errText(err), { error: true });
      reloadList();
    }
  };
  const onUp = () => finish(true);
  const onKey = (e) => { if (e.key === 'Escape') { e.stopPropagation(); finish(false); } };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('keydown', onKey, true);
}

// ---------------------------------------------------------------- context menu

const menu = $('ctxMenu');
document.addEventListener('contextmenu', (e) => {
  if (e.target.closest('input')) return; // keep native copy/paste menu
  e.preventDefault();
  const row = e.target.closest('.row');
  if (!row) { menu.hidden = true; return; }
  const btn = menu.querySelector('[data-act="remove"]');
  btn.disabled = S.playlistKind !== 'playlist';
  btn.title = btn.disabled ? 'Only available inside a playlist' : '';
  menu.hidden = false;
  const w = menu.offsetWidth, h = menu.offsetHeight;
  menu.style.left = `${Math.min(e.clientX, innerWidth - w - 6)}px`;
  menu.style.top = `${Math.min(e.clientY, innerHeight - h - 6)}px`;
});
document.addEventListener('pointerdown', (e) => { if (!menu.contains(e.target)) menu.hidden = true; }, true);
window.addEventListener('blur', () => { menu.hidden = true; });
menu.addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (!b || b.disabled) return;
  menu.hidden = true;
  if (b.dataset.act === 'remove') removeSelected();
});

async function removeSelected() {
  if (S.playlistKind !== 'playlist' || S.sel < 0) return;
  const idx = S.sel;
  const name = displayName(S.rows[idx]);
  try {
    const rows = await call('remove_from_playlist', { id: S.playlistId, index: idx });
    S.rows = rows;
    S.sel = -1;
    applyFilter();
    updateTreeCount(S.playlistId, rows.length);
    setUndoable();
    // Keep the selection at the same position for quick repeated removal.
    if (rows.length) { selectTrack(Math.min(idx, rows.length - 1)); scrollToSel(); }
    else selectTrack(-1);
    toast(`Removed “${name}” from ${S.playlistName}`, { action: 'Undo', onAction: doUndo });
  } catch (_) { /* toast shown */ }
}

async function reloadList() {
  if (S.playlistId === null || S.playlistKind === 'smartlist') return;
  const keepKey = S.rows[S.sel]?.key;
  const keepIdx = S.sel;
  const rows = await call('get_tracks', { id: S.playlistId });
  S.rows = rows;
  // Prefer the same position if it still holds the same track, else first match.
  let idx = rows[keepIdx]?.key === keepKey ? keepIdx : rows.findIndex((r) => r.key === keepKey);
  S.sel = -1;
  applyFilter();
  if (S.playlistKind === 'playlist') updateTreeCount(S.playlistId, rows.length);
  if (idx >= 0) { await selectTrack(idx); scrollToSel(); } else selectTrack(-1);
}

// ---------------------------------------------------------------- undo / redo

async function setUndoable() {
  try {
    const h = await invoke('history');
    S.undoable = h.can_undo; S.redoable = h.can_redo;
  } catch (_) { S.undoable = S.redoable = false; }
  updateUndoButtons();
}
function updateUndoButtons() {
  $('btnUndo').disabled = !S.collection || !S.undoable;
  $('btnRedo').disabled = !S.collection || !S.redoable;
}

async function doUndo() {
  if (!S.collection) return;
  const label = await call('undo');
  setUndoable();
  if (!label) { toast('Nothing to undo'); return; }
  await reloadList();
  toast(`Undid: ${label}`);
}
async function doRedo() {
  if (!S.collection) return;
  const label = await call('redo');
  setUndoable();
  if (!label) { toast('Nothing to redo'); return; }
  await reloadList();
  toast(`Redid: ${label}`);
}
$('btnUndo').onclick = doUndo;
$('btnRedo').onclick = doRedo;

// ---------------------------------------------------------------- metadata

const form = $('metaForm');
const inputs = [...form.querySelectorAll('input[data-field]')];
let commitPending = null;

function renderDetails(d, message) {
  $('btnImages').disabled = !d;
  if (!d) {
    form.hidden = true;
    $('metaEmpty').hidden = false;
    $('metaEmpty').textContent = message || 'Select a track to edit its metadata';
    setCover(null);
    return;
  }
  form.hidden = false;
  $('metaEmpty').hidden = true;
  for (const inp of inputs) {
    inp.value = d.fields[inp.dataset.field] || '';
    inp.dataset.orig = inp.value;
    inp.classList.remove('invalid', 'saved');
  }
  renderHero();
  setStars(d.rating);
  setColor(d.fields.color || '');
  const chips = [];
  if (d.bpm) chips.push(`${esc(d.bpm)} BPM`);
  if (d.musical_key) chips.push(esc(d.musical_key));
  if (d.duration) chips.push(esc(d.duration));
  if (d.bitrate) chips.push(esc(d.bitrate));
  let html = chips.map((c) => `<span class="chip">${c}</span>`).join('');
  if (!d.file_exists) html += '<span class="chip warn">File not found</span>';
  else if (!d.is_mp3) html += '<span class="chip">Not MP3 · art read-only</span>';
  $('chips').innerHTML = html;
  $('filePath').textContent = d.file_path;
  $('btnImages').disabled = !(d.file_exists && d.is_mp3);
  $('btnImages').title = $('btnImages').disabled
    ? (d.file_exists ? 'Album art can only be written to MP3 files' : 'The audio file was not found')
    : 'Find album art (Ctrl+I)';
}

function renderHero() {
  const v = (f) => form.querySelector(`[data-field="${f}"]`).value;
  $('heroTitle').textContent = v('title') || '(untitled)';
  $('heroArtist').textContent = v('artist') || 'Unknown artist';
}

function setStars(n) {
  $('stars').querySelectorAll('button').forEach((b) => b.classList.toggle('on', +b.dataset.v <= n));
  $('stars').dataset.value = n;
}

$('stars').addEventListener('click', async (e) => {
  const b = e.target.closest('button');
  if (!b || !S.details) return;
  const cur = +$('stars').dataset.value || 0;
  const v = +b.dataset.v === cur ? 0 : +b.dataset.v; // click the current rating to clear it
  setStars(v);
  await saveFields({ rating: String(v) });
});

// ---------------------------------------------------------------- track colour

const COLORS = { '': '', 1: 'Red', 2: 'Orange', 3: 'Yellow', 4: 'Green', 5: 'Blue', 6: 'Violet', 7: 'Magenta' };

function setColor(v) {
  $('swatches').querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.v === v));
  $('swatches').dataset.value = v;
  $('colorName').textContent = COLORS[v] || '';
}

$('swatches').addEventListener('click', async (e) => {
  const b = e.target.closest('button');
  if (!b || !S.details) return;
  const prev = $('swatches').dataset.value || '';
  if (b.dataset.v === prev) return;
  setColor(b.dataset.v);
  if (!(await saveFields({ color: b.dataset.v }))) setColor(prev);
});

// ---------------------------------------------------------------- field visibility

const FIELD_LIST = [
  ['info', 'Track info (BPM, key…)'], ['title', 'Title'], ['artist', 'Artist'], ['album', 'Album'], ['track', 'Track number'],
  ['remixer', 'Remixer'], ['producer', 'Producer'], ['genre', 'Genre'], ['label', 'Label'], ['mix', 'Mix'],
  ['release', 'Release date'], ['color', 'Colour'], ['rating', 'Rating'], ['comment', 'Comment'], ['comment2', 'Comment 2'],
  ['path', 'File path'],
];
let hiddenFields = new Set();
try { hiddenFields = new Set(JSON.parse(localStorage.getItem('meta-hidden-fields') || '[]')); } catch (_) {}

function applyFieldVisibility() {
  document.querySelectorAll('#metaForm [data-key]').forEach((el) => el.classList.toggle('off', hiddenFields.has(el.dataset.key)));
  localStorage.setItem('meta-hidden-fields', JSON.stringify([...hiddenFields]));
}

function renderFieldMenu() {
  $('fieldList').innerHTML = FIELD_LIST.map(([k, label]) =>
    `<label><input type="checkbox" data-k="${k}"${hiddenFields.has(k) ? '' : ' checked'}>${esc(label)}</label>`).join('');
}

$('fieldList').addEventListener('change', (e) => {
  const k = e.target.dataset.k;
  if (!k) return;
  e.target.checked ? hiddenFields.delete(k) : hiddenFields.add(k);
  applyFieldVisibility();
});
$('fieldsAll').onclick = () => { hiddenFields.clear(); applyFieldVisibility(); renderFieldMenu(); };

function toggleFieldMenu(show = $('fieldMenu').hidden) {
  if (show) renderFieldMenu();
  $('fieldMenu').hidden = !show;
  $('btnFields').classList.toggle('active', show);
}
$('btnFields').onclick = (e) => { e.stopPropagation(); toggleFieldMenu(); };
document.addEventListener('pointerdown', (e) => {
  if (!$('fieldMenu').hidden && !$('fieldMenu').contains(e.target) && !$('btnFields').contains(e.target)) toggleFieldMenu(false);
}, true);
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !$('fieldMenu').hidden) toggleFieldMenu(false); });
applyFieldVisibility();

const VALIDATORS = {
  track: (v) => v === '' || /^\d{1,4}$/.test(v),
  release: (v) => v === '' || /^\d{4}(\/\d{1,2}\/\d{1,2})?$/.test(v),
};

async function commitInput(inp) {
  if (!S.details) return;
  const field = inp.dataset.field;
  const value = inp.value.trim();
  if (value === inp.dataset.orig) { inp.classList.remove('invalid'); return; }
  if (VALIDATORS[field] && !VALIDATORS[field](value)) {
    inp.classList.add('invalid');
    toast(field === 'track' ? 'Track number must be a number.' : 'Release date must be YYYY or YYYY/M/D.', { error: true });
    return;
  }
  inp.classList.remove('invalid');
  const ok = await saveFields({ [field]: value });
  if (ok) {
    inp.value = value;
    inp.dataset.orig = value;
    inp.classList.add('saved');
    setTimeout(() => inp.classList.remove('saved'), 700);
  }
}

async function saveFields(changes) {
  const d = S.details;
  if (!d) return false;
  try {
    const row = await call('update_track', { key: d.key, changes });
    // Reflect the change in the list (the same track can appear more than once).
    let touched = false;
    S.rows.forEach((r, i) => {
      if (r.key === row.key && (r.artist !== row.artist || r.title !== row.title)) {
        S.rows[i] = { ...r, artist: row.artist, title: row.title };
        touched = true;
      }
    });
    if (touched) renderRows(true);
    if (changes.title !== undefined || changes.artist !== undefined) renderHero();
    setUndoable();
    return true;
  } catch (_) {
    return false;
  }
}

for (const inp of inputs) {
  inp.addEventListener('change', () => commitInput(inp));
  inp.addEventListener('input', () => { if (inp.dataset.field === 'title' || inp.dataset.field === 'artist') renderHero(); });
  inp.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') { e.preventDefault(); inp.blur(); }
    if (e.key === 'Escape') { inp.value = inp.dataset.orig; inp.classList.remove('invalid'); renderHero(); inp.blur(); }
  });
}
form.addEventListener('submit', (e) => e.preventDefault());

// ---------------------------------------------------------------- cover art

function setCover(bytes) {
  const el = $('cover');
  if (S.coverUrl) { URL.revokeObjectURL(S.coverUrl); S.coverUrl = null; }
  if (bytes && bytes.byteLength) {
    S.coverUrl = URL.createObjectURL(new Blob([bytes]));
    el.innerHTML = `<img src="${S.coverUrl}" alt="">`;
  } else {
    el.innerHTML = '<svg viewBox="0 0 20 20"><circle cx="10" cy="10" r="7"/><circle cx="10" cy="10" r="1.8"/></svg>';
  }
}

async function loadCover(key, token) {
  try {
    const bytes = await invoke('read_art', { key });
    if (token === detailsToken) setCover(bytes);
  } catch (_) {
    if (token === detailsToken) setCover(null);
  }
}

// ---------------------------------------------------------------- image search

let searchTimeout;
function resetBrowser() {
  clearTimeout(searchTimeout);
  S.search = null;
  const b = $('browser');
  b.dataset.state = 'idle';
  $('btnImages').classList.remove('active');
  $('browserUrl').textContent = 'Image search';
  $('btnShowSearch').hidden = true;
  $('strip').innerHTML = '';
  $('browserMsg').innerHTML = S.sel >= 0
    ? '<div>Click <svg viewBox="0 0 20 20"><rect x="2.5" y="3.5" width="15" height="13" rx="2.5"/><circle cx="7.3" cy="8" r="1.6"/><path d="m3 15 4.6-4.4a1 1 0 0 1 1.4 0L13.5 15"/></svg> to search Google Images for album art</div>'
    : '<div>Select a track to search for album art</div>';
  $('browserMsg').hidden = false;
}

async function startImageSearch() {
  const d = S.details;
  if (!d || $('btnImages').disabled) return;
  const artist = form.querySelector('[data-field="artist"]').value.trim();
  const title = form.querySelector('[data-field="title"]').value.trim();
  const q = `${artist} ${title}`.trim();
  if (!q) { toast('Add an artist or title first.', { error: true }); return; }
  const token = ++S.searchToken;
  S.search = { q, key: d.key, token };
  $('btnImages').classList.add('active');
  const b = $('browser');
  b.dataset.state = 'loading';
  $('browserUrl').innerHTML = `google.com/search?q=<b>${esc(q)}</b>`;
  $('browserMsg').hidden = true;
  $('btnShowSearch').hidden = true;
  $('strip').innerHTML = Array.from({ length: 10 }, (_, i) => `<div class="thumb skeleton" style="animation-delay:${i * 40}ms"></div>`).join('');
  clearTimeout(searchTimeout);
  searchTimeout = setTimeout(() => {
    if (S.search && S.search.token === token && b.dataset.state === 'loading') {
      showBrowserError('Google didn’t return results. It may be asking for confirmation — click “Show page”, then search again.');
    }
  }, 15000);
  try {
    await invoke('search_images', { query: q });
  } catch (e) {
    showBrowserError(errText(e));
  }
}

function showBrowserError(msg) {
  $('browser').dataset.state = 'error';
  $('strip').innerHTML = '';
  $('browserMsg').innerHTML = `<div class="err">${esc(msg)}</div>`;
  $('browserMsg').hidden = false;
  $('btnShowSearch').hidden = false;
}

$('btnImages').onclick = () => startImageSearch();
$('btnShowSearch').onclick = () => call('show_search_window').catch(() => {});

listen('search-blocked', () => {
  if (!S.search) return;
  clearTimeout(searchTimeout);
  $('browser').dataset.state = 'blocked';
  $('strip').innerHTML = '';
  $('browserMsg').innerHTML = '<div>Google wants to confirm you’re not a robot before showing images.<br><button class="btn small verify" id="btnVerify">Verify in browser window</button><div class="sub">This is usually needed only once — results appear here automatically afterwards.</div></div>';
  $('browserMsg').hidden = false;
  $('btnShowSearch').hidden = false;
  $('btnVerify').onclick = () => call('show_search_window').catch(() => {});
  // Wait longer while the user verifies.
  const token = S.search.token;
  searchTimeout = setTimeout(() => {
    if (S.search && S.search.token === token && $('browser').dataset.state === 'blocked') showBrowserError('Still no results from Google. Try the search again.');
  }, 180000);
});

listen('image-results', (e) => {
  const { q, images } = e.payload || {};
  const s = S.search;
  if (!s || (q || '').trim().toLowerCase() !== s.q.toLowerCase()) return;
  clearTimeout(searchTimeout);
  if (!images || !images.length) { showBrowserError('No images found.'); return; }
  $('browser').dataset.state = 'results';
  $('browserMsg').hidden = true;
  const strip = $('strip');
  strip.innerHTML = '';
  images.slice(0, 10).forEach((img, i) => {
    const el = document.createElement('div');
    el.className = 'thumb';
    el.style.animationDelay = `${i * 35}ms`;
    el.title = img.full ? `${img.w}×${img.h} · click to use as album art` : 'Click to use as album art';
    el.innerHTML = `<img src="${esc(img.thumb)}" alt="" referrerpolicy="no-referrer" draggable="false">${img.w && img.full ? `<span class="dim">${img.w}×${img.h}</span>` : ''}`;
    el.onclick = () => applyImage(img, el, s);
    strip.appendChild(el);
  });
  strip.scrollLeft = 0;
});

// Horizontal scrolling with the mouse wheel.
$('strip').addEventListener('wheel', (e) => {
  if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) { $('strip').scrollLeft += e.deltaY; e.preventDefault(); }
}, { passive: false });

function dataUrlToBytes(url) {
  const comma = url.indexOf(',');
  const bin = atob(url.slice(comma + 1));
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out.buffer;
}

async function download(url) {
  if (!url) throw new Error('No address');
  if (url.startsWith('data:')) return dataUrlToBytes(url);
  return invoke('fetch_image', { url });
}

function sniff(bytes) {
  const b = new Uint8Array(bytes, 0, Math.min(8, bytes.byteLength));
  if (b[0] === 0xFF && b[1] === 0xD8 && b[2] === 0xFF) return 'jpeg';
  if (b[0] === 0x89 && b[1] === 0x50 && b[2] === 0x4E && b[3] === 0x47) return 'png';
  return null;
}

/** Decodes any browser-supported image and returns JPEG/PNG bytes sized for album art. */
async function normalizeImage(bytes) {
  const bmp = await createImageBitmap(new Blob([bytes]));
  const kind = sniff(bytes);
  const MAX = 1400;
  if (kind && bmp.width <= MAX && bmp.height <= MAX && bytes.byteLength <= 2.5 * 1024 * 1024 && bmp.width >= 50) {
    const { width: w, height: h } = bmp;
    bmp.close();
    return { bytes, w, h };
  }
  const scale = Math.min(1, MAX / Math.max(bmp.width, bmp.height));
  const w = Math.max(1, Math.round(bmp.width * scale)), h = Math.max(1, Math.round(bmp.height * scale));
  const canvas = new OffscreenCanvas(w, h);
  const ctx = canvas.getContext('2d');
  ctx.fillStyle = '#fff';
  ctx.fillRect(0, 0, w, h);
  ctx.drawImage(bmp, 0, 0, w, h);
  bmp.close();
  const blob = await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.92 });
  return { bytes: await blob.arrayBuffer(), w, h };
}

let applying = false;
async function applyImage(img, el, search) {
  if (applying) return;
  applying = true;
  $('strip').querySelectorAll('.thumb').forEach((t) => t.classList.remove('done'));
  el.classList.add('busy');
  try {
    let result = null, lastErr = null;
    for (const url of [img.full, img.thumb]) {
      if (!url) continue;
      try {
        const raw = await download(url);
        result = await normalizeImage(raw);
        break;
      } catch (e) { lastErr = e; }
    }
    if (!result) throw lastErr || new Error('Could not download this image.');
    // The user moved to another track meanwhile: don't write to the wrong file.
    if (S.search !== search) return;
    await invoke('write_art', result.bytes, { headers: { 'x-track-key': encodeURIComponent(search.key) } });
    el.classList.add('done');
    setCover(result.bytes);
    const key = search.key;
    toast(`Album art saved to the MP3 (${result.w}×${result.h})`, {
      action: 'Undo',
      onAction: async () => {
        try {
          await invoke('undo_art', { key });
          if (S.details && S.details.key === key) { loadCover(key, detailsToken); el.classList.remove('done'); }
          toast('Album art restored');
        } catch (e) { toast(errText(e), { error: true }); }
      },
    });
  } catch (e) {
    toast(errText(e) || 'Could not use this image.', { error: true, ms: 5000 });
  } finally {
    el.classList.remove('busy');
    applying = false;
  }
}

// ---------------------------------------------------------------- shortcuts

document.addEventListener('keydown', (e) => {
  const inInput = e.target.closest && e.target.closest('input');
  const mod = e.ctrlKey || e.metaKey;
  if (mod && e.key.toLowerCase() === 'o') { e.preventDefault(); pickAndOpen(); return; }
  if (!S.collection) return;
  if (mod && e.key.toLowerCase() === 'f') { e.preventDefault(); $('filter').focus(); $('filter').select(); return; }
  if (mod && e.key.toLowerCase() === 'i') { e.preventDefault(); startImageSearch(); return; }
  if (inInput) return; // native text undo inside fields
  if (mod && e.key.toLowerCase() === 'z' && !e.shiftKey) { e.preventDefault(); doUndo(); }
  else if (mod && (e.key.toLowerCase() === 'y' || (e.key.toLowerCase() === 'z' && e.shiftKey))) { e.preventDefault(); doRedo(); }
});

// Block browser-ish behaviour that doesn't belong in a desktop app.
document.addEventListener('keydown', (e) => {
  if (e.key === 'F5' || (e.ctrlKey && e.key.toLowerCase() === 'r') || (e.ctrlKey && e.key.toLowerCase() === 'p')) e.preventDefault();
}, true);
document.addEventListener('dragstart', (e) => { if (!e.target.closest || !e.target.closest('input')) e.preventDefault(); });

// ---------------------------------------------------------------- boot

(async function boot() {
  resetBrowser();
  const path = await invoke('initial_file').catch(() => null);
  if (path) await openPath(path);
  else showScreen('welcome');
})();
