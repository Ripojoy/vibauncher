const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);

const MAX_LINES = 8000;

const viewEl = $('logsView');
const linesEl = $('logsLines');
const emptyEl = $('logsEmpty');
const filterEl = $('logsFilter');
const autoScrollEl = $('logsAutoScroll');
const statusEl = $('logsStatus');
const dotEl = $('logsDot');
const countEl = $('logsCount');
const filterInfoEl = $('logsFilterInfo');
const bottomBtn = $('logsBottomBtn');

let totalLines = 0;
let visibleLines = 0;

function classifyLine(line) {
  if (line.startsWith('Игра аварийно завершилась')) return 'crash';
  if (line.startsWith('Игра завершена (код выхода: 0)')) return 'info';
  if (
    line.startsWith('Ошибка запуска') ||
    line.startsWith('Ошибка установки') ||
    /(ERROR|FATAL|Exception|Error:|Caused by:)/.test(line)
  ) {
    return 'error';
  }
  if (/\bWARN\b|\bWARNING\b/i.test(line)) return 'warn';
  if (line.startsWith('Процесс игры запущен')) return 'info';
  return '';
}

function isNearBottom() {
  return viewEl.scrollTop + viewEl.clientHeight >= viewEl.scrollHeight - 24;
}

function updateScrollButton() {
  const overflow = viewEl.scrollHeight > viewEl.clientHeight + 4;
  bottomBtn.hidden = !overflow || isNearBottom();
}

function scrollToBottom(force = false) {
  if (force) autoScrollEl.checked = true;
  if (!autoScrollEl.checked) return;
  viewEl.scrollTop = viewEl.scrollHeight;
  updateScrollButton();
}

function pluralLines(n) {
  const mod10 = n % 10;
  const mod100 = n % 100;
  if (mod10 === 1 && mod100 !== 11) return 'строка';
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return 'строки';
  return 'строк';
}

function updateSummary() {
  const query = filterEl.value.trim();
  emptyEl.hidden = visibleLines > 0;
  if (totalLines === 0) {
    emptyEl.textContent = 'Логов пока нет. Запустите игру — строки появятся здесь.';
  } else if (visibleLines === 0) {
    emptyEl.textContent = 'Нет строк, подходящих под фильтр.';
  }
  countEl.textContent = `${totalLines} ${pluralLines(totalLines)}`;
  filterInfoEl.textContent = query ? `показано ${visibleLines} из ${totalLines}` : '';
  updateScrollButton();
}

function applyFilter() {
  const query = filterEl.value.trim().toLowerCase();
  let visible = 0;
  for (const node of linesEl.children) {
    const match = !query || (node.dataset.raw || '').includes(query);
    node.hidden = !match;
    if (match) visible++;
  }
  visibleLines = visible;
  updateSummary();
}

function appendLine(raw, { updateStatus = true, batch = false } = {}) {
  const line = String(raw ?? '');
  const div = document.createElement('div');
  div.className = `log-line ${classifyLine(line)}`.trim();
  div.dataset.raw = line.toLowerCase();
  div.textContent = line;
  const query = filterEl.value.trim().toLowerCase();
  div.hidden = !!query && !div.dataset.raw.includes(query);
  linesEl.appendChild(div);
  totalLines++;
  if (!div.hidden) visibleLines++;
  while (linesEl.children.length > MAX_LINES) {
    const first = linesEl.firstChild;
    if (first && !first.hidden) visibleLines = Math.max(0, visibleLines - 1);
    linesEl.removeChild(first);
    totalLines = Math.max(0, totalLines - 1);
  }
  if (updateStatus && line.startsWith('Процесс игры запущен')) {
    setStatus('running', 'Игра запущена');
  }
  if (!batch) {
    updateSummary();
    scrollToBottom();
  }
}

function clearLines() {
  linesEl.innerHTML = '';
  totalLines = 0;
  visibleLines = 0;
  applyFilter();
}

function setStatus(kind, text) {
  dotEl.className = `logs-dot ${kind}`.trim();
  statusEl.textContent = text;
  statusEl.className = `logs-status ${kind === 'error' ? 'error' : ''}`.trim();
}

function describeExit(exit) {
  if (!exit) return null;
  const code = typeof exit.code === 'number' ? exit.code : null;
  const signal = exit.signal || null;
  if (code === 0) return { kind: 'ok', text: 'Игра завершена (код 0)' };
  if (code != null) {
    return { kind: 'error', text: `Игра аварийно завершилась (код выхода: ${code})` };
  }
  if (signal) {
    return { kind: 'error', text: `Игра аварийно завершилась (сигнал: ${signal})` };
  }
  return { kind: 'error', text: 'Игра аварийно завершилась' };
}

