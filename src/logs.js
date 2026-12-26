const { invoke } = window.__TAURI__.core;
const { listen, emit } = window.__TAURI__.event;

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
const diagnosisEl = $('logsDiagnosis');
const diagnosisTitleEl = $('logsDiagnosisTitle');
const diagnosisReasonEl = $('logsDiagnosisReason');
const diagnosisSummaryEl = $('logsDiagnosisSummary');
const diagnosisCulpritEl = $('logsDiagnosisCulprit');
const diagnosisAdviceEl = $('logsDiagnosisAdvice');
const diagnosisActionsEl = $('logsDiagnosisActions');
const diagnosisStatusEl = $('logsDiagnosisStatus');
const diagnosisDetailsEl = $('logsDiagnosisDetails');
const diagnosisCloseEl = $('logsDiagnosisClose');

let totalLines = 0;
let visibleLines = 0;
let currentDiagnosisEntry = null;
let diagnosisDismissedKey = '';
let diagnosisRequestSeq = 0;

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
// Crash diagnosis panel (Stage 10)
// ---------------------------------------------------------------------------
const DIAGNOSIS_REASON_LABELS = {
  missing_dependency: 'Не хватает зависимости',
  mod_culprit: 'Виновник — мод',
  memory: 'Не хватает памяти',
  corrupt_files: 'Повреждённые файлы',
  drivers: 'Драйвер или графика',
  mixin: 'Конфликт Mixin',
  java: 'Ошибка Java или запуска',
  launch_failed: 'Запуск не состоялся',
  unknown: 'Сбой игры',
};

function diagnosisKey(entry) {
  if (!entry) return '';
  return `${entry.id || ''}|${entry.modifiedMs || ''}`;
}

function hideDiagnosis() {
  currentDiagnosisEntry = null;
  if (diagnosisEl) diagnosisEl.hidden = true;
  if (diagnosisActionsEl) diagnosisActionsEl.innerHTML = '';
  if (diagnosisStatusEl) {
    diagnosisStatusEl.hidden = true;
    diagnosisStatusEl.className = 'logs-diagnosis-status';
    diagnosisStatusEl.textContent = '';
  }
  if (diagnosisDetailsEl) diagnosisDetailsEl.hidden = true;
}

function setDiagnosisStatus(text, isError = false) {
  if (!diagnosisStatusEl) return;
  diagnosisStatusEl.hidden = !text;
  diagnosisStatusEl.textContent = text || '';
  diagnosisStatusEl.className = `logs-diagnosis-status${isError ? ' error' : ' ok'}`;
}

function renderDiagnosis(entry) {
  if (!diagnosisEl) return;
  const diagnosis = entry && entry.diagnosis;
  if (!entry || !diagnosis || !diagnosis.summary) {
    hideDiagnosis();
    return;
  }
  const key = diagnosisKey(entry);
  if (diagnosisDismissedKey && diagnosisDismissedKey === key) {
    hideDiagnosis();
    return;
  }
  currentDiagnosisEntry = entry;
  diagnosisEl.hidden = false;
  diagnosisEl.className = `logs-diagnosis reason-${diagnosis.reasonKind || 'unknown'}`;
  if (diagnosisTitleEl) {
    diagnosisTitleEl.textContent = entry.title || 'Диагноз сбоя';
  }
  if (diagnosisReasonEl) {
    diagnosisReasonEl.textContent = DIAGNOSIS_REASON_LABELS[diagnosis.reasonKind] || 'Диагноз сбоя';
    diagnosisReasonEl.hidden = false;
  }
  if (diagnosisSummaryEl) {
    diagnosisSummaryEl.textContent = diagnosis.summary || '';
  }
  if (diagnosisCulpritEl) {
    const culprit = diagnosis.culprit ? String(diagnosis.culprit).trim() : '';
    diagnosisCulpritEl.textContent = culprit ? `Виновник или источник: ${culprit}` : '';
    diagnosisCulpritEl.hidden = !culprit;
  }
  if (diagnosisAdviceEl) {
    diagnosisAdviceEl.textContent = diagnosis.advice ? `Что делать: ${diagnosis.advice}` : '';
    diagnosisAdviceEl.hidden = !diagnosis.advice;
  }
  setDiagnosisStatus('');
  if (diagnosisDetailsEl) {
    const lines = [];
    if (entry.exception) lines.push(`Исключение: ${entry.exception}`);
    if (entry.path) lines.push(`Файл: ${entry.path}`);
    if (Array.isArray(entry.excerpt) && entry.excerpt.length) {
      lines.push('', ...entry.excerpt.slice(0, 12));
    }
    diagnosisDetailsEl.textContent = lines.join('\n');
    diagnosisDetailsEl.hidden = lines.length === 0;
  }

  if (diagnosisActionsEl) {
    diagnosisActionsEl.innerHTML = '';
    const actions = Array.isArray(diagnosis.actions) ? diagnosis.actions : [];
    for (const action of actions) {
      if (!action || !action.kind) continue;
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = `logs-btn small diagnosis-action ${action.kind}`;
      btn.textContent = action.label || (action.kind === 'install' ? 'Установить' : action.kind === 'disable' ? 'Отключить' : 'Удалить');
      btn.disabled = false;
      btn.addEventListener('click', () => runDiagnosisAction(btn, action, entry));
      diagnosisActionsEl.appendChild(btn);
    }
    diagnosisActionsEl.hidden = actions.length === 0;
  }
}

async function loadDiagnosis() {
  const seq = ++diagnosisRequestSeq;
  try {
    const entry = await invoke('latest_crash_diagnosis', { profileId: null });
    if (seq !== diagnosisRequestSeq) return;
    if (!entry) {
      hideDiagnosis();
      return;
    }
    // A launch that ended normally is not a crash: don't show old crash advice.
    try {
      const status = await invoke('get_game_status');
      if (seq !== diagnosisRequestSeq) return;
      if (!status.running && status.lastExit && status.lastExit.code === 0 && entry.source === 'launcher') {
        hideDiagnosis();
        return;
      }
    } catch (_) {}
    renderDiagnosis(entry);
  } catch (_) {
    if (seq === diagnosisRequestSeq) hideDiagnosis();
  }
}

function diagnosisTargetProfile(entry) {
  return entry && entry.profileId ? entry.profileId : null;
}

async function runDiagnosisAction(btn, action, entry) {
  if (!entry || !action) return;
  const profileId = diagnosisTargetProfile(entry);
  if (!profileId) {
    setDiagnosisStatus('Не удалось определить сборку для этого действия.', true);
    return;
  }
  const name = action.fileName || '';
  if (action.kind === 'disable' || action.kind === 'delete') {
    if (!name) {
      setDiagnosisStatus('Не указан файл мода для действия.', true);
      return;
    }
    const verb = action.kind === 'disable' ? 'Отключить' : 'Удалить';
    const suffix =
      action.kind === 'disable'
        ? 'Мод будет переименован в .disabled, и игра перестанет его загружать.'
        : 'Файл мода будет удалён с диска без возможности отмены.';
    const label = action.modTitle || action.modId || name;
    if (!window.confirm(`${verb} мод «${label}»?\n\n${suffix}`)) return;
  }
  const prevLabel = btn.textContent;
  btn.disabled = true;
  btn.textContent = 'Выполняется…';
  setDiagnosisStatus('Выполняем действие…');
  try {
    if (action.kind === 'install') {
      const modId = action.modId || entry.diagnosis.missingModId;
      if (!modId) throw new Error('Не указан идентификатор отсутствующего мода.');
      const result = await invoke('install_missing_mod', { profileId, modId });
      const summary = (result && result.summary) || {};
      const installed = Number(summary.installed) || 0;
      const skipped = Number(summary.skipped) || 0;
      const failed = Number(summary.failed) || 0;
      let text = `Установлено модов и зависимостей: ${installed}`;
      if (skipped) text += `, пропущено: ${skipped}`;
      if (failed) text += `, с ошибкой: ${failed}`;
      text += '. Проверка совместимости обновлена.';
      setDiagnosisStatus(text, failed > 0 && installed === 0);
      if (installed > 0) {
        btn.textContent = 'Установлено';
      } else {
        btn.textContent = prevLabel;
        btn.disabled = false;
      }
    } else if (action.kind === 'disable') {
      await invoke('set_content_enabled', {
        profileId,
        kind: 'mod',
        name,
        enabled: false,
      });
      setDiagnosisStatus(`Мод «${action.modTitle || name}» отключён. Он больше не будет загружаться.`);
      btn.textContent = 'Отключён';
    } else if (action.kind === 'delete') {
      await invoke('delete_installed_content', {
        profileId,
        kind: 'mod',
        name,
      });
      setDiagnosisStatus(`Мод «${action.modTitle || name}» удалён из сборки.`);
      btn.textContent = 'Удалён';
    } else {
      throw new Error('Неизвестное действие диагностики.');
    }
    // Ask the main window to refresh builds, compat, crashes and logs state.
    emit('content:installed', { profileId }).catch(() => {});
  } catch (err) {
    btn.disabled = false;
    btn.textContent = prevLabel;
    const message = err && typeof err === 'object' && err.message ? err.message : String(err || 'Неизвестная ошибка');
    setDiagnosisStatus(`Не удалось выполнить действие: ${message}`, true);
  }
}

if (diagnosisCloseEl) {
  diagnosisCloseEl.addEventListener('click', () => {
    diagnosisDismissedKey = diagnosisKey(currentDiagnosisEntry);
    hideDiagnosis();
  });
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
  diagnosisRequestSeq += 1;
  hideDiagnosis();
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
  setTimeout(() => loadDiagnosis(), 300);
});

listen('game:exit', (event) => {
  const exit = describeExit(event.payload);
  if (exit) setStatus(exit.kind, exit.text);
  else refreshStatus();
  if (exit && exit.kind === 'error') {
    // Crash reports are written right before exit; give the game a moment to flush.
    setTimeout(() => loadDiagnosis(), 700);
  } else if (!exit) {
    setTimeout(() => loadDiagnosis(), 700);
  }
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
  loadDiagnosis();
  filterEl.focus({ preventScroll: true });
})();