async function refreshStatus(refillIfEmpty = false) {
  try {
    const status = await invoke('get_game_status');
    if (status.running) {
      setStatus('running', 'Игра запущена');
    } else {
      const exit = describeExit(status.lastExit);
      if (exit) setStatus(exit.kind, exit.text);
      else setStatus('', 'Ожидание запуска');
    }
    if (refillIfEmpty && totalLines === 0 && status.logLines > 0) {
      await loadHistory();
    }
  } catch (_) {
    setStatus('', 'Статус недоступен');
  }
}

async function loadHistory() {
  try {
    const lines = await invoke('get_launch_log');
    linesEl.innerHTML = '';
    totalLines = 0;
    visibleLines = 0;
    for (const line of lines || []) {
      appendLine(line, { updateStatus: false, batch: true });
    }
    applyFilter();
    scrollToBottom(true);
  } catch (err) {
    appendLine(`Не удалось загрузить историю логов: ${err}`, { updateStatus: false });
  }
}

// ---------------------------------------------------------------------------
// Toolbar
// ---------------------------------------------------------------------------
filterEl.addEventListener('input', () => {
  applyFilter();
  scrollToBottom();
});

autoScrollEl.addEventListener('change', () => {
  if (autoScrollEl.checked) scrollToBottom(true);
  else updateScrollButton();
});

viewEl.addEventListener('scroll', updateScrollButton);

viewEl.addEventListener(
  'wheel',
  (e) => {
    if (e.deltaY < 0 && autoScrollEl.checked) {
      autoScrollEl.checked = false;
      updateScrollButton();
    }
  },
  { passive: true }
);

bottomBtn.addEventListener('click', () => scrollToBottom(true));

$('logsCopyBtn').addEventListener('click', async () => {
  const lines = [];
  for (const node of linesEl.children) {
    if (!node.hidden) lines.push(node.textContent);
  }
  const text = lines.join('\n');
  const btn = $('logsCopyBtn');
  let ok = false;
  try {
    await navigator.clipboard.writeText(text);
    ok = true;
  } catch (_) {
    try {
      const area = document.createElement('textarea');
      area.value = text;
      area.style.position = 'fixed';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      ok = document.execCommand('copy');
      area.remove();
    } catch (_) {
      ok = false;
    }
  }
  btn.textContent = ok ? 'Скопировано' : 'Не удалось';
  setTimeout(() => {
    btn.textContent = 'Копировать';
  }, 1600);
});

$('logsClearBtn').addEventListener('click', async () => {
  clearLines();
  try {
    await invoke('clear_launch_log');
  } catch (_) {}
});

// ---------------------------------------------------------------------------
// Live events
// ---------------------------------------------------------------------------
listen('game:log', (event) => {
  appendLine(event.payload);
});

listen('game:launch-start', () => {
  clearLines();
  setStatus('running', 'Подготовка запуска…');
});

listen('game:progress', (event) => {
  const payload = event.payload;
  if (!payload) return;
  if (payload.stage === 'error') {
    setStatus('error', payload.label || 'Ошибка запуска');
  } else if (dotEl.classList.contains('running') && /Подготовка/.test(statusEl.textContent)) {
    setStatus('running', payload.label || 'Подготовка запуска…');
  }
});

listen('game:launch-failed', () => {
  setStatus('error', 'Ошибка запуска');
});

listen('game:exit', (event) => {
  const exit = describeExit(event.payload);
  if (exit) setStatus(exit.kind, exit.text);
  else refreshStatus();
});

// ---------------------------------------------------------------------------
// Init
// ---------------------------------------------------------------------------
const Theme = window.VibaTheme;

function applySettingsTheme(settings) {
  if (Theme && typeof Theme.apply === 'function') {
    Theme.apply(settings || {}, { persist: false });
  }
}

window.addEventListener('storage', (e) => {
  if (e.key !== Theme?.STORAGE_KEY) return;
  try {
    applySettingsTheme(JSON.parse(e.newValue || '{}'));
  } catch (_) {}
});

(async function init() {
  let settings = null;
  try {
    settings = await invoke('get_settings');
  } catch (_) {}
  if (settings) applySettingsTheme(Theme ? Theme.normalize(settings) : settings);
  await loadHistory();
  await refreshStatus(true);
  filterEl.focus({ preventScroll: true });
})();
