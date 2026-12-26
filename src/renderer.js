const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);

const KIND_LABEL = {
  mod: 'Моды',
  resourcepack: 'Ресурспаки',
  shader: 'Шейдеры',
  modpack: 'Модпаки',
};

const CONTENT_GROUPS = [
  { key: 'mods', kind: 'mod', title: 'Моды', needsLoader: true },
  { key: 'resourcePacks', kind: 'resourcepack', title: 'Ресурспаки', needsLoader: false },
  { key: 'shaders', kind: 'shader', title: 'Шейдеры', needsLoader: false },
];

// Build tabs backed by their own backend commands (servers.dat, saves,
// screenshots, crash reports and zip backups).
const BUILD_EXTRA_TABS = [
  { key: 'servers', title: 'Серверы', emoji: '🌐', cls: 'servers' },
  { key: 'network', title: 'Сетевая игра', emoji: '📡', cls: 'network' },
  { key: 'worlds', title: 'Миры', emoji: '🌍', cls: 'worlds' },
  { key: 'screenshots', title: 'Скриншоты', emoji: '📸', cls: 'shots' },
  { key: 'crashes', title: 'Краши', emoji: '💥', cls: 'crashes' },
  { key: 'backups', title: 'Бэкапы', emoji: '💾', cls: 'backups' },
  { key: 'compat', title: 'Проверка', emoji: '🩺', cls: 'compat' },
];

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------
let loggedIn = false;
let javaOk = false;
let javaDownloadUrl = null;
let playBusy = false;
let profileSaving = false;
let editingProfileId = null;

const Theme = window.VibaTheme;
const settingsDefaults = Theme ? Theme.DEFAULTS : {
  showLogsOnLaunch: false, theme: 'light', accent: '#6750a4', highContrast: false,
  cornerRadius: 20, fontScale: 1, compactDensity: false, animations: true,
  backgroundStyle: 'tonal', compactSidebar: false, fontFamily: 'system', showSnapshots: false,
  elybySkins: true, closeToTray: true, onboarded: false, backgroundPreset: 'none',
  backgroundDim: 18, backgroundBlur: 0,
  autoBackupBeforeLaunch: false, autoBackupScope: 'light', backupKeep: 5,
  compatCheckBeforeLaunch: false, hideToTrayWhileGameRunning: false,
  gameDir: '',
};
let currentSessionProvider = '';

let profilesState = { activeId: '', profiles: [] };
let versionsState = { versions: [], latestRelease: null, latestSnapshot: null };
let settingsState = { ...settingsDefaults };
const detailsCache = new Map();
const loaderCache = new Map();
let javaCheckSeq = 0;
let loaderSeq = 0;
let javaRefreshPromise = null;
let autoJavaDownloading = false;
let gameRunning = false;
let runningProfileId = null;
let editorJavaTimer = null;
let editorJavaEnsure = null;

const contentState = {
  kind: 'mod',
  query: '',
  results: [],
  total: 0,
  offset: 0,
  limit: 20,
  loading: false,
  seq: 0,
  installing: false,
  versionsProject: null,
  versionsKind: 'mod',
  versionsProfileId: null,
  versionsChooser: false,
  versionsChooserFile: null,
  versionsFiltered: false,
  versionsSeq: 0,
  installedSeq: 0,
  categories: new Map(),
  searchTimer: null,
  // When content is opened from a build, every search is locked to that build.
  scopeProfileId: null,
};

const buildsState = {
  seq: 0,
  loading: false,
  data: new Map(),
  ui: new Map(),
  // key `${profileId}::${kind}` -> { loading, loaded, error, data, seq }
  extras: new Map(),
  // profileId -> { loading, error, checkedAt, byKind: { mod: Map(name -> update) } }
  updates: new Map(),
};

// key `${profileId}::${ip}` -> { loading, status }
const serverPingState = new Map();
let serverEditor = null;
let screenshotLightbox = null;
let buildUpdateBusy = false;

const BUILD_TILES_KEY = 'vibauncher.buildTiles';
const BUILD_TAB_ICONS = {
  mods: { emoji: '🧩', cls: 'mods' },
  resourcePacks: { emoji: '🖼️', cls: 'packs' },
  shaders: { emoji: '🌅', cls: 'shaders' },
};
const TILE_COLORS = [
  { name: 'Лазурный', value: '#2563eb' },
  { name: 'Изумрудный', value: '#059669' },
  { name: 'Оранжевый', value: '#ea580c' },
  { name: 'Аметистовый', value: '#9333ea' },
  { name: 'Розовый', value: '#db2777' },
  { name: 'Золотой', value: '#ca8a04' },
  { name: 'Бирюзовый', value: '#0891b2' },
  { name: 'Красный', value: '#dc2626' },
  { name: 'Графитовый', value: '#334155' },
  { name: 'Лесной', value: '#4d7c0f' },
];
const TILE_SHAPES = [
  { id: 'rounded', label: 'Скруглённая' },
  { id: 'square', label: 'Квадрат' },
  { id: 'circle', label: 'Круг' },
  { id: 'leaf', label: 'Лист' },
];
const TILE_SIZES = [
  { id: 'small', label: 'Маленькая' },
  { id: 'medium', label: 'Средняя' },
  { id: 'large', label: 'Большая' },
];
const MC_TILE_ICONS = [
  { id: 'diamond', name: 'Алмаз' },
  { id: 'diamond_sword', name: 'Алмазный меч' },
  { id: 'diamond_pickaxe', name: 'Алмазная кирка' },
  { id: 'diamond_chestplate', name: 'Алмазный нагрудник' },
  { id: 'golden_apple', name: 'Золотое яблоко' },
  { id: 'ender_pearl', name: 'Эндер-жемчуг' },
  { id: 'blaze_rod', name: 'Огненный стержень' },
  { id: 'netherite_ingot', name: 'Незеритовый слиток' },
  { id: 'emerald', name: 'Изумруд' },
  { id: 'redstone', name: 'Красная пыль' },
  { id: 'iron_ingot', name: 'Железный слиток' },
  { id: 'totem_of_undying', name: 'Тотем бессмертия' },
  { id: 'elytra', name: 'Элитры' },
  { id: 'nether_star', name: 'Звезда Нижнего мира' },
  { id: 'enchanted_book', name: 'Зачарованная книга' },
  { id: 'bow', name: 'Лук' },
  { id: 'ender_eye', name: 'Око Эндера' },
  { id: 'heart_of_the_sea', name: 'Сердце моря' },
  { id: 'gold_ingot', name: 'Золотой слиток' },
  { id: 'grass_block_top', name: 'Трава' },
  { id: 'dirt', name: 'Земля' },
  { id: 'stone', name: 'Камень' },
  { id: 'cobblestone', name: 'Булыжник' },
  { id: 'oak_log', name: 'Дубовое бревно' },
  { id: 'diamond_block', name: 'Алмазный блок' },
  { id: 'gold_block', name: 'Золотой блок' },
  { id: 'diamond_ore', name: 'Алмазная руда' },
  { id: 'obsidian', name: 'Обсидиан' },
  { id: 'tnt_side', name: 'ТНТ' },
  { id: 'crafting_table_top', name: 'Верстак' },
  { id: 'bookshelf', name: 'Книжная полка' },
  { id: 'beacon', name: 'Маяк' },
  { id: 'enchanting_table_top', name: 'Стол зачарований' },
  { id: 'glowstone', name: 'Светокамень' },
  { id: 'redstone_block', name: 'Блок редстоуна' },
  { id: 'emerald_block', name: 'Изумрудный блок' },
  { id: 'netherite_block', name: 'Незеритовый блок' },
  { id: 'pumpkin_side', name: 'Тыква' },
  { id: 'melon_side', name: 'Арбуз' },
  { id: 'bedrock', name: 'Бедрок' },
  { id: 'furnace_front', name: 'Печь' },
];
const buildTilesState = { loaded: false, map: {} };
let tileCustomizeProfileId = null;
let tileCustomizeDraft = null;
let selectedBuildId = null;
const HIDDEN_BUILDS_KEY = 'vibauncher.hiddenBuilds';
const hiddenBuildsState = { loaded: false, ids: new Set(), showHidden: false };

// profileId -> Map("kind::projectId" -> { projectId, title, iconUrl, versionIds, fileNames, fromModrinth, kind })
const installedByProfile = new Map();

let currentView = 'builds';
let toastTimer = null;

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------
function loaderName(loader) {
  if (loader === 'fabric') return 'Fabric';
  if (loader === 'forge') return 'Forge';
  if (loader === 'quilt') return 'Quilt';
  if (loader === 'neoforge') return 'NeoForge';
  if (loader === 'optifine') return 'OptiFine';
  return '';
}

// ---------------------------------------------------------------------------
// Category emoji + display labels (used in filters, project cards and builds)
// ---------------------------------------------------------------------------
const CATEGORY_EMOJIS = {
  optimization: '⚡',
  utility: '🔧',
  library: '📚',
  magic: '✨',
  technology: '🛠️',
  decoration: '🎨',
  worldgen: '🌍',
  mobs: '🐾',
  adventure: '🗺️',
  transportation: '🚚',
  food: '🍎',
  equipment: '🛡️',
  'game-mechanics': '🎮',
  management: '📋',
  storage: '📦',
  mining: '⛏️',
  social: '💬',
  cursed: '😈',
  economy: '💰',
  building: '🏗️',
  exploration: '🧭',
  farming: '🌱',
  gadgets: '⚙️',
  armor: '🛡️',
  combat: '⚔️',
  cosmetic: '💄',
  creative: '🎨',
  education: '🎓',
  environment: '🌳',
  lighting: '💡',
  minigames: '🎲',
  challenging: '🔥',
  'extra-large': '🔭',
  lightweight: '🪶',
  multiplayer: '👥',
  quests: '📜',
  'sci-fi': '🚀',
  skyblock: '☁️',
  vanilla: '🍃',
  realistic: '📷',
  simplistic: '⬜',
  themed: '🎭',
  tweaks: '🔧',
  audio: '🔊',
  blocks: '🧱',
  cartoon: '🖌️',
  fonts: '🔤',
  items: '🎒',
  locale: '🌐',
  models: '🧊',
  gui: '🖼️',
  atmosphere: '🌫️',
  bloom: '✨',
  'colored-lighting': '🌈',
  fantasy: '🧚',
  foliage: '🍃',
  'low-end': '🪶',
  'path-tracing': '🔦',
  pbr: '🪞',
  reflections: '🪞',
  'semi-realistic': '🌤️',
  shadows: '🌑',
  stylized: '🎭',
  water: '🌊',
  fabric: '🧵',
  forge: '🔥',
  neoforge: '💠',
  quilt: '🧶',
  minecraft: '🧱',
  client: '🖥️',
  server: '🌐',
  datapack: '📊',
  modded: '🧩',
  modloader: '🔌',
  iris: '🌈',
  optifine: '👁️',
  '8x': '🧩',
  '16x': '🧩',
  '32x': '🧩',
  '64x': '🧩',
  '128x': '🧩',
  '256x': '🧩',
  '512x': '🧩',
};

function categoryEmoji(name) {
  const raw = String(name || '').trim().toLowerCase();
  const key = raw.replace(/_/g, '-');
  if (CATEGORY_EMOJIS[key]) return CATEGORY_EMOJIS[key];
  // Match compound values like "optimization,utility" or "16x-16x".
  const parts = key.split(/[,\s/]+/).filter(Boolean);
  for (const part of parts) {
    if (CATEGORY_EMOJIS[part]) return CATEGORY_EMOJIS[part];
  }
  for (const [needle, emoji] of Object.entries(CATEGORY_EMOJIS)) {
    if (needle.length > 2 && !/^\d/.test(needle) && key.includes(needle)) return emoji;
  }
  return '🏷️';
}

function humanizeCategory(name) {
  const cleaned = String(name || '')
    .trim()
    .replace(/[-_]+/g, ' ')
    .replace(/\s+/g, ' ');
  if (!cleaned) return '';
  return cleaned
    .split(' ')
    .map((word) => {
      const lower = word.toLowerCase();
      if (lower === 'pbr') return 'PBR';
      if (lower === 'gui') return 'GUI';
      return lower.charAt(0).toUpperCase() + lower.slice(1);
    })
    .join(' ');
}

function categoryLabel(name) {
  const emoji = categoryEmoji(name);
  return `${emoji} ${humanizeCategory(name)} ${emoji}`;
}

function categoryChip(name) {
  const chip = document.createElement('span');
  chip.className = 'chip category-chip';
  chip.textContent = categoryLabel(name);
  return chip;
}

function loaderLabelName(loader) {
  if (!loader) return 'Vanilla';
  return loaderName(loader);
}

function formatCount(n) {
  const num = Number(n) || 0;
  if (num >= 1_000_000) return `${(num / 1_000_000).toFixed(1).replace('.', ',')} млн`;
  if (num >= 10_000) return `${Math.round(num / 1000)} тыс.`;
  if (num >= 1000) return `${(num / 1000).toFixed(1).replace('.', ',')} тыс.`;
  return String(num);
}

function formatBytes(bytes) {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n <= 0) return '';
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1).replace('.', ',')} МБ`;
  if (n >= 1024) return `${Math.round(n / 1024)} КБ`;
  return `${n} Б`;
}

function formatMb(bytes) {
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function errorText(err) {
  if (err == null) return 'неизвестная ошибка';
  if (typeof err === 'string') return err;
  if (err.message) return err.message;
  return String(err);
}

function toast(message, type = '') {
  const el = $('toast');
  el.textContent = message;
  el.className = `toast ${type}`.trim();
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    el.hidden = true;
  }, type === 'error' ? 6500 : 4000);
}

// ---------------------------------------------------------------------------
// In-app dialogs (replace native WebView confirm/prompt popups)
// ---------------------------------------------------------------------------
let dialogResolver = null;

function closeDialog(result) {
  const modal = $('dialogModal');
  if (modal) modal.hidden = true;
  navNotifyModalClosed('dialogModal');
  const resolve = dialogResolver;
  dialogResolver = null;
  if (resolve) resolve(result);
}

function uiDialog(opts = {}) {
  const modal = $('dialogModal');
  if (!modal) return Promise.resolve(opts.input ? null : false);
  if (dialogResolver) closeDialog(opts.input ? null : false);
  const {
    title = opts.input ? 'Введите название' : 'Подтверждение',
    message = '',
    confirmLabel = 'ОК',
    cancelLabel = 'Отмена',
    danger = false,
    input = false,
    value = '',
    placeholder = '',
    maxlength = 60,
  } = opts;

  $('dialogTitle').textContent = title;
  $('dialogMessage').textContent = message;
  $('dialogOkBtn').textContent = confirmLabel;
  $('dialogOkBtn').className = `btn ${danger ? 'danger' : 'primary'}`;
  $('dialogCancelBtn').textContent = cancelLabel;
  const inputEl = $('dialogInput');
  inputEl.hidden = !input;
  inputEl.value = value;
  inputEl.placeholder = placeholder;
  inputEl.maxLength = maxlength;
  $('dialogError').hidden = true;
  $('dialogError').textContent = '';

  modal.hidden = false;
  navRegisterModal('dialogModal', () => uiDialog(opts));
  setTimeout(() => {
    if (input) {
      inputEl.focus();
      inputEl.select();
    } else {
      $('dialogOkBtn').focus();
    }
  }, 0);

  return new Promise((resolve) => {
    dialogResolver = resolve;
  });
}

function uiConfirm(message, opts = {}) {
  return uiDialog({
    title: opts.title || 'Подтверждение',
    message,
    confirmLabel: opts.confirmLabel || 'Продолжить',
    cancelLabel: opts.cancelLabel || 'Отмена',
    danger: opts.danger !== false,
  });
}

function uiPrompt(message, opts = {}) {
  return uiDialog({
    title: opts.title || 'Ввод',
    message,
    confirmLabel: opts.confirmLabel || 'Создать',
    input: true,
    value: opts.value || '',
    placeholder: opts.placeholder || '',
    maxlength: opts.maxlength || 40,
  });
}

if ($('dialogOkBtn')) {
  $('dialogOkBtn').addEventListener('click', () => {
    const inputVisible = !$('dialogInput').hidden;
    if (inputVisible) {
      const value = $('dialogInput').value.trim();
      if (!value) {
        $('dialogError').textContent = 'Введите значение.';
        $('dialogError').hidden = false;
        $('dialogInput').focus();
        return;
      }
      closeDialog(value);
    } else {
      closeDialog(true);
    }
  });
  $('dialogCancelBtn').addEventListener('click', () => closeDialog($('dialogInput').hidden ? false : null));
  $('dialogModal').addEventListener('mousedown', (e) => {
    if (e.target === $('dialogModal')) closeDialog($('dialogInput').hidden ? false : null);
  });
  $('dialogInput').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      $('dialogOkBtn').click();
    }
  });
  $('dialogInput').addEventListener('input', () => {
    $('dialogError').hidden = true;
  });
}

function activeProfile() {
  return (
    profilesState.profiles.find((p) => p.id === profilesState.activeId) ||
    profilesState.profiles[0] ||
    null
  );
}

function profileTitle(profile) {
  if (!profile) return '';
  const base = profile.gameVersion || profile.versionId || '';
  if (profile.loader && profile.loader !== 'vanilla') {
    return `${base} + ${loaderName(profile.loader)} ${profile.loaderVersion || ''}`.trim();
  }
  return profile.versionId || base;
}

function profileLaunchVersion(profile) {
  if (!profile) return null;
  return (profile.versionId || profile.gameVersion || '').trim() || null;
}

// ---------------------------------------------------------------------------
// Navigation history + mouse side buttons (Stage 10)
// ---------------------------------------------------------------------------
const NAV_HISTORY_LIMIT = 100;
let navHistory = [{ kind: 'view', view: 'builds', buildId: null }];
let navIndex = 0;
let navApplying = false;
const navModalOpeners = new Map();

const NAV_MODAL_IDS = [
  'dialogModal',
  'logModal',
  'tileCustomizeModal',
  'buildChooserModal',
  'accountModal',
  'buildContextMenu',
  'versionsModal',
  'profileModal',
  'modpackWizard',
  'onboardingModal',
  'commandPalette',
  'serverModal',
  'screenshotModal',
];

function navCurrentEntry() {
  return navHistory[navIndex] || null;
}

function navSameEntry(a, b) {
  if (!a || !b || a.kind !== b.kind) return false;
  if (a.kind === 'view') return a.view === b.view && (a.buildId || null) === (b.buildId || null);
  if (a.kind === 'build') return a.profileId === b.profileId;
  if (a.kind === 'modal') return a.id === b.id;
  return false;
}

function navPush(entry) {
  if (navApplying || !entry) return;
  if (navSameEntry(navCurrentEntry(), entry)) return;
  navHistory = navHistory.slice(0, navIndex + 1);
  navHistory.push(entry);
  if (navHistory.length > NAV_HISTORY_LIMIT) navHistory.shift();
  navIndex = navHistory.length - 1;
}

function navRegisterModal(id, opener) {
  if (!id) return;
  if (typeof opener === 'function') navModalOpeners.set(id, opener);
  if (navApplying) return;
  const current = navCurrentEntry();
  if (current && current.kind === 'modal' && current.id === id) return;
  const openModal = navHistory
    .slice(0, navIndex + 1)
    .reverse()
    .find((e) => e && e.kind === 'modal' && e.id === id);
  if (openModal) return;
  navPush({ kind: 'modal', id });
}

function navNotifyModalClosed(id) {
  if (navApplying) return;
  const current = navCurrentEntry();
  if (current && current.kind === 'modal' && current.id === id && navIndex > 0) {
    navIndex -= 1;
  }
}

function navOnViewChanged(view) {
  navPush({ kind: 'view', view, buildId: null });
}

function closeAllNavModals() {
  if ($('commandPalette') && !$('commandPalette').hidden) closeCommandPalette();
  if ($('dialogModal') && !$('dialogModal').hidden) closeDialog($('dialogInput') && !$('dialogInput').hidden ? null : false);
  if ($('logModal') && !$('logModal').hidden) closeLogModal();
  if ($('tileCustomizeModal') && !$('tileCustomizeModal').hidden) closeTileCustomize();
  if ($('buildChooserModal') && !$('buildChooserModal').hidden) closeBuildChooser();
  if ($('accountModal') && !$('accountModal').hidden) closeAccountModal();
  if ($('buildContextMenu') && !$('buildContextMenu').hidden) closeBuildContextMenu();
  if ($('versionsModal') && !$('versionsModal').hidden) closeVersionsModal();
  if ($('profileModal') && !$('profileModal').hidden) closeEditor();
  if ($('modpackWizard') && !$('modpackWizard').hidden) closeModpackWizard(true);
  if ($('onboardingModal') && !$('onboardingModal').hidden) finishOnboarding();
  if ($('serverModal') && !$('serverModal').hidden) closeServerEditor();
  if ($('screenshotModal') && !$('screenshotModal').hidden) closeScreenshotLightbox();
}

function navApplyEntry(entry) {
  if (!entry) return;
  navApplying = true;
  try {
    closeAllNavModals();
    if (entry.kind === 'view') {
      selectedBuildId = null;
      setView(entry.view);
    } else if (entry.kind === 'build') {
      selectedBuildId = entry.profileId;
      if (currentView !== 'builds') setView('builds');
      else renderBuildsView();
      const view = $('view-builds');
      if (view && typeof view.scrollIntoView === 'function') {
        view.scrollIntoView({ block: 'start' });
      }
    } else if (entry.kind === 'modal') {
      const opener = navModalOpeners.get(entry.id);
      if (opener) {
        try {
          opener();
        } catch (_) {}
      }
    }
  } finally {
    navApplying = false;
  }
}

function navBack() {
  if (navIndex <= 0) return;
  navIndex -= 1;
  navApplyEntry(navCurrentEntry());
}

function navForward() {
  if (navIndex >= navHistory.length - 1) return;
  navIndex += 1;
  navApplyEntry(navCurrentEntry());
}

function isTypingTarget(target) {
  if (!(target instanceof Element)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  if (tag === 'TEXTAREA' || tag === 'SELECT') return true;
  if (tag === 'INPUT') {
    const type = String(target.type || 'text').toLowerCase();
    return !['button', 'checkbox', 'radio', 'submit', 'reset', 'file', 'range', 'color'].includes(type);
  }
  return false;
}

window.addEventListener(
  'mousedown',
  (e) => {
    if (e.button === 3 || e.button === 4) e.preventDefault();
  },
  true
);

window.addEventListener(
  'mouseup',
  (e) => {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    e.stopPropagation();
    if (isTypingTarget(e.target)) return;
    if (e.button === 3) navBack();
    else navForward();
  },
  true
);

window.addEventListener(
  'auxclick',
  (e) => {
    if (e.button === 3 || e.button === 4) e.preventDefault();
  },
  true
);

// ---------------------------------------------------------------------------
// Navigation
// ---------------------------------------------------------------------------
function setView(view) {
  currentView = view;
  navOnViewChanged(view);
  document.querySelectorAll('.view').forEach((el) => {
    el.hidden = el.id !== `view-${view}`;
  });
  document.querySelectorAll('.nav-item').forEach((btn) => {
    btn.classList.toggle('active', btn.dataset.view === view);
  });
  try {
    localStorage.setItem('vibauncher.view', view);
  } catch (_) {}
  if (view === 'content') {
    if (contentState.kind === 'installed') contentState.kind = 'mod';
    // Re-apply filters/notice for the current profile and refresh results.
    renderContentChrome();
    searchContent(true);
  }
  if (view === 'builds') refreshBuildsView();
  if (view === 'stats') loadStatsView();
  if (view === 'settings') refreshStorageCard();
  if (view === 'network') renderNetworkView();
}

function openGlobalContent() {
  contentState.scopeProfileId = null;
  if (!contentState.kind || contentState.kind === 'installed') contentState.kind = 'mod';
  if ($('contentOnlyProfile')) $('contentOnlyProfile').checked = false;
  setView('content');
}

document.querySelectorAll('.nav-item').forEach((btn) => {
  btn.addEventListener('click', () => {
    if (btn.dataset.view === 'builds') selectedBuildId = null;
    if (btn.dataset.view === 'content') openGlobalContent();
    else setView(btn.dataset.view);
  });
});

let elyPending = null;

function setElyStatus(text, isError = false) {
  const el = $('elyStatus');
  if (!el) return;
  el.textContent = text || '';
  el.hidden = !text;
  el.classList.toggle('error', !!text && !!isError);
}

function resetElyForm(clearFields = false) {
  elyPending = null;
  if ($('ely2faRow')) $('ely2faRow').hidden = true;
  if ($('ely2faCode')) $('ely2faCode').value = '';
  if (clearFields) {
    if ($('elyLogin')) $('elyLogin').value = '';
    if ($('elyPassword')) $('elyPassword').value = '';
  }
  if ($('elyLoginBtn')) {
    $('elyLoginBtn').disabled = false;
    $('elyLoginBtn').textContent = 'Войти';
  }
  if ($('ely2faBtn')) {
    $('ely2faBtn').disabled = false;
    $('ely2faBtn').textContent = 'Подтвердить код';
  }
  setElyStatus('');
}

// ---------------------------------------------------------------------------
// Saved accounts list (multiple accounts, quick switching)
// ---------------------------------------------------------------------------
let savedAccountsState = [];
let savedAccountsSeq = 0;
let accountAddMode = false;
let lastAccountSession = { loggedIn: false };

function updateAccountAddUi() {
  if ($('addAccountBtn')) $('addAccountBtn').hidden = accountAddMode;
  if ($('cancelAccountAddBtn')) $('cancelAccountAddBtn').hidden = !accountAddMode;
  if ($('accountAddNote')) $('accountAddNote').hidden = !accountAddMode;
  if (accountAddMode) {
    if ($('loginArea')) $('loginArea').hidden = false;
    if ($('accountLoggedIn')) $('accountLoggedIn').hidden = true;
  }
}

function startAccountAdd() {
  accountAddMode = true;
  resetElyForm(true);
  if ($('accountStatus')) {
    $('accountStatus').textContent = 'Выберите способ входа для нового аккаунта.';
  }
  if ($('loginBtn')) {
    $('loginBtn').disabled = false;
    $('loginBtn').textContent = 'Войти через Microsoft';
  }
  if ($('offlineName')) $('offlineName').value = '';
  updateAccountAddUi();
}

function cancelAccountAdd() {
  accountAddMode = false;
  resetElyForm(true);
  renderSession(lastAccountSession);
}

function finishAccountAdd(session) {
  accountAddMode = false;
  resetElyForm(true);
  renderSession(session);
  toast('Аккаунт добавлен и активирован. Прежний аккаунт сохранён в списке.', 'success');
}

function savedAccountProviderLabel(provider) {
  if (provider === 'elyby') return 'Ely.by';
  if (provider === 'offline') return 'Офлайн-режим';
  return 'Microsoft';
}

async function loadSavedAccounts() {
  const seq = ++savedAccountsSeq;
  try {
    const list = await invoke('list_accounts');
    if (seq !== savedAccountsSeq) return;
    savedAccountsState = Array.isArray(list) ? list : [];
    renderSavedAccounts();
  } catch (_) {
    // Saved accounts list is auxiliary: ignore errors while the modal is closed.
  }
}

function renderSavedAccounts() {
  const box = $('savedAccounts');
  const list = $('savedAccountsList');
  if (!box || !list) return;
  const accounts = Array.isArray(savedAccountsState) ? savedAccountsState : [];
  box.hidden = accounts.length === 0;
  if ($('savedAccountsCount')) {
    $('savedAccountsCount').textContent = accounts.length
      ? `(${accounts.length})`
      : '';
  }
  list.innerHTML = '';
  for (const acc of accounts) {
    const row = document.createElement('div');
    row.className = `saved-account-row${acc.active ? ' active' : ''}`;
    row.dataset.accountId = acc.id;

    const avatar = document.createElement('span');
    avatar.className = 'avatar';
    avatar.textContent = (acc.username || '?').trim().charAt(0).toUpperCase() || '?';
    row.appendChild(avatar);

    const info = document.createElement('div');
    info.className = 'account-info saved-account-info';
    const nameLine = document.createElement('div');
    nameLine.className = 'saved-account-name-line';
    const name = document.createElement('strong');
    name.textContent = acc.username || 'Игрок';
    nameLine.appendChild(name);
    const badge = document.createElement('span');
    badge.className = `provider-badge${acc.provider === 'elyby' ? ' ely' : ' plain'}`;
    badge.textContent = savedAccountProviderLabel(acc.provider);
    nameLine.appendChild(badge);
    if (acc.active) {
      const chip = document.createElement('span');
      chip.className = 'saved-account-active-chip';
      chip.textContent = 'активен';
      nameLine.appendChild(chip);
    }
    info.appendChild(nameLine);
    const sub = document.createElement('span');
    sub.className = 'muted small';
    sub.textContent = acc.uuid || '';
    info.appendChild(sub);
    row.appendChild(info);

    if (!acc.active) {
      const switchBtn = document.createElement('button');
      switchBtn.type = 'button';
      switchBtn.className = 'btn small tonal';
      switchBtn.textContent = 'Войти';
      switchBtn.title = `Переключиться на аккаунт «${acc.username}» без ввода пароля`;
      switchBtn.addEventListener('click', () => switchSavedAccount(acc, switchBtn));
      row.appendChild(switchBtn);
    }

    const removeBtn = document.createElement('button');
    removeBtn.type = 'button';
    removeBtn.className = 'icon-btn saved-account-remove';
    removeBtn.textContent = '✕';
    removeBtn.title = 'Удалить аккаунт из сохранённых';
    removeBtn.setAttribute('aria-label', `Удалить аккаунт «${acc.username}»`);
    removeBtn.addEventListener('click', () => removeSavedAccount(acc));
    row.appendChild(removeBtn);

    list.appendChild(row);
  }
}

async function switchSavedAccount(acc, btn) {
  if (!acc || !acc.id) return;
  try {
    if (btn) {
      btn.disabled = true;
      btn.textContent = 'Вход…';
    }
    const session = await invoke('switch_account', { id: acc.id });
    resetElyForm(true);
    renderSession(session);
    toast(`Аккаунт «${acc.username}» активирован.`, 'success');
  } catch (err) {
    toast(`Не удалось переключить аккаунт: ${errorText(err)}`, 'error');
    if (btn) {
      btn.disabled = false;
      btn.textContent = 'Войти';
    }
  }
  loadSavedAccounts();
}

async function removeSavedAccount(acc) {
  if (!acc || !acc.id) return;
  const ok = await uiConfirm(
    `Удалить аккаунт «${acc.username}» (${savedAccountProviderLabel(acc.provider)}) из сохранённых?`,
    { title: 'Удалить аккаунт?', confirmLabel: 'Удалить', danger: true }
  );
  if (!ok) return;
  try {
    const wasActive = !!acc.active;
    const summaries = await invoke('remove_account', { id: acc.id });
    savedAccountsState = Array.isArray(summaries) ? summaries : [];
    renderSavedAccounts();
    if (wasActive) {
      resetElyForm(true);
      renderSession({ loggedIn: false });
    }
    toast(`Аккаунт «${acc.username}» удалён из сохранённых.`);
  } catch (err) {
    toast(`Не удалось удалить аккаунт: ${errorText(err)}`, 'error');
  }
  loadSavedAccounts();
}

function openAccountModal() {
  const modal = $('accountModal');
  if (modal) {
    modal.hidden = false;
    navRegisterModal('accountModal', () => openAccountModal());
  }
  accountAddMode = false;
  resetElyForm(false);
  updateAccountAddUi();
  loadSavedAccounts();
}
function closeAccountModal() {
  const modal = $('accountModal');
  if (modal) modal.hidden = true;
  navNotifyModalClosed('accountModal');
  accountAddMode = false;
  resetElyForm(true);
  updateAccountAddUi();
}

$('sideAccount').addEventListener('click', () => openAccountModal());
if ($('addAccountBtn')) $('addAccountBtn').addEventListener('click', startAccountAdd);
if ($('cancelAccountAddBtn')) $('cancelAccountAddBtn').addEventListener('click', cancelAccountAdd);
if ($('closeAccountModalBtn')) $('closeAccountModalBtn').addEventListener('click', closeAccountModal);
if ($('accountModal')) {
  $('accountModal').addEventListener('mousedown', (e) => {
    if (e.target === $('accountModal')) closeAccountModal();
  });
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------
function sessionModeLabel(session) {
  const provider = (session && session.provider) || (session && session.offline ? 'offline' : 'microsoft');
  if (provider === 'offline') return 'Офлайн-режим';
  if (provider === 'elyby') return 'Ely.by';
  return 'Microsoft';
}

function renderElySkinsHint() {
  const hint = $('elySkinsHint');
  if (!hint) return;
  if (currentSessionProvider === 'elyby') {
    hint.textContent =
      'Аккаунт Ely.by активен: переключатель действует при следующем запуске игры.';
  } else if (loggedIn) {
    hint.textContent =
      'Сейчас вы вошли не через Ely.by — переключатель начнёт действовать после входа через Ely.by.';
  } else {
    hint.textContent = 'Переключатель начнёт действовать после входа через Ely.by.';
  }
}

function renderSession(session) {
  const ok = !!(session && session.loggedIn);
  let name = '';
  let mode = '';
  let errMsg = '';
  let provider = '';

  if (ok) {
    loggedIn = true;
    name = session.username || 'Игрок';
    provider = session.provider || (session.offline ? 'offline' : 'microsoft');
    mode = sessionModeLabel({ ...session, provider });
  } else {
    loggedIn = false;
    errMsg =
      (session && session.error) ||
      'Войдите через Microsoft или Ely.by — или используйте офлайн-режим.';
  }
  currentSessionProvider = provider;

  const initial = ok ? name.trim().charAt(0).toUpperCase() || '?' : '?';
  $('sideAvatar').textContent = initial;
  $('sideAccountName').textContent = ok ? name : 'Гость';
  $('sideAccountMode').textContent = ok ? mode : 'вход не выполнен';

  $('accountLoggedIn').hidden = !ok;
  $('loginArea').hidden = ok;
  if ($('accountProviderBadge')) {
    $('accountProviderBadge').hidden = !(ok && provider === 'elyby');
  }
  if (ok) {
    $('accountAvatar').textContent = initial;
    $('accountName').textContent = name;
    $('accountMode').textContent = mode;
    $('settingsAccount').textContent = `${name} (${mode})`;
  } else {
    $('accountStatus').textContent = errMsg;
    $('settingsAccount').textContent = 'Вход не выполнен';
    $('loginBtn').disabled = false;
    $('loginBtn').textContent = 'Войти через Microsoft';
    $('offlineRow').hidden = false;
  }
  renderElySkinsHint();
  lastAccountSession = ok
    ? { ...session, loggedIn: true }
    : { loggedIn: false, error: errMsg };
  updateAccountAddUi();
  updatePlayState();
  loadSavedAccounts();
}

async function refreshSession() {
  $('accountStatus').textContent = 'Проверка входа…';
  $('loginBtn').disabled = true;
  try {
    renderSession(await invoke('get_session'));
  } catch (err) {
    renderSession({ loggedIn: false, error: errorText(err) });
  }
}

function openExternal(url) {
  invoke('open_external_url', { url }).catch((err) => toast(errorText(err), 'error'));
}

$('loginBtn').addEventListener('click', async () => {
  resetElyForm(false);
  $('loginBtn').disabled = true;
  $('loginBtn').textContent = 'Откроется окно Microsoft…';
  $('accountStatus').textContent = 'Завершите вход в открывшемся окне Microsoft.';
  try {
    const res = await invoke('login_microsoft');
    if (accountAddMode) {
      if (res && res.loggedIn) {
        finishAccountAdd(res);
        return;
      }
      $('loginBtn').disabled = false;
      $('loginBtn').textContent = 'Войти через Microsoft';
      $('accountStatus').textContent =
        (res && res.error) || 'Не удалось войти через Microsoft.';
      return;
    }
    renderSession(res);
  } catch (err) {
    if (accountAddMode) {
      $('loginBtn').disabled = false;
      $('loginBtn').textContent = 'Войти через Microsoft';
      $('accountStatus').textContent = errorText(err);
      return;
    }
    renderSession({ loggedIn: false, error: errorText(err) });
  }
});

$('offlineBtn').addEventListener('click', async () => {
  const username = $('offlineName').value.trim();
  try {
    const res = await invoke('offline_login', { username });
    if (accountAddMode) {
      if (res && res.loggedIn) {
        finishAccountAdd(res);
        return;
      }
      $('accountStatus').textContent =
        (res && res.error) || 'Не удалось войти в офлайн-режиме.';
      return;
    }
    renderSession(res);
  } catch (err) {
    if (accountAddMode) {
      $('accountStatus').textContent = errorText(err);
      return;
    }
    renderSession({ loggedIn: false, error: errorText(err) });
  }
});

$('offlineName').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') $('offlineBtn').click();
});

let elyBusy = false;

async function submitElyLogin(twoFactorCode) {
  if (elyBusy) return;
  const pending = twoFactorCode
    ? elyPending
    : { username: $('elyLogin').value.trim(), password: $('elyPassword').value };
  if (!pending || !pending.username || !pending.password) {
    setElyStatus('Введите логин (или почту) и пароль Ely.by.', true);
    return;
  }
  if (twoFactorCode && !String(twoFactorCode).trim()) {
    setElyStatus('Введите код двухфакторной аутентификации.', true);
    $('ely2faCode').focus();
    return;
  }
  elyBusy = true;
  $('elyLoginBtn').disabled = true;
  $('ely2faBtn').disabled = true;
  if (twoFactorCode) {
    $('ely2faBtn').textContent = 'Проверка…';
    setElyStatus('Проверяем код…');
  } else {
    $('elyLoginBtn').textContent = 'Вход…';
    setElyStatus('Подключаемся к Ely.by…');
  }
  try {
    const res = await invoke('login_elyby', {
      username: pending.username,
      password: pending.password,
      twoFactorCode: twoFactorCode ? String(twoFactorCode).trim() : null,
    });
    const status = (res && res.status) || 'error';
    if (status === 'ok' && res.session) {
      if (accountAddMode) {
        finishAccountAdd(res.session);
        return;
      }
      resetElyForm(true);
      renderSession(res.session);
      toast('Вход выполнен через Ely.by.');
      return;
    }
    if (status === 'two_factor_required') {
      elyPending = pending;
      $('ely2faRow').hidden = false;
      $('ely2faCode').value = '';
      setElyStatus(
        (res && res.message) || 'Введите код двухфакторной аутентификации.',
        false
      );
      $('ely2faCode').focus();
    } else if (status === 'invalid_two_factor') {
      elyPending = pending;
      $('ely2faRow').hidden = false;
      setElyStatus((res && res.message) || 'Неверный код двухфакторной аутентификации.', true);
      $('ely2faCode').focus();
      $('ely2faCode').select();
    } else {
      if (!twoFactorCode) elyPending = null;
      setElyStatus((res && res.message) || 'Не удалось войти через Ely.by.', true);
    }
  } catch (err) {
    setElyStatus(errorText(err), true);
  } finally {
    elyBusy = false;
    $('elyLoginBtn').disabled = false;
    $('elyLoginBtn').textContent = 'Войти';
    $('ely2faBtn').disabled = false;
    $('ely2faBtn').textContent = 'Подтвердить код';
  }
}

if ($('elyLoginBtn')) {
  $('elyLoginBtn').addEventListener('click', () => submitElyLogin(null));
  $('ely2faBtn').addEventListener('click', () => submitElyLogin($('ely2faCode').value));
  $('ely2faCancelBtn').addEventListener('click', () => resetElyForm(false));
  for (const id of ['elyLogin', 'elyPassword']) {
    $(id).addEventListener('keydown', (e) => {
      if (e.key === 'Enter') $('elyLoginBtn').click();
    });
  }
  $('ely2faCode').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') $('ely2faBtn').click();
  });
  $('elyRegisterBtn').addEventListener('click', () => openExternal('https://account.ely.by/register'));
  $('elySkinsLink').addEventListener('click', () => openExternal('https://ely.by/skins'));
}

$('logoutBtn').addEventListener('click', async () => {
  try {
    resetElyForm(true);
    renderSession(await invoke('logout'));
    toast('Вы вышли из аккаунта. Он остался в списке сохранённых — удалить можно через ✕.');
  } catch (err) {
    renderSession({ loggedIn: false, error: errorText(err) });
  }
});

// ---------------------------------------------------------------------------
// Java check
// ---------------------------------------------------------------------------
function renderJavaStatus(found, requiredMajor, result, message) {
  const dot = $('javaDot');
  if (found) {
    dot.className = 'dot ok';
    const text = `Java ${result.major} • ${result.path}`;
    $('javaStatus').textContent = text;
    $('javaStatus').title = text;
    $('setJavaStatus').textContent = text;
    $('setJavaStatus').title = text;
  } else {
    dot.className = 'dot bad';
    const hint = message || `Java ${requiredMajor} не найдена. Установите JDK ${requiredMajor}.`;
    $('javaStatus').textContent = hint;
    $('javaStatus').title = hint;
    $('setJavaStatus').textContent = hint;
    $('setJavaStatus').title = hint;
  }
}

function preferredJavaRelease(requiredMajor) {
  const req = Number(requiredMajor) || 25;
  if (req <= 8) return 8;
  if (req <= 11) return 11;
  if (req <= 17) return 17;
  if (req <= 21) return 21;
  if (req <= 25) return 25;
  return req;
}

function isJavaSuitable(requiredMajor, major) {
  const req = Number(requiredMajor) || 25;
  const found = Number(major) || 0;
  if (found < req) return false;
  if (req <= 16) return found <= preferredJavaRelease(req);
  return true;
}

function setJavaStatusText(text) {
  $('javaStatus').textContent = text;
  $('javaStatus').title = text;
  $('setJavaStatus').textContent = text;
  $('setJavaStatus').title = text;
}

function showJavaDownloadButtons(requiredMajor, preferred, urls) {
  if (!urls || urls.length === 0) return;
  javaDownloadUrl = urls[0].url;
  const label = `Скачать Java ${preferred || requiredMajor}`;
  $('javaDownloadBtn').textContent = label;
  $('javaDownloadBtn').hidden = false;
  $('setJavaDownloadBtn').textContent = `${label} (${urls[0].name})`;
  $('setJavaDownloadBtn').hidden = false;
}

function refreshJavaForProfile(autoEnsure = true) {
  const run = runJavaRefresh(autoEnsure);
  javaRefreshPromise = run;
  const clear = () => {
    if (javaRefreshPromise === run) javaRefreshPromise = null;
  };
  run.then(clear, clear);
  return run;
}

async function runJavaRefresh(autoEnsure) {
  const seq = ++javaCheckSeq;
  autoJavaDownloading = false;
  const profile = activeProfile();
  const versionId = profileLaunchVersion(profile);
  javaOk = false;
  javaDownloadUrl = null;
  $('javaDownloadBtn').hidden = true;
  $('setJavaDownloadBtn').hidden = true;
  $('javaDot').className = 'dot';
  updatePlayState();

  if (!profile || !versionId) {
    setJavaStatusText('Нет активной сборки.');
    preserveJavaNeutralStatus();
    return;
  }

  $('javaDot').className = 'dot';
  setJavaStatusText('Определение требований версии…');

  let requiredMajor = 25;
  try {
    const details = await getVersionDetails(versionId);
    if (seq !== javaCheckSeq) return;
    if (details && details.javaMajor) requiredMajor = details.javaMajor;
  } catch (_) {}
  if (seq !== javaCheckSeq) return;

  const preferred = preferredJavaRelease(requiredMajor);
  setJavaStatusText(`Проверка Java ${preferred}…`);

  let findResult = null;
  try {
    findResult = await invoke('find_java', { requiredMajor });
    if (seq !== javaCheckSeq) return;
  } catch (err) {
    if (seq !== javaCheckSeq) return;
    if (!autoEnsure) {
      renderJavaStatus(false, requiredMajor, null, `Не удалось проверить Java: ${errorText(err)}`);
      updatePlayState();
      return;
    }
  }

  const suitable = findResult && findResult.found && isJavaSuitable(requiredMajor, findResult.major);
  if (suitable) {
    javaOk = true;
    renderJavaStatus(true, requiredMajor, findResult);
    updatePlayState();
    return;
  }

  let ensureError = null;
  if (autoEnsure) {
    autoJavaDownloading = true;
    $('javaDot').className = 'dot';
    setJavaStatusText(`Скачивание Java ${preferred} (Temurin JRE)…`);
    try {
      const ensured = await invoke('ensure_java', { requiredMajor });
      if (seq !== javaCheckSeq) return;
      if (ensured && ensured.found && isJavaSuitable(requiredMajor, ensured.major)) {
        autoJavaDownloading = false;
        javaOk = true;
        renderJavaStatus(true, requiredMajor, ensured);
        updatePlayState();
        return;
      }
      ensureError = (ensured && ensured.hint) || `Java ${preferred} не установлена.`;
    } catch (err) {
      if (seq !== javaCheckSeq) return;
      ensureError = errorText(err);
    }
    autoJavaDownloading = false;
  }

  javaOk = false;
  const base = findResult || {};
  const fallbackHint = `Java ${preferred} не найдена. Установите JDK ${preferred}.`;
  const hint = ensureError
    ? `Не удалось скачать Java ${preferred}: ${ensureError}`
    : base.hint || fallbackHint;
  renderJavaStatus(false, requiredMajor, base, hint);
  showJavaDownloadButtons(requiredMajor, preferred, base.downloadUrls || []);
  updatePlayState();
}

function preserveJavaNeutralStatus() {
  $('javaDot').className = 'dot';
}

function onJavaDownload() {
  if (javaDownloadUrl) {
    invoke('open_java_download', { url: javaDownloadUrl }).catch(() => {});
  }
}

$('javaDownloadBtn').addEventListener('click', onJavaDownload);
$('setJavaDownloadBtn').addEventListener('click', onJavaDownload);
$('javaRetryBtn').addEventListener('click', () => refreshJavaForProfile(true));
$('setJavaRetryBtn').addEventListener('click', () => refreshJavaForProfile(true));

// ---------------------------------------------------------------------------
// Versions & profiles
// ---------------------------------------------------------------------------
async function getVersionDetails(versionId, force = false) {
  if (!versionId) return null;
  if (!force && detailsCache.has(versionId)) return detailsCache.get(versionId);
  try {
    const d = await invoke('get_version_details', { versionId });
    detailsCache.set(versionId, d);
    return d;
  } catch (err) {
    return { id: versionId, exists: false, javaMajor: 25, installed: false, error: errorText(err) };
  }
}

function versionTitle(v) {
  const tags = [];
  if (!v.custom && v.id === versionsState.latestRelease) tags.push('последняя');
  if (v.versionType === 'snapshot') tags.push('снапшот');
  else if (!v.custom && v.versionType && v.versionType !== 'release') tags.push(v.versionType);
  if (v.custom) tags.push(loaderName(v.versionType) || 'моды');
  if (v.installed) tags.push('установлена');
  return v.id + (tags.length ? ` (${tags.join(', ')})` : '');
}

// Version lists mirror Modrinth: every release from the newest down to 1.0.
// Snapshots and older builds appear only when "Показывать снапшоты" is enabled.
function isModernReleaseVersion(id) {
  const m = /^(\d+)\.(\d+)/.exec(String(id || ''));
  return !!m && Number(m[1]) >= 1;
}

function isModernSnapshotVersion(id) {
  const m = /^(\d{2})w(\d{2})[a-z]$/i.exec(String(id || ''));
  if (!m) return false;
  const year = Number(m[1]);
  const week = Number(m[2]);
  return year > 11 || (year === 11 && week >= 48);
}

function versionVisibleInUi(v) {
  if (!v || !v.id || v.custom) return false;
  if (v.versionType === 'snapshot') return !!settingsState.showSnapshots && isModernSnapshotVersion(v.id);
  if (v.versionType === 'release' || !v.versionType) return isModernReleaseVersion(v.id);
  return false;
}

function visibleUiVersions() {
  return (versionsState.versions || []).filter(versionVisibleInUi);
}

async function loadVersions(refresh = false) {
  try {
    versionsState = await invoke('list_versions', { refresh });
    if (versionsState.latestRelease) {
      updateHomeSubtitle();
    }
    if (!$('profileModal').hidden) populateVersionSelect($('pfVersion').value);
    populateVersionFilter();
  } catch (err) {
    versionsState = { versions: [], latestRelease: null, latestSnapshot: null };
    $('status').textContent = `Не удалось загрузить список версий: ${errorText(err)}`;
    $('status').className = 'status-line error';
  }
}

function updateHomeSubtitle() {
  const sub = $('subtitle');
  if (!sub) return;
  const profile = activeProfile();
  if (!profile) {
    sub.textContent = 'Minecraft Java Edition';
    return;
  }
  const version = profile.gameVersion || profile.versionId || '—';
  if (profile.loader && profile.loader !== 'vanilla') {
    const loader = [loaderName(profile.loader), profile.loaderVersion].filter(Boolean).join(' ');
    sub.textContent = `Minecraft ${version} · ${loader || loaderName(profile.loader)}`;
  } else {
    sub.textContent = `Minecraft ${profile.versionId || version}`;
  }
}

function renderProfiles() {
  const active = activeProfile();
  updateHomeSubtitle();
  const select = $('profileSelect');
  select.innerHTML = '';
  for (const p of profilesState.profiles) {
    const opt = document.createElement('option');
    opt.value = p.id;
    opt.textContent = `${p.name} — ${profileTitle(p)}`;
    select.appendChild(opt);
  }
  if (active) {
    select.value = active.id;
    const parts = [];
    parts.push(
      active.loader && active.loader !== 'vanilla'
        ? `Minecraft ${active.gameVersion} + ${loaderName(active.loader)} ${active.loaderVersion}`
        : `Minecraft ${active.versionId || active.gameVersion}`
    );
    parts.push(`ОЗУ ${active.minMemoryMb}–${active.maxMemoryMb} МБ`);
    parts.push(
      active.separateDir
        ? `отдельный инстанс${active.instanceName ? ' «' + active.instanceName + '»' : ''}`
        : 'общая папка игры'
    );
    $('profileSummary').textContent = parts.join(' • ');
  } else {
    $('profileSummary').textContent = '';
  }
  $('deleteProfileBtn').hidden = false;
  $('deleteProfileBtn').disabled = false;
  renderBuildsPanel();
  updateContentFilterLabel();
  updatePlayState();
}

async function loadProfiles() {
  try {
    profilesState = await invoke('get_profiles');
  } catch (err) {
    profilesState = { activeId: '', profiles: [] };
    toast(`Не удалось загрузить профили: ${errorText(err)}`, 'error');
  }
  renderProfiles();
}

function onActiveProfileChanged() {
  renderProfiles();
  refreshJavaForProfile(true);
  if (currentView === 'content') {
    if (contentState.scopeProfileId && !scopedProfile()) contentState.scopeProfileId = null;
    clearTimeout(contentState.searchTimer);
    contentState.searchTimer = null;
    renderContentChrome();
    searchContent(true);
  }
  if (currentView === 'builds') refreshBuildsView();
  if (currentView === 'settings') refreshStorageCard();
  if (currentView === 'network') {
    if (
      networkViewState.profileId &&
      !profilesState.profiles.some((p) => p.id === networkViewState.profileId)
    ) {
      networkViewState.profileId = null;
    }
    networkViewState.loaded = false;
    networkViewState.loadedKey = '';
    renderNetworkView();
  }
}

$('profileSelect').addEventListener('change', async () => {
  try {
    profilesState = await invoke('set_active_profile', { id: $('profileSelect').value });
  } catch (err) {
    toast(`Не удалось выбрать профиль: ${errorText(err)}`, 'error');
  }
  onActiveProfileChanged();
});

$('newProfileBtn').addEventListener('click', () => {
  openEditor(null, {});
});

$('editProfileBtn').addEventListener('click', () => {
  const active = activeProfile();
  if (active) openEditor(active, active);
});

async function deleteBuildProfile(profile) {
  if (!profile || !profile.id) return false;
  if (profileSaving) return false;
  if (gameRunning && runningProfileId === profile.id) {
    toast('Нельзя удалить сборку, пока игра запущена. Закройте игру и попробуйте снова.', 'error');
    return false;
  }
  const ok = await uiConfirm(
    `Удалить сборку «${profile.name}»? Файлы игры, инстансы и сохранения удалены не будут.`,
    { title: 'Удалить сборку?', confirmLabel: 'Удалить', danger: true }
  );
  if (!ok) return false;
  try {
    profilesState = await invoke('delete_profile', { id: profile.id });
    detailsCache.delete(profile.versionId || profile.gameVersion || '');
    if (selectedBuildId === profile.id) selectedBuildId = null;
    const tiles = loadBuildTiles();
    if (tiles.map[profile.id]) {
      delete tiles.map[profile.id];
      saveBuildTiles();
    }
    onActiveProfileChanged();
    toast(`Сборка «${profile.name}» удалена.`);
    return true;
  } catch (err) {
    toast(`Не удалось удалить сборку: ${errorText(err)}`, 'error');
    return false;
  }
}

$('deleteProfileBtn').addEventListener('click', async () => {
  const active = activeProfile();
  if (!active) return;
  await deleteBuildProfile(active);
});

let duplicateBusy = false;

async function duplicateBuild(profile) {
  if (!profile || !profile.id || duplicateBusy) return null;
  duplicateBusy = true;
  toast(
    profile.separateDir
      ? `Копирование сборки «${profile.name}» вместе с папкой инстанса…`
      : `Создание копии сборки «${profile.name}»…`
  );
  try {
    const res = await invoke('duplicate_profile', { id: profile.id });
    profilesState = res.profiles;
    const copy = res.profile;
    selectedBuildId = copy.id;
    onActiveProfileChanged();
    if (copy && copy.id) reloadBuildProfile(copy.id);
    toast(
      res.copied
        ? `Создана копия «${copy.name}»: папка сборки полностью скопирована.`
        : `Создана копия «${copy.name}».`,
      'success'
    );
    return copy;
  } catch (err) {
    toast(`Не удалось создать копию сборки: ${errorText(err)}`, 'error');
    return null;
  } finally {
    duplicateBusy = false;
  }
}

$('buildsNewBtn').addEventListener('click', () => {
  openEditor(null, {});
});
$('buildsRefreshBtn').addEventListener('click', () => refreshBuildsView());
$('buildsImportBtn').addEventListener('click', pickAndImportModpack);
$('buildsDropzone').addEventListener('click', pickAndImportModpack);

// ---------------------------------------------------------------------------
// Profile editor modal
// ---------------------------------------------------------------------------
function populateVersionSelect(selectedId) {
  const list = visibleUiVersions().slice();
  const needed = selectedId || versionsState.latestRelease ||
    (list[0] && list[0].id) || (versionsState.versions[0] && versionsState.versions[0].id) || '';
  if (needed && !list.some((v) => v.id === needed)) {
    const known = versionsState.versions.find((v) => v.id === needed);
    list.unshift(
      known || { id: needed, versionType: 'release', installed: false, custom: false }
    );
  }
  const select = $('pfVersion');
  select.innerHTML = '';
  if (list.length === 0) {
    const opt = document.createElement('option');
    opt.value = needed;
    opt.textContent = needed || 'Нет доступных версий';
    select.appendChild(opt);
    return;
  }
  for (const v of list) {
    const opt = document.createElement('option');
    opt.value = v.id;
    opt.textContent = versionTitle(v);
    select.appendChild(opt);
  }
  if (needed) select.value = needed;
}

function setProfileInfo(text, isError = false) {
  const el = $('pfVersionInfo');
  el.textContent = text || '';
  el.className = `hint span-2${isError ? ' error' : ''}`;
}

function invokeWithTimeout(promise, ms, message) {
  let timer = null;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(message)), ms);
  });
  return Promise.race([promise, timeout]).finally(() => {
    if (timer) clearTimeout(timer);
  });
}

async function refreshLoaderVersions(preferred) {
  const loader = $('pfLoader').value;
  const gameVersion = $('pfVersion').value;
  $('pfLoaderHint').className = 'hint span-2';
  const retryBtn = $('pfLoaderRetryBtn');
  if (retryBtn) retryBtn.hidden = true;
  if (loader === 'vanilla') {
    $('pfLoaderVersionWrap').hidden = true;
    $('pfLoaderHint').textContent = '';
    return;
  }
  $('pfLoaderVersionWrap').hidden = false;
  $('pfLoaderHint').textContent = `Загрузка списка версий ${loaderName(loader)} для ${gameVersion}…`;
  $('pfLoaderHint').classList.remove('error');
  const seq = ++loaderSeq;
  const select = $('pfLoaderVersion');
  // Keep the select clickable at all times: a slow network must never lock the
  // editor field. Show a loading option while the request is in flight.
  select.disabled = false;
  select.innerHTML = '';
  const loadingOpt = document.createElement('option');
  loadingOpt.value = '';
  loadingOpt.textContent = `Загрузка ${loaderName(loader)}…`;
  select.appendChild(loadingOpt);
  select.value = '';
  try {
    const key = `${loader}:${gameVersion}`;
    let list = loaderCache.get(key);
    if (!list) {
      list = await invokeWithTimeout(
        invoke('list_loaders', { loader, gameVersion }),
        25000,
        'сервер не ответил за 25 секунд'
      );
      loaderCache.set(key, list);
    }
    if (seq !== loaderSeq) return;
    select.innerHTML = '';
    if (!list || list.length === 0) {
      const none = document.createElement('option');
      none.value = '';
      none.textContent = `${loaderName(loader)} недоступен для ${gameVersion}`;
      select.appendChild(none);
      $('pfLoaderHint').textContent = `${loaderName(loader)} пока не поддерживает Minecraft ${gameVersion}. Выберите другую версию или загрузчик.`;
      $('pfLoaderHint').classList.add('error');
      return;
    }
    for (const l of list) {
      const opt = document.createElement('option');
      opt.value = l.version;
      opt.textContent =
        l.version +
        (l.recommended ? ' (рекомендуется)' : l.stable ? ' (стабильная)' : ' (последняя)');
      select.appendChild(opt);
    }
    if (preferred && list.some((l) => l.version === preferred)) {
      select.value = preferred;
    } else {
      const recommendedItem = list.find((l) => l.recommended && l.stable) || list.find((l) => l.recommended);
      if (recommendedItem) select.value = recommendedItem.version;
      else select.selectedIndex = 0;
    }
    $('pfLoaderHint').textContent =
      loader === 'forge'
        ? 'Forge устанавливается официальным установщиком (может занять несколько минут) при сохранении профиля или первом запуске.'
        : loader === 'neoforge'
        ? 'NeoForge устанавливается официальным установщиком (может занять несколько минут) при сохранении профиля или первом запуске.'
        : loader === 'optifine'
        ? 'OptiFine устанавливается автоматически при сохранении профиля или первом запуске (нужна базовая версия Minecraft и Java).'
        : loader === 'quilt'
        ? 'Quilt будет установлен автоматически при сохранении профиля или первом запуске.'
        : 'Fabric будет установлен автоматически при сохранении профиля или первом запуске.';
  } catch (err) {
    if (seq !== loaderSeq) return;
    select.innerHTML = '';
    const failed = document.createElement('option');
    failed.value = '';
    failed.textContent = `Не удалось загрузить список ${loaderName(loader)}`;
    select.appendChild(failed);
    const hint = $('pfLoaderHint');
    hint.className = 'hint span-2 error';
    const reason = errorText(err);
    hint.textContent = `Не удалось получить список версий: ${reason}. Нажмите ↻ рядом с полем, чтобы повторить.`;
    if (retryBtn) retryBtn.hidden = false;
  } finally {
    if (seq === loaderSeq) select.disabled = false;
  }
}

if ($('pfLoaderRetryBtn')) {
  $('pfLoaderRetryBtn').addEventListener('click', () => {
    loaderCache.delete(`${$('pfLoader').value}:${$('pfVersion').value}`);
    refreshLoaderVersions(null);
  });
}

function scheduleEditorJavaEnsure(versionId) {
  clearTimeout(editorJavaTimer);
  editorJavaTimer = null;
  if (!versionId) return;
  editorJavaTimer = setTimeout(() => {
    editorJavaTimer = null;
    if ($('profileModal').hidden || $('pfVersion').value !== versionId) return;
    ensureEditorJava(versionId, { silent: true })
      .then((res) => {
        if ($('profileModal').hidden || profileSaving || $('pfVersion').value !== versionId) return;
        updateEditorVersionInfo(res && res.ok ? `Java ${res.preferred} готова` : '');
      })
      .catch((err) => {
        if ($('profileModal').hidden || profileSaving || $('pfVersion').value !== versionId) return;
        const d = detailsCache.get(versionId);
        const req = d && d.javaMajor ? d.javaMajor : 25;
        setProfileInfo(
          `Не удалось автоматически скачать Java ${preferredJavaRelease(req)}: ${errorText(err)}. Повторим при сохранении.`,
          true
        );
      });
  }, 500);
}

async function ensureEditorJava(versionId, { silent = false } = {}) {
  if (!versionId) throw new Error('версия Minecraft не выбрана');
  const details = await getVersionDetails(versionId);
  const requiredMajor = details && details.javaMajor ? details.javaMajor : 25;
  const preferred = preferredJavaRelease(requiredMajor);
  const key = `${versionId}:${requiredMajor}`;
  if (editorJavaEnsure && editorJavaEnsure.key === key) {
    return editorJavaEnsure.promise;
  }
  const promise = (async () => {
    if (!silent) setProfileInfo(`Проверка Java ${preferred}…`);
    let findRes = null;
    try {
      findRes = await invoke('find_java', { requiredMajor });
    } catch (_) {}
    if (findRes && findRes.found && isJavaSuitable(requiredMajor, findRes.major)) {
      return { ok: true, requiredMajor, preferred, already: true };
    }
    if (!silent) setProfileInfo(`Скачивание Java ${preferred} (Temurin JRE)…`);
    const ensured = await invoke('ensure_java', { requiredMajor });
    if (ensured && ensured.found && isJavaSuitable(requiredMajor, ensured.major)) {
      return { ok: true, requiredMajor, preferred, already: false };
    }
    throw new Error((ensured && ensured.hint) || `Java ${preferred} не установлена.`);
  })();
  editorJavaEnsure = { key, versionId, requiredMajor, preferred, promise };
  try {
    return await promise;
  } finally {
    if (editorJavaEnsure && editorJavaEnsure.promise === promise) editorJavaEnsure = null;
  }
}

async function updateEditorVersionInfo(note = '') {
  const versionId = $('pfVersion').value;
  if (!versionId) {
    setProfileInfo('');
    return;
  }
  if (!profileSaving) setProfileInfo(`Проверка версии ${versionId}…`);
  const d = await getVersionDetails(versionId);
  if ($('pfVersion').value !== versionId) return;
  if (profileSaving) return;
  if (!d) {
    setProfileInfo(note || '');
    return;
  }
  if (!d.exists) {
    setProfileInfo(`Версия ${versionId} не найдена в списке Mojang.`, true);
    return;
  }
  const preferred = preferredJavaRelease(d.javaMajor || 25);
  const parts = [
    `Требуется Java ${d.javaMajor}+`,
    `Java ${preferred} скачается автоматически при необходимости`,
  ];
  parts.push(
    d.installed
      ? 'файлы версии уже установлены'
      : 'версия не установлена — файлы скачаются при первом запуске'
  );
  if (d.inheritsFrom) parts.push(`наследует ${d.inheritsFrom}`);
  if (note) parts.push(note);
  setProfileInfo(parts.join(' • '));
}

function openEditor(profile, base) {
  editingProfileId = profile ? profile.id : null;
  const p = profile || base || {};
  $('profileModalTitle').textContent = profile ? 'Редактировать профиль' : 'Новый профиль';
  $('pfName').value = profile ? p.name || '' : 'Новый профиль';
  const baseVersion =
    p.gameVersion || p.versionId || versionsState.latestRelease || visibleUiVersions()[0]?.id || '';
  populateVersionSelect(baseVersion);
  $('pfLoader').value = p.loader || 'vanilla';
  $('pfSeparate').checked = profile ? !!p.separateDir : p.separateDir !== false;
  $('pfInstanceName').value = p.instanceName || '';
  $('pfMinMem').value = p.minMemoryMb ?? 1024;
  $('pfMaxMem').value = p.maxMemoryMb ?? 4096;
  $('pfWidth').value = p.width ?? 854;
  $('pfHeight').value = p.height ?? 480;
  $('pfJvmArgs').value = p.jvmArgs || '';
  $('pfGameArgs').value = p.gameArgs || '';
  $('pfLoaderHint').textContent = '';
  $('pfLoaderHint').className = 'hint span-2';
  if ($('pfLoaderRetryBtn')) $('pfLoaderRetryBtn').hidden = true;
  clearTimeout(editorJavaTimer);
  editorJavaTimer = null;
  editorJavaEnsure = null;
  $('saveProfileBtn').disabled = false;
  $('profileModal').hidden = false;
  navRegisterModal('profileModal', () => openEditor(profile, base));
  if (p.loader && p.loader !== 'vanilla') {
    refreshLoaderVersions(p.loaderVersion);
  } else {
    $('pfLoaderVersionWrap').hidden = true;
  }
  updateEditorVersionInfo();
  refreshEditorRamInfo();
  scheduleEditorJavaEnsure($('pfVersion').value);
  $('pfName').focus();
}

let editorSystemRamBytes = 0;
async function refreshEditorRamInfo() {
  const label = $('pfSystemRam');
  const btn = $('pfRecommendRamBtn');
  if (!label) return;
  try {
    const bytes = await invoke('get_system_memory');
    editorSystemRamBytes = Number(bytes) || 0;
    const gb = editorSystemRamBytes / (1024 ** 3);
    label.textContent = `ОЗУ системы: ${gb.toFixed(1)} ГБ`;
    if (btn) btn.disabled = !editorSystemRamBytes;
    if (!editorSystemRamBytes && $('pfRamHint')) {
      $('pfRamHint').textContent = 'Не удалось определить объём ОЗУ.';
    }
  } catch (err) {
    editorSystemRamBytes = 0;
    label.textContent = 'ОЗУ системы: не удалось определить';
    if (btn) btn.disabled = true;
    if ($('pfRamHint')) $('pfRamHint').textContent = errorText(err);
  }
}

function recommendEditorRam() {
  if (!editorSystemRamBytes) return;
  const totalMb = editorSystemRamBytes / (1024 * 1024);
  const max = Math.min(8192, Math.max(2048, Math.round((totalMb / 2) / 512) * 512));
  const min = Math.min(1024, max);
  $('pfMinMem').value = min;
  $('pfMaxMem').value = max;
  if ($('pfRamHint')) {
    $('pfRamHint').textContent = `Рекомендовано: ${min}–${max} МБ (около половины ОЗУ, максимум 8 ГБ).`;
  }
}

if ($('pfRecommendRamBtn')) {
  $('pfRecommendRamBtn').addEventListener('click', recommendEditorRam);
}

function closeEditor() {
  editingProfileId = null;
  $('profileModal').hidden = true;
  navNotifyModalClosed('profileModal');
  loaderSeq++;
  clearTimeout(editorJavaTimer);
  editorJavaTimer = null;
  editorJavaEnsure = null;
}

$('pfVersion').addEventListener('change', () => {
  updateEditorVersionInfo();
  if ($('pfLoader').value !== 'vanilla') refreshLoaderVersions(null);
  scheduleEditorJavaEnsure($('pfVersion').value);
});

$('pfLoader').addEventListener('change', () => refreshLoaderVersions(null));

$('cancelProfileBtn').addEventListener('click', () => closeEditor());
$('closeProfileModalBtn').addEventListener('click', () => closeEditor());

$('saveProfileBtn').addEventListener('click', async () => {
  if (profileSaving) return;
  const name = $('pfName').value.trim();
  if (!name) {
    setProfileInfo('Укажите название профиля.', true);
    return;
  }
  const loader = $('pfLoader').value;
  const gameVersion = $('pfVersion').value;
  if (!gameVersion) {
    setProfileInfo('Выберите версию Minecraft.', true);
    return;
  }
  const minMem = parseInt($('pfMinMem').value, 10);
  const maxMem = parseInt($('pfMaxMem').value, 10);
  if (!Number.isFinite(minMem) || !Number.isFinite(maxMem) || minMem < 256 || maxMem < 256) {
    setProfileInfo('Минимальный объём ОЗУ — 256 МБ.', true);
    return;
  }
  if (minMem > maxMem) {
    setProfileInfo('Минимальное ОЗУ больше максимального.', true);
    return;
  }

  profileSaving = true;
  $('saveProfileBtn').disabled = true;
  const previousIds = new Set(profilesState.profiles.map((p) => p.id));
  try {
    // Automatically prepare (and if needed download) the Java required by the
    // chosen Minecraft version before installing a loader or saving the build.
    clearTimeout(editorJavaTimer);
    editorJavaTimer = null;
    let javaWarning = '';
    setProfileInfo(`Подготовка Java для Minecraft ${gameVersion}…`);
    try {
      await ensureEditorJava(gameVersion, { silent: false });
    } catch (javaErr) {
      if (loader === 'forge' || loader === 'neoforge' || loader === 'optifine') {
        throw new Error(
          `Не удалось подготовить Java для ${loaderName(loader)}: ${errorText(javaErr)}`
        );
      }
      javaWarning = errorText(javaErr);
    }
    let loaderVersion = '';
    let versionId = gameVersion;
    if (loader !== 'vanilla') {
      loaderVersion = $('pfLoaderVersion').value;
      if (!loaderVersion) {
        throw new Error(`Выберите версию ${loaderName(loader)}.`);
      }
      const existing = editingProfileId
        ? profilesState.profiles.find((p) => p.id === editingProfileId)
        : null;
      const sameLoader =
        existing &&
        existing.loader === loader &&
        existing.gameVersion === gameVersion &&
        existing.loaderVersion === loaderVersion &&
        existing.versionId;
      let alreadyInstalled = false;
      if (sameLoader) {
        const d = await getVersionDetails(existing.versionId, true);
        alreadyInstalled = !!(d && d.installed);
      }
      if (sameLoader && alreadyInstalled) {
        versionId = existing.versionId;
      } else {
        setProfileInfo(`Установка ${loaderName(loader)} ${loaderVersion} для Minecraft ${gameVersion}…`);
        const res = await invoke('install_loader', { loader, gameVersion, loaderVersion });
        versionId = res.versionId;
        loaderVersion = res.loaderVersion || loaderVersion;
        detailsCache.delete(versionId);
        loaderCache.clear();
        await loadVersions(false);
      }
    }

    const profile = {
      id: editingProfileId || '',
      name,
      loader,
      gameVersion,
      versionId,
      loaderVersion,
      separateDir: $('pfSeparate').checked,
      instanceName: $('pfInstanceName').value.trim(),
      minMemoryMb: minMem,
      maxMemoryMb: maxMem,
      width: Math.max(0, parseInt($('pfWidth').value, 10) || 0),
      height: Math.max(0, parseInt($('pfHeight').value, 10) || 0),
      jvmArgs: $('pfJvmArgs').value.trim(),
      gameArgs: $('pfGameArgs').value.trim(),
    };

    let file = await invoke('save_profile', { profile });
    const saved = file.profiles.find((p) => !previousIds.has(p.id));
    if (saved) {
      file = await invoke('set_active_profile', { id: saved.id });
    }
    profilesState = file;
    detailsCache.delete(versionId);
    closeEditor();
    onActiveProfileChanged();
    if (javaWarning) {
      toast(`Профиль «${name}» сохранён. Java скачается при первом запуске: ${javaWarning}`, 'error');
    } else {
      toast(`Профиль «${name}» сохранён.`, 'success');
    }
  } catch (err) {
    setProfileInfo(`Ошибка: ${errorText(err)}`, true);
  } finally {
    profileSaving = false;
    $('saveProfileBtn').disabled = false;
  }
});

// ---------------------------------------------------------------------------
// Launch
// ---------------------------------------------------------------------------
function updatePlayState() {
  const disabled = !(loggedIn && javaOk) || playBusy;
  const playBtn = $('playBtn');
  if (playBtn) playBtn.disabled = disabled;
  if ($('playBtnLabel')) $('playBtnLabel').textContent = playBusy ? 'Запуск…' : 'Играть';
  document.querySelectorAll('[data-play-profile]').forEach((btn) => {
    btn.disabled = disabled;
    btn.textContent = playBusy ? 'Запуск…' : '▶ Играть';
  });
}

function setProgress(payload) {
  const wrap = $('progressWrap');
  if (!payload) return;
  wrap.hidden = false;
  const fill = $('progressFill');
  const label = $('progressLabel');
  fill.classList.remove('error', 'done', 'indeterminate');
  label.textContent = payload.label || '';
  if (payload.stage === 'error') {
    fill.classList.add('error');
    fill.style.width = '100%';
    return;
  }
  if (payload.stage === 'done') {
    fill.classList.add('done');
    fill.style.width = '100%';
    return;
  }
  if (payload.total > 0 && payload.progress >= 0) {
    const pct = Math.min(100, Math.floor((payload.progress / payload.total) * 100));
    fill.style.width = `${pct}%`;
    if (payload.stage === 'assets') {
      label.textContent = `${payload.label} — ${pct}% (${formatMb(payload.progress)} / ${formatMb(
        payload.total
      )})`;
    } else {
      label.textContent = `${payload.label} — ${pct}%`;
    }
  } else {
    fill.style.width = '100%';
    fill.classList.add('indeterminate');
  }
}

function hideLaunchProgress() {
  const wrap = $('progressWrap');
  if (wrap) wrap.hidden = true;
  const fill = $('progressFill');
  if (fill) {
    fill.classList.remove('indeterminate', 'error', 'done');
    fill.style.width = '';
    fill.style.animation = '';
  }
  const label = $('progressLabel');
  if (label) label.textContent = '';
}

async function runPreLaunchCompatCheck(profile) {
  try {
    let report = await invoke('check_profile_compat', { profileId: profile.id });
    const attempted = new Set();
    for (let round = 0; round < 6; round += 1) {
      const errors = ((report && report.findings) || []).filter((f) => f.severity === 'error');
      if (!errors.length) return true;
      const missing = errors.filter((f) => f.missingMod && !attempted.has(f.missingMod));
      if (missing.length) {
        const unique = [];
        const seen = new Set();
        for (const f of missing) {
          if (seen.has(f.missingMod)) continue;
          seen.add(f.missingMod);
          unique.push(f);
        }
        const preview = unique
          .slice(0, 6)
          .map((f) => `• ${f.title}: ${f.message}`)
          .join('\n');
        const ok = await uiConfirm(
          `Перед запуском не хватает зависимостей модов (${unique.length}):\n\n${preview}${unique.length > 6 ? '\n…' : ''}\n\nУстановить их с Modrinth вместе с зависимостями и повторить проверку?`,
          {
            title: 'Отсутствуют зависимости модов',
            confirmLabel: 'Установить и проверить',
            cancelLabel: 'Не запускать',
            danger: false,
          }
        );
        if (!ok) return false;
        let installed = 0;
        let failed = 0;
        for (const f of unique) {
          attempted.add(f.missingMod);
          try {
            const res = await invoke('install_missing_mod', {
              profileId: profile.id,
              modId: f.missingMod,
            });
            const summary = (res && res.summary) || {};
            installed += Number(summary.installed) || 0;
            failed += Number(summary.failed) || 0;
          } catch (_) {
            failed += 1;
          }
        }
        if (installed > 0) {
          toast(
            `Установлено модов и зависимостей: ${installed}${failed ? `, с ошибкой: ${failed}` : ''}. Проверка повторена.`,
            failed ? 'error' : 'success'
          );
          invalidateProfileExtras(profile.id);
          if (currentView === 'builds') renderBuildsView();
        } else {
          toast('Не удалось установить недостающие зависимости.', 'error');
        }
        try {
          report = await invoke('check_profile_compat', { profileId: profile.id });
        } catch (_) {
          return true;
        }
        continue;
      }
      const preview = errors.slice(0, 5).map((f) => `• ${f.title}: ${f.message}`).join('\n');
      const ok = await uiConfirm(
        `Проверка нашла критичные проблемы (${errors.length}):\n\n${preview}${errors.length > 5 ? '\n…' : ''}\n\nВсё равно запустить игру?`,
        { title: 'Проблемы совместимости модов', confirmLabel: 'Всё равно запустить', danger: true }
      );
      return ok;
    }
    return true;
  } catch (_) {
    return true;
  }
}

async function playGame(quickPlay = null) {
  if (playBusy) return;
  if (!loggedIn || !javaOk) {
    updatePlayState();
    return;
  }
  const profile = activeProfile();
  if (
    profile &&
    settingsState.compatCheckBeforeLaunch &&
    profile.loader &&
    !['vanilla', 'optifine'].includes(String(profile.loader).toLowerCase())
  ) {
    const proceed = await runPreLaunchCompatCheck(profile);
    if (!proceed) return;
  }
  playBusy = true;
  updatePlayState();
  $('status').textContent = `Подготовка запуска (${profile ? profileTitle(profile) : 'Minecraft'})…`;
  $('status').className = 'status-line';
  $('progressWrap').hidden = false;
  $('progressFill').className = 'progress-fill indeterminate';
  $('progressFill').style.width = '100%';
  $('progressLabel').textContent = 'Подготовка…';

  try {
    const result = await invoke('play_game', {
      profileId: profile ? profile.id : null,
      quickPlay: quickPlay || null,
    });
    if (result && result.started) {
      // If the process already exited (instant crash) while play_game was
      // resolving, game:exit has cleaned up the state — don't resurrect it.
      if (!playBusy) return;
      gameRunning = true;
      runningProfileId = profile ? profile.id : profilesState.activeId || null;
      hideLaunchProgress();
      $('status').textContent = 'Игра запущена.';
      $('status').className = 'status-line ok';
      startLanPortPolling(runningProfileId);
      renderBuildsView();
    } else {
      playBusy = false;
      gameRunning = false;
      runningProfileId = null;
      stopLanPortPolling();
      const msg = (result && result.error) || 'неизвестная ошибка';
      hideLaunchProgress();
      $('status').textContent = `Не удалось запустить: ${msg}`;
      $('status').className = 'status-line error';
      updatePlayState();
      onLaunchOutcome(profile ? profile.id : profilesState.activeId || null);
      renderBuildsView();
    }
  } catch (err) {
    playBusy = false;
    gameRunning = false;
    runningProfileId = null;
    stopLanPortPolling();
    hideLaunchProgress();
    $('status').textContent = `Не удалось запустить: ${errorText(err)}`;
    $('status').className = 'status-line error';
    updatePlayState();
    onLaunchOutcome(profile ? profile.id : profilesState.activeId || null);
    renderBuildsView();
  }
}

$('playBtn').addEventListener('click', () => playGame());

function openLogsWindow() {
  invoke('open_logs_window').catch((err) => toast(errorText(err), 'error'));
}
$('homeLogsBtn').addEventListener('click', openLogsWindow);
$('settingsOpenLogsBtn').addEventListener('click', openLogsWindow);
if ($('buildsLogsBtn')) $('buildsLogsBtn').addEventListener('click', openLogsWindow);

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------
function settingsSavedFlash(text = 'Сохранено') {
  const el = $('settingsSaved');
  el.textContent = text;
  clearTimeout(el._timer);
  el._timer = setTimeout(() => {
    el.textContent = '';
  }, 2500);
}

const THEME_LABELS = {
  system: 'как в системе',
  light: 'светлая',
  dark: 'тёмная',
  nothing: 'Nothing (чёрно-белая, шрифт Ndot)',
};

function updateAppearanceLabels(s = settingsState) {
  const status = $('settingsThemeStatus');
  if (status) {
    const mode = Theme ? Theme.resolveMode(s.theme) : s.theme;
    const suffix = s.theme === 'system' ? ` (сейчас ${mode === 'dark' ? 'тёмная' : 'светлая'})` : '';
    status.textContent = `Тема: ${THEME_LABELS[s.theme] || s.theme}${suffix}`;
  }
  if ($('setCornerRadiusValue')) $('setCornerRadiusValue').textContent = String(s.cornerRadius);
  if ($('setFontScaleValue')) $('setFontScaleValue').textContent = String(Math.round(s.fontScale * 100));
  if ($('setAccentValue')) $('setAccentValue').textContent = s.accent;
}

function buildAccentSwatches() {
  const wrap = $('accentSwatches');
  if (!wrap) return;
  wrap.innerHTML = '';
  const presets = (Theme && Theme.ACCENT_PRESETS) || [settingsDefaults.accent];
  for (const color of presets) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'swatch';
    btn.dataset.accent = color;
    btn.title = color;
    btn.setAttribute('aria-label', `Акцент ${color}`);
    btn.style.setProperty('--swatch-color', color);
    btn.addEventListener('click', () => persistSettings({ accent: color }));
    wrap.appendChild(btn);
  }
}

function updateSidebarCollapseButton() {
  const btn = $('sidebarCollapseBtn');
  if (!btn) return;
  const compact = !!settingsState.compactSidebar;
  btn.textContent = compact ? '›' : '‹';
  btn.title = compact ? 'Развернуть панель' : 'Свернуть панель до иконок';
  btn.setAttribute('aria-label', btn.title);
  btn.setAttribute('aria-expanded', compact ? 'false' : 'true');
}

function renderSettings() {
  if (Theme) settingsState = Theme.normalize(settingsState);
  if (!$('setShowLogs')) return;

  $('setShowLogs').checked = !!settingsState.showLogsOnLaunch;
  if ($('setShowSnapshots')) $('setShowSnapshots').checked = !!settingsState.showSnapshots;
  if ($('setElybySkins')) $('setElybySkins').checked = settingsState.elybySkins !== false;
  if ($('setCloseToTray')) $('setCloseToTray').checked = settingsState.closeToTray !== false;
  renderElySkinsHint();

  document.querySelectorAll('#setThemeSegment .seg-btn').forEach((btn) => {
    btn.classList.toggle('active', btn.dataset.themeChoice === settingsState.theme);
  });

  buildAccentSwatches();
  document.querySelectorAll('#accentSwatches .swatch').forEach((sw) => {
    sw.classList.toggle('active', sw.dataset.accent === settingsState.accent);
  });
  $('setAccentCustom').value = settingsState.accent;

  $('setBackgroundStyle').value = settingsState.backgroundStyle;
  if ($('setFontFamily')) {
    $('setFontFamily').value = settingsState.theme === 'nothing' ? 'nothing' : settingsState.fontFamily;
    $('setFontFamily').disabled = settingsState.theme === 'nothing';
    $('setFontFamily').title =
      settingsState.theme === 'nothing'
        ? 'В теме Nothing фирменный шрифт Ndot встроен автоматически'
        : 'Выберите шрифт интерфейса';
  }
  $('setCornerRadius').value = String(settingsState.cornerRadius);
  $('setFontScale').value = String(settingsState.fontScale);
  $('setCompactSidebar').checked = !!settingsState.compactSidebar;
  $('setCompactDensity').checked = !!settingsState.compactDensity;
  $('setAnimations').checked = !!settingsState.animations;
  if ($('setHighContrast')) $('setHighContrast').checked = !!settingsState.highContrast;
  if ($('setCompatCheck')) $('setCompatCheck').checked = !!settingsState.compatCheckBeforeLaunch;
  if ($('setHideToTrayGame')) {
    $('setHideToTrayGame').checked = !!settingsState.hideToTrayWhileGameRunning;
  }
  const autoBackupChecks = document.querySelectorAll('.backup-auto-checkbox');
  autoBackupChecks.forEach((el) => {
    el.checked = !!settingsState.autoBackupBeforeLaunch;
  });
  if (document.querySelector('.backup-auto-row .backup-scope-select')) {
    document.querySelector('.backup-auto-row .backup-scope-select').value = settingsState.autoBackupScope || 'light';
  }
  if (document.querySelector('.backup-keep-input')) {
    document.querySelector('.backup-keep-input').value = String(settingsState.backupKeep || 5);
  }

  renderWallpaperControls();
  updateAppearanceLabels(settingsState);
  if (Theme) Theme.apply(settingsState, { persist: false });
  updateSidebarCollapseButton();
  refreshGameDirLabel();
}

async function refreshGameDirLabel() {
  const label = $('setGameDir');
  if (label) {
    try {
      const dir = await invoke('get_default_game_dir');
      if (dir) label.textContent = dir;
    } catch (_) {}
  }
  const custom = !!(settingsState && String(settingsState.gameDir || '').trim());
  if ($('resetGameDirBtn')) $('resetGameDirBtn').hidden = !custom;
  if ($('gameDirHint')) {
    $('gameDirHint').textContent = custom
      ? 'Используется своя папка игры. Нажмите «Сбросить», чтобы вернуться к папке по умолчанию.'
      : 'Здесь хранятся версии, библиотеки, моды и миры. После смены папки списки версий и содержимое сборок обновятся; уже установленные файлы никуда не переносятся.';
  }
}

async function onGameDirChanged() {
  detailsCache.clear();
  loaderCache.clear();
  buildsState.data = new Map();
  await loadVersions(false);
  await loadProfiles();
  onActiveProfileChanged();
}

if ($('pickGameDirBtn')) {
  $('pickGameDirBtn').addEventListener('click', async () => {
    try {
      const picked = await invoke('pick_game_folder');
      if (!picked) return;
      const ok = await persistSettings({ gameDir: picked });
      if (ok) {
        await onGameDirChanged();
        toast('Папка игры изменена.');
      }
    } catch (err) {
      toast(`Не удалось выбрать папку игры: ${errorText(err)}`, 'error');
    }
  });
}

if ($('resetGameDirBtn')) {
  $('resetGameDirBtn').addEventListener('click', async () => {
    const ok = await persistSettings({ gameDir: '' });
    if (ok) {
      await onGameDirChanged();
      toast('Вернулась папка игры по умолчанию.');
    }
  });
}

function previewSettings(patch) {
  const next = Theme ? Theme.normalize({ ...settingsState, ...patch }) : { ...settingsState, ...patch };
  if (Theme) Theme.apply(next, { persist: false });
  updateAppearanceLabels(next);
}

async function loadSettings() {
  try {
    const loaded = await invoke('get_settings');
    settingsState = Theme ? Theme.normalize(loaded) : { ...settingsDefaults, ...loaded };
  } catch (err) {
    settingsState = Theme ? Theme.normalize(Theme.current ? Theme.current() : {}) : { ...settingsDefaults };
    toast(`Не удалось загрузить настройки: ${errorText(err)}`, 'error');
  }
  renderSettings();
}

async function persistSettings(patch) {
  const next = Theme ? Theme.normalize({ ...settingsState, ...patch }) : { ...settingsState, ...patch };
  try {
    const saved = await invoke('save_settings', { settings: next });
    settingsState = Theme ? Theme.normalize(saved || next) : saved || next;
    if (Theme) Theme.persist(settingsState);
    renderSettings();
    settingsSavedFlash();
    return true;
  } catch (err) {
    renderSettings();
    toast(`Не удалось сохранить настройки: ${errorText(err)}`, 'error');
    return false;
  }
}

$('setShowLogs').addEventListener('change', () => {
  persistSettings({ showLogsOnLaunch: $('setShowLogs').checked });
});

if ($('setShowSnapshots')) {
  $('setShowSnapshots').addEventListener('change', async () => {
    const ok = await persistSettings({ showSnapshots: $('setShowSnapshots').checked });
    if (!ok) return;
    if (!$('profileModal').hidden) populateVersionSelect($('pfVersion').value);
    populateVersionFilter();
    renderContentFilterChips();
  });
}

if ($('setElybySkins')) {
  $('setElybySkins').addEventListener('change', () => {
    persistSettings({ elybySkins: $('setElybySkins').checked });
  });
}

if ($('setCloseToTray')) {
  $('setCloseToTray').addEventListener('change', async () => {
    const ok = await persistSettings({ closeToTray: $('setCloseToTray').checked });
    if (ok) {
      toast(
        $('setCloseToTray').checked
          ? 'Окно будет сворачиваться в системный трей.'
          : 'Окно будет закрывать лаунчер как обычно.'
      );
    }
  });
}

document.querySelectorAll('#setThemeSegment .seg-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    const choice = btn.dataset.themeChoice;
    const patch = { theme: choice };
    if (choice === 'nothing') {
      patch.fontFamily = 'nothing';
    } else if (settingsState.theme === 'nothing' && settingsState.fontFamily === 'nothing') {
      patch.fontFamily = 'system';
    }
    persistSettings(patch);
  });
});

if ($('setFontFamily')) {
  $('setFontFamily').addEventListener('change', () => {
    persistSettings({ fontFamily: $('setFontFamily').value });
  });
}

$('setAccentCustom').addEventListener('input', () => {
  previewSettings({ accent: $('setAccentCustom').value });
});
$('setAccentCustom').addEventListener('change', () => {
  persistSettings({ accent: $('setAccentCustom').value });
});

$('setBackgroundStyle').addEventListener('change', () => {
  persistSettings({ backgroundStyle: $('setBackgroundStyle').value });
});

$('setCornerRadius').addEventListener('input', () => {
  previewSettings({ cornerRadius: Number($('setCornerRadius').value) });
});
$('setCornerRadius').addEventListener('change', () => {
  persistSettings({ cornerRadius: Number($('setCornerRadius').value) });
});

$('setFontScale').addEventListener('input', () => {
  previewSettings({ fontScale: Number($('setFontScale').value) });
});
$('setFontScale').addEventListener('change', () => {
  persistSettings({ fontScale: Number($('setFontScale').value) });
});

for (const [id, key] of [
  ['setCompactSidebar', 'compactSidebar'],
  ['setCompactDensity', 'compactDensity'],
  ['setAnimations', 'animations'],
  ['setHighContrast', 'highContrast'],
  ['setCompatCheck', 'compatCheckBeforeLaunch'],
  ['setHideToTrayGame', 'hideToTrayWhileGameRunning'],
]) {
  $(id).addEventListener('change', () => {
    persistSettings({ [key]: $(id).checked });
  });
}

if ($('sidebarCollapseBtn')) {
  $('sidebarCollapseBtn').addEventListener('click', () => {
    persistSettings({ compactSidebar: !settingsState.compactSidebar });
  });
}

$('setResetAppearance').addEventListener('click', () => {
  const d = Theme ? Theme.DEFAULTS : settingsDefaults;
  if (Theme && Theme.backgroundImage && Theme.backgroundImage()) Theme.clearBackgroundImage();
  persistSettings({
    theme: d.theme,
    accent: d.accent,
    fontFamily: d.fontFamily,
    highContrast: d.highContrast,
    cornerRadius: d.cornerRadius,
    fontScale: d.fontScale,
    compactDensity: d.compactDensity,
    animations: d.animations,
    backgroundStyle: d.backgroundStyle,
    compactSidebar: d.compactSidebar,
    backgroundPreset: d.backgroundPreset,
    backgroundDim: d.backgroundDim,
    backgroundBlur: d.backgroundBlur,
  });
});

// ---------------------------------------------------------------------------
// Content browser
// ---------------------------------------------------------------------------
function scopedProfile() {
  if (!contentState.scopeProfileId) return null;
  return profilesState.profiles.find((p) => p.id === contentState.scopeProfileId) || null;
}

function contentProfile() {
  return scopedProfile() || activeProfile();
}

// ---------------------------------------------------------------------------
// Installed index (per profile): which Modrinth projects are present
// ---------------------------------------------------------------------------
function installedEntryKey(kind, projectId) {
  return `${kind}::${projectId}`;
}

function getInstalledEntry(profile, kind, projectId) {
  if (!profile || !projectId) return null;
  const state = installedByProfile.get(profile.id);
  return state ? state.entries.get(installedEntryKey(kind, projectId)) || null : null;
}

function normalizeMetaSet(value) {
  if (!value) return [];
  const list = Array.isArray(value) ? value : value instanceof Set ? [...value] : [];
  return list.map((v) => String(v || '').trim().toLowerCase()).filter(Boolean);
}

// An installed file counts for the selected game version/loader only when Modrinth
// metadata confirms compatibility. Files without metadata (local/manual) stay visible.
function installedEntryCompatible(entry, filters, kind) {
  if (!entry) return false;
  const f = filters || {};
  const gameVersion = String(f.gameVersion || '').trim().toLowerCase();
  if (gameVersion && entry.gameVersions && entry.gameVersions.size) {
    if (!entry.gameVersions.has(gameVersion)) return false;
  }
  const usesLoader = kind === 'mod' || kind === 'modpack';
  const loader = String(f.loader || '').trim().toLowerCase();
  if (usesLoader && loader && entry.loaders && entry.loaders.size) {
    if (!entry.loaders.has(loader)) return false;
  }
  return true;
}

function isProjectInstalled(profile, kind, projectId, filters) {
  const entry = getInstalledEntry(profile, kind, projectId);
  if (!entry) return false;
  const activeFilters = filters || (contentState.kind === kind ? contentFilters() : profileVersionFilters(kind, profile));
  return installedEntryCompatible(entry, activeFilters, kind);
}

// Same compatibility rule for raw installed files (InstalledItem from Rust).
function itemCompatibleWithFilters(item, filters, kind) {
  if (!item) return true;
  const f = filters || {};
  const gameVersion = String(f.gameVersion || '').trim().toLowerCase();
  const itemVersions = normalizeMetaSet(item.gameVersions);
  if (gameVersion && itemVersions.length && !itemVersions.includes(gameVersion)) return false;
  const usesLoader = kind === 'mod' || kind === 'modpack';
  const loader = String(f.loader || '').trim().toLowerCase();
  const itemLoaders = normalizeMetaSet(item.loaders);
  if (usesLoader && loader && itemLoaders.length && !itemLoaders.includes(loader)) return false;
  return true;
}

function installedItemCompatible(profile, kind, item) {
  return itemCompatibleWithFilters(item, profileVersionFilters(kind, profile), kind);
}

async function refreshInstalledIndex(profileId) {
  if (!profileId) return new Map();
  let data = null;
  try {
    data = await invoke('list_installed_content', { profileId });
  } catch (_) {
    data = null;
  }
  const prev = installedByProfile.get(profileId);
  const map = new Map();
  if (data) {
    for (const def of CONTENT_GROUPS) {
      const items = Array.isArray(data[def.key]) ? data[def.key] : [];
      for (const item of items) {
        if (!item || !item.projectId) continue;
        const key = installedEntryKey(def.kind, item.projectId);
        let entry = map.get(key);
        if (!entry) {
          entry = {
            projectId: item.projectId,
            kind: def.kind,
            title: item.title || item.name || '',
            iconUrl: item.iconUrl || '',
            versionIds: new Set(),
            gameVersions: new Set(),
            loaders: new Set(),
            fileNames: new Set(),
            fromModrinth: !!item.fromModrinth,
          };
          map.set(key, entry);
        }
        if (item.versionId) entry.versionIds.add(item.versionId);
        for (const gv of normalizeMetaSet(item.gameVersions)) entry.gameVersions.add(gv);
        for (const loader of normalizeMetaSet(item.loaders)) entry.loaders.add(loader);
        if (item.name) entry.fileNames.add(item.name);
        if (!entry.iconUrl && item.iconUrl) entry.iconUrl = item.iconUrl;
        if (item.fromModrinth) entry.fromModrinth = true;
      }
    }
  } else if (prev) {
    for (const [k, v] of prev.entries) map.set(k, v);
  }
  // Merge local install records so the index works even if metadata lookup was unavailable.
  for (const rec of Object.values(readInstallRecords())) {
    if (!rec || rec.profileId !== profileId || !rec.projectId) continue;
    const key = installedEntryKey(rec.kind, rec.projectId);
    let entry = map.get(key);
    if (!entry) {
      entry = {
        projectId: rec.projectId,
        kind: rec.kind,
        title: rec.projectTitle || '',
        iconUrl: (prev && prev.entries.get(key) && prev.entries.get(key).iconUrl) || '',
        versionIds: new Set(),
        gameVersions: new Set(),
        loaders: new Set(),
        fileNames: new Set(),
        fromModrinth: true,
      };
      map.set(key, entry);
    }
    if (rec.versionId) entry.versionIds.add(rec.versionId);
    for (const gv of normalizeMetaSet(rec.gameVersions)) entry.gameVersions.add(gv);
    for (const loader of normalizeMetaSet(rec.loaders)) entry.loaders.add(loader);
    if (rec.fileName) entry.fileNames.add(rec.fileName);
  }
  installedByProfile.set(profileId, { loaded: true, entries: map });
  return map;
}

function updateContentFilterLabel() {
  const profile = contentProfile();
  const label = $('contentProfileLabel');
  if (!label) return;
  if (!profile) {
    label.textContent = 'Только для моего профиля';
    return;
  }
  const loader = profile.loader && profile.loader !== 'vanilla' ? ` + ${loaderName(profile.loader)}` : '';
  label.textContent = `Только для профиля «${profile.name}» (${profile.gameVersion}${loader})`;
}

function browseFilters(kind) {
  const scope = scopedProfile();
  if (scope) {
    // Content opened from a build is strictly locked to that build.
    const strict = profileVersionFilters(kind, scope);
    return {
      gameVersion: strict.gameVersion,
      loader: strict.loader,
      category: ($('contentCategory') && $('contentCategory').value.trim()) || null,
      filtered: true,
    };
  }
  const profile = activeProfile();
  let gameVersion = ($('contentGameVersion') && $('contentGameVersion').value.trim()) || null;
  let loader = '';
  if (kind === 'mod' || kind === 'modpack') {
    loader = ($('contentLoader') && $('contentLoader').value.trim()) || '';
  }
  const category = ($('contentCategory') && $('contentCategory').value.trim()) || null;

  // «Только для моего профиля» locks the catalogue to the active build's exact
  // Minecraft version and loader (like a build-scoped search). Unchecked = global
  // Modrinth catalogue (all versions and loaders).
  if ((kind === 'mod' || kind === 'modpack') && $('contentOnlyProfile').checked && profile) {
    const strict = profileVersionFilters(kind, profile);
    return {
      gameVersion: strict.gameVersion,
      loader: strict.loader,
      category,
      filtered: true,
    };
  }
  return { gameVersion, loader: loader || null, category, filtered: false };
}

// Global content is "bound to the active build" only when the user ticks the checkbox.
function globalActiveProfileContent() {
  if (scopedProfile()) return false;
  if (contentState.kind !== 'mod' && contentState.kind !== 'modpack') return false;
  return !!($('contentOnlyProfile') && $('contentOnlyProfile').checked);
}

function contentFilters() {
  return browseFilters(contentState.kind);
}

// Strict filters for a concrete profile (used by the version chooser in «Сборки»).
function profileVersionFilters(kind, profile) {
  if (!profile) return { gameVersion: null, loader: null, category: null, filtered: false };
  const usesLoader = kind === 'mod' || kind === 'modpack';
  return {
    gameVersion: profile.gameVersion || profile.versionId || null,
    loader:
      usesLoader && profile.loader && profile.loader !== 'vanilla' ? profile.loader : null,
    category: null,
    filtered: true,
  };
}

function populateVersionFilter() {
  const select = $('contentGameVersion');
  if (!select) return;
  const current = select.value;
  select.innerHTML = '';
  const seen = new Set();
  const add = (id, label) => {
    if (!id || seen.has(id)) return;
    seen.add(id);
    const opt = document.createElement('option');
    opt.value = id;
    opt.textContent = label || id;
    select.appendChild(opt);
  };
  add('', 'Любая версия');
  for (const v of visibleUiVersions()) {
    const suffix = v.versionType === 'snapshot' ? ' (снапшот)' : '';
    add(v.id, `${v.id}${suffix}`);
  }
  if (current && visibleUiVersions().some((v) => v.id === current)) {
    add(current, current);
  }
  select.value = current && seen.has(current) ? current : '';
  renderContentFilterChips();
}

function makeFilterChip(label, value, active, onClick, extraClass = '') {
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = `filter-chip${active ? ' active' : ''}${extraClass ? ` ${extraClass}` : ''}`;
  btn.dataset.value = value;
  btn.textContent = label;
  btn.setAttribute('aria-pressed', active ? 'true' : 'false');
  btn.addEventListener('click', onClick);
  return btn;
}

function renderContentFilterChips() {
  const profile = activeProfile();

  // Minecraft version chips
  const versionBox = $('contentVersionChips');
  const versionSelect = $('contentGameVersion');
  if (versionBox && versionSelect) {
    const query = (($('contentVersionSearch') && $('contentVersionSearch').value) || '').trim().toLowerCase();
    versionBox.innerHTML = '';
    const all = Array.from(versionSelect.options).map((o) => ({ value: o.value, label: o.textContent || '' }));
    const filtered = query
      ? all.filter((o) => !o.value || o.label.toLowerCase().includes(query))
      : all;
    if (filtered.length === 0) {
      const none = document.createElement('span');
      none.className = 'filter-empty';
      none.textContent = 'Версия не найдена';
      versionBox.appendChild(none);
    }
    for (const opt of filtered) {
      const label = opt.value ? opt.label : '🌐 Любая';
      versionBox.appendChild(
        makeFilterChip(label, opt.value, versionSelect.value === opt.value, () => {
          versionSelect.value = opt.value;
          handleContentFilterChange();
        })
      );
    }
  }

  // Loader chips
  const loaderBox = $('contentLoaderChips');
  const loaderSelect = $('contentLoader');
  if (loaderBox && loaderSelect) {
    loaderBox.innerHTML = '';
    const loaders = [
      ['', '🌐 Любой'],
      ['fabric', '🧵 Fabric'],
      ['forge', '🔥 Forge'],
      ['neoforge', '💠 NeoForge'],
      ['quilt', '🧶 Quilt'],
    ];
    for (const [value, label] of loaders) {
      loaderBox.appendChild(
        makeFilterChip(label, value, loaderSelect.value === value, () => {
          loaderSelect.value = value;
          handleContentFilterChange();
        })
      );
    }
  }

  // Category chips
  const catBox = $('contentCategoryChips');
  const catSelect = $('contentCategory');
  if (catBox && catSelect) {
    const query = (($('contentCategorySearch') && $('contentCategorySearch').value) || '').trim().toLowerCase();
    catBox.innerHTML = '';
    const opts = Array.from(catSelect.options).map((o) => ({ value: o.value, text: o.textContent || '' }));
    const filtered = opts.filter((o) => {
      if (!o.value) return !query || 'все темы все'.includes(query);
      return !query || o.value.toLowerCase().includes(query) || o.text.toLowerCase().includes(query);
    });
    for (const opt of filtered) {
      const label = opt.value ? categoryLabel(opt.value) : '🏷️ Все темы';
      catBox.appendChild(
        makeFilterChip(label, opt.value, catSelect.value === opt.value, () => {
          catSelect.value = opt.value;
          handleContentFilterChange();
        }, 'category-filter-chip')
      );
    }
    if (filtered.length === 0) {
      const none = document.createElement('span');
      none.className = 'filter-empty';
      none.textContent = 'Категория не найдена';
      catBox.appendChild(none);
    }
  }
}

function handleContentFilterChange() {
  renderContentFilterChips();
  if (contentState.kind === 'installed') return;
  clearTimeout(contentState.searchTimer);
  contentState.searchTimer = null;
  searchContent(true);
}

function populateCategoryFilter(kind) {
  const select = $('contentCategory');
  if (!select) return;
  const current = select.value;
  select.innerHTML = '';
  const any = document.createElement('option');
  any.value = '';
  any.textContent = '🏷️ Все темы';
  select.appendChild(any);
  const list = contentState.categories.get(kind) || [];
  for (const cat of list) {
    const opt = document.createElement('option');
    opt.value = cat.name;
    opt.textContent = categoryLabel(cat.name);
    select.appendChild(opt);
  }
  select.value = list.some((c) => c.name === current) ? current : '';
  renderContentFilterChips();
}

function ensureContentCategories(kind) {
  if (!kind || kind === 'installed') return;
  if (!contentState.categoryLoading) contentState.categoryLoading = new Set();
  if (contentState.categories.has(kind) || contentState.categoryLoading.has(kind)) return;
  contentState.categoryLoading.add(kind);
  invoke('list_content_categories', { kind })
    .then((list) => {
      contentState.categories.set(kind, Array.isArray(list) ? list : []);
    })
    .catch(() => {})
    .finally(() => {
      contentState.categoryLoading.delete(kind);
      if (contentState.kind === kind) populateCategoryFilter(kind);
    });
}

function renderContentChrome() {
  const kind = contentState.kind;
  if (contentState.scopeProfileId && !scopedProfile()) contentState.scopeProfileId = null;
  const scope = scopedProfile();
  const profile = contentProfile() || activeProfile();

  document.querySelectorAll('#contentTabs .tab').forEach((tab) => {
    tab.classList.toggle('active', tab.dataset.kind === kind);
  });

  $('contentBrowser').hidden = false;
  const usesLoader = kind === 'mod' || kind === 'modpack';
  $('contentLoaderField').hidden = !usesLoader;
  if (!usesLoader) $('contentLoader').value = '';

  const scopeBar = $('contentScopeBar');
  if (scopeBar) {
    scopeBar.hidden = !scope;
    if (scope) {
      const loader = usesLoader && scope.loader && scope.loader !== 'vanilla'
        ? ` + ${loaderName(scope.loader)} ${scope.loaderVersion || ''}`.trim()
        : '';
      $('contentScopeLabel').textContent =
        `📦 Сборка «${scope.name}»: Minecraft ${scope.gameVersion || '—'}${loader}. Поиск и установка только для неё.`;
      $('contentScopeLabel').title = $('contentScopeLabel').textContent;
    }
  }
  if ($('contentVersionField')) $('contentVersionField').hidden = !!scope;
  if ($('contentLoaderField') && scope) $('contentLoaderField').hidden = true;

  if (!scope) {
    populateVersionFilter();
    populateCategoryFilter(kind);
  } else {
    if ($('contentCategory')) populateCategoryFilter(kind);
  }
  ensureContentCategories(kind);

  const filterRow = $('contentFilterRow');
  const showProfileFilter = !scope && (kind === 'mod' || kind === 'modpack');
  filterRow.hidden = !showProfileFilter;
  if ($('contentProfileField')) $('contentProfileField').hidden = !showProfileFilter;
  updateContentFilterLabel();

  const notice = $('contentNotice');
  notice.className = 'notice';
  notice.innerHTML = '';
  notice.hidden = true;
  const setNotice = (type, text, actionLabel, action) => {
    notice.className = `notice ${type}`;
    notice.hidden = false;
    const span = document.createElement('span');
    span.textContent = text;
    notice.appendChild(span);
    if (actionLabel && action) {
      notice.appendChild(document.createTextNode(' '));
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'link-btn';
      btn.textContent = actionLabel;
      btn.addEventListener('click', action);
      notice.appendChild(btn);
    }
  };

  if (kind === 'mod' && profile && (!profile.loader || profile.loader === 'vanilla')) {
    setNotice(
      'warn',
      `Профиль «${profile.name}» без загрузчика (Vanilla): моды не будут работать в игре. Выберите или создайте профиль Fabric/Forge/NeoForge/Quilt.`
    );
  }
}

function showContentMessage(type, text, actions = []) {
  const box = document.createElement('div');
  box.className = `notice ${type}`;
  const span = document.createElement('span');
  span.textContent = text;
  box.appendChild(span);
  actions.forEach(({ label, onClick }) => {
    box.appendChild(document.createTextNode(' '));
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'link-btn';
    btn.textContent = label;
    btn.addEventListener('click', onClick);
    box.appendChild(btn);
  });
  $('contentResults').innerHTML = '';
  $('contentResults').appendChild(box);
}

function contentErrorMessage(err) {
  return errorText(err);
}

// ---------------------------------------------------------------------------
// Build chooser: global «Установить» asks which build should receive the project
// ---------------------------------------------------------------------------
const buildChooserState = { seq: 0, project: null, kind: 'mod' };
const profileCompatCache = new Map();

function profileCompatKey(kind, project, profile) {
  return [
    kind,
    project.id,
    profile.id,
    profile.gameVersion || '',
    profile.loader || '',
    profile.loaderVersion || '',
  ].join('::');
}

function profileCanInstallProject(kind, project, profile) {
  const key = profileCompatKey(kind, project, profile);
  if (!profileCompatCache.has(key)) {
    const filters = profileVersionFilters(kind, profile);
    const promise = invoke('list_content_versions', {
      kind,
      projectId: project.id,
      gameVersion: filters.gameVersion,
      loader: filters.loader,
    })
      .then((versions) => Array.isArray(versions) && versions.length > 0)
      .catch(() => false);
    profileCompatCache.set(key, promise);
  }
  return profileCompatCache.get(key);
}

function closeBuildChooser() {
  buildChooserState.seq++;
  const modal = $('buildChooserModal');
  if (modal) modal.hidden = true;
  navNotifyModalClosed('buildChooserModal');
}

function renderBuildChooserIcon(project) {
  const box = $('buildChooserIcon');
  if (!box) return;
  box.innerHTML = '';
  box.classList.remove('has-image');
  const fallback = document.createElement('span');
  fallback.textContent = (project.title || '?').trim().charAt(0).toUpperCase() || '?';
  box.appendChild(fallback);
  if (!project.iconUrl) return;
  const img = document.createElement('img');
  img.alt = '';
  img.referrerPolicy = 'no-referrer';
  img.addEventListener('load', () => box.classList.add('has-image'));
  img.addEventListener('error', () => {
    img.remove();
    box.classList.remove('has-image');
  });
  img.src = project.iconUrl;
  box.appendChild(img);
  if (img.complete && img.naturalWidth > 0) box.classList.add('has-image');
}

function buildProfileChoiceRow(kind, project, profile, compat) {
  const installed = isProjectInstalled(
    profile,
    kind,
    project.id,
    profileVersionFilters(kind, profile)
  );
  const row = document.createElement('div');
  row.className = 'build-choice-row';

  const icon = document.createElement('span');
  icon.className = 'build-choice-icon';
  icon.textContent = (profile.name || '?').trim().charAt(0).toUpperCase() || '?';
  row.appendChild(icon);

  const info = document.createElement('div');
  info.className = 'build-choice-info';
  const name = document.createElement('strong');
  name.className = 'build-choice-name';
  name.textContent = profile.name || 'Без названия';
  info.appendChild(name);
  const meta = document.createElement('span');
  meta.className = 'muted small build-choice-meta';
  const loader =
    profile.loader && profile.loader !== 'vanilla'
      ? ` + ${loaderName(profile.loader)} ${profile.loaderVersion || ''}`.trim()
      : ' • без загрузчика';
  meta.textContent = `Minecraft ${profile.gameVersion || '—'}${loader}`;
  info.appendChild(meta);
  row.appendChild(info);

  const btn = document.createElement('button');
  btn.type = 'button';
  if (installed) {
    btn.className = 'btn small installed';
    btn.textContent = 'Установлено ✓';
    btn.title = 'Проект уже установлен в этой сборке';
    btn.disabled = true;
  } else if (compat) {
    btn.className = 'btn small primary';
    btn.textContent = 'Установить';
    btn.title = `Установить последний стабильный релиз в сборку «${profile.name}»`;
    btn.addEventListener('click', async () => {
      btn.disabled = true;
      btn.textContent = 'Установка…';
      await installLatestRelease(project, {
        kind,
        profile,
        filters: profileVersionFilters(kind, profile),
        button: btn,
      });
      if (btn.classList.contains('installed')) {
        if (!$('buildChooserModal').hidden) closeBuildChooser();
      } else {
        btn.disabled = false;
        btn.textContent = 'Установить';
      }
    });
  } else {
    btn.className = 'btn small';
    btn.textContent = 'Несовместимо';
    btn.title = `Для сборки «${profile.name}» нет версий этого проекта`;
    btn.disabled = true;
  }
  row.appendChild(btn);
  return row;
}

async function openBuildChooser(project, kind) {
  const modal = $('buildChooserModal');
  if (!modal || !project) return;
  const seq = ++buildChooserState.seq;
  buildChooserState.project = project;
  buildChooserState.kind = kind;
  $('buildChooserTitle').textContent = 'Установить в сборку';
  $('buildChooserSubtitle').textContent = `${project.title || 'Проект'} • ${
    KIND_LABEL[kind] || 'контент'
  }`;
  $('buildChooserHint').textContent =
    'Выберите сборку, в которую установить последний стабильный релиз. Совместимость проверяется по версии Minecraft и загрузчику сборки.';
  $('buildChooserHint').classList.remove('error');
  const list = $('buildChooserList');
  list.innerHTML = '<div class="loading-state">Проверка совместимости сборок…</div>';
  renderBuildChooserIcon(project);
  modal.hidden = false;
  navRegisterModal('buildChooserModal', () => openBuildChooser(project, kind));

  const profiles = profilesState.profiles.slice();
  if (profiles.length === 0) {
    list.innerHTML = '';
    const empty = document.createElement('div');
    empty.className = 'empty-state';
    empty.textContent =
      'Сборок пока нет. Создайте сборку в разделе «Сборки» (или импортируйте .mrpack / .zip), затем вернитесь сюда.';
    list.appendChild(empty);
    return;
  }

  // Refresh each build's installed index in parallel with compatibility checks so
  // «Установлено ✓» is accurate for builds that aren't currently active.
  const checks = await Promise.all(
    profiles.map(async (profile) => {
      const [compat] = await Promise.all([
        profileCanInstallProject(kind, project, profile),
        refreshInstalledIndex(profile.id).catch(() => {}),
      ]);
      return { profile, compat };
    })
  );
  if (seq !== buildChooserState.seq) return;

  checks.sort((a, b) => Number(b.compat) - Number(a.compat));
  const compatibleCount = checks.filter((c) => c.compat).length;
  $('buildChooserHint').textContent =
    compatibleCount > 0
      ? `Совместимых сборок: ${compatibleCount} из ${profiles.length}. Нажмите «Установить» у нужной сборки.`
      : 'Ни одна сборка не подходит по версии Minecraft или загрузчику. Измените настройки сборки или создайте новую.';
  $('buildChooserHint').classList.toggle('error', compatibleCount === 0);
  list.innerHTML = '';
  for (const entry of checks) {
    list.appendChild(buildProfileChoiceRow(kind, project, entry.profile, entry.compat));
  }
}

if ($('buildChooserCloseBtn')) $('buildChooserCloseBtn').addEventListener('click', closeBuildChooser);
if ($('buildChooserModal')) {
  $('buildChooserModal').addEventListener('mousedown', (e) => {
    if (e.target === $('buildChooserModal')) closeBuildChooser();
  });
}

function renderProjectCard(project) {
  const card = document.createElement('article');
  card.className = 'project-card';

  const icon = document.createElement('div');
  icon.className = 'project-icon';
  const fallback = document.createElement('span');
  fallback.textContent = (project.title || '?').trim().charAt(0).toUpperCase() || '?';
  icon.appendChild(fallback);
  if (project.iconUrl) {
    const img = document.createElement('img');
    img.alt = '';
    img.loading = 'lazy';
    img.referrerPolicy = 'no-referrer';
    img.addEventListener('load', () => icon.classList.add('has-image'));
    img.addEventListener('error', () => {
      img.remove();
      icon.classList.remove('has-image');
    });
    img.src = project.iconUrl;
    if (img.complete && img.naturalWidth > 0) icon.classList.add('has-image');
    icon.appendChild(img);
  }

  const main = document.createElement('div');
  main.className = 'project-main';

  const titleRow = document.createElement('div');
  titleRow.className = 'project-title-row';
  const title = document.createElement('span');
  title.className = 'project-title';
  title.textContent = project.title || 'Без названия';
  title.title = 'Открыть версии проекта';
  title.style.cursor = 'pointer';
  title.addEventListener('click', () => openVersionsModal(project));
  titleRow.appendChild(title);
  if (project.author) {
    const author = document.createElement('span');
    author.className = 'project-author';
    author.textContent = `от ${project.author}`;
    titleRow.appendChild(author);
  }

  const meta = document.createElement('div');
  meta.className = 'project-meta';
  meta.textContent = project.downloadable === false ? 'Загрузка запрещена автором' : '';

  const desc = document.createElement('div');
  desc.className = 'project-desc';
  desc.textContent = project.description || '';

  main.appendChild(titleRow);
  if (meta.textContent) main.appendChild(meta);
  main.appendChild(desc);

  if (project.categories && project.categories.length) {
    const chips = document.createElement('div');
    chips.className = 'chips project-chips';
    project.categories.slice(0, 6).forEach((cat) => {
      chips.appendChild(categoryChip(cat));
    });
    main.appendChild(chips);
  }

  const side = document.createElement('div');
  side.className = 'project-side';

  const downloads = document.createElement('div');
  downloads.className = 'project-downloads';
  downloads.title = `${formatCount(project.downloads)} загрузок`;
  const dlIcon = document.createElement('span');
  dlIcon.className = 'project-downloads-icon';
  dlIcon.setAttribute('aria-hidden', 'true');
  dlIcon.textContent = '⬇';
  const dlCount = document.createElement('span');
  dlCount.textContent = formatCount(project.downloads);
  downloads.appendChild(dlIcon);
  downloads.appendChild(dlCount);
  side.appendChild(downloads);

  const actions = document.createElement('div');
  actions.className = 'project-actions';
  const verBtn = document.createElement('button');
  verBtn.type = 'button';
  const kind = contentState.kind;
  const filters = contentFilters();
  const scope = scopedProfile();
  const profileScoped = scope || (globalActiveProfileContent() ? activeProfile() : null);
  if (profileScoped && isProjectInstalled(profileScoped, kind, project.id, filters)) {
    verBtn.className = 'btn small installed';
    verBtn.textContent = 'Установлено ✓';
    verBtn.title = 'Эта версия проекта уже установлена в выбранной сборке';
    verBtn.disabled = true;
  } else if (profileScoped) {
    verBtn.className = 'btn primary small';
    verBtn.textContent = 'Установить';
    verBtn.title = `Установить последний стабильный релиз в сборку «${profileScoped.name}»`;
    verBtn.addEventListener('click', () =>
      installLatestRelease(project, {
        kind,
        profile: profileScoped,
        filters,
        button: verBtn,
        inModal: false,
      })
    );
  } else {
    // Global catalogue: never claim installed state — ask which build to install into.
    verBtn.className = 'btn primary small';
    verBtn.textContent = 'Установить';
    verBtn.title = 'Установить последний стабильный релиз — выбрать сборку';
    verBtn.addEventListener('click', () => openBuildChooser(project, kind));
  }
  actions.appendChild(verBtn);
  if (project.url) {
    const pageBtn = document.createElement('button');
    pageBtn.type = 'button';
    pageBtn.className = 'btn small ghost';
    pageBtn.textContent = 'Страница';
    pageBtn.title = 'Открыть страницу проекта в браузере';
    pageBtn.addEventListener('click', () => {
      invoke('open_external_url', { url: project.url }).catch((err) =>
        toast(errorText(err), 'error')
      );
    });
    actions.appendChild(pageBtn);
  }
  side.appendChild(actions);

  card.appendChild(icon);
  card.appendChild(main);
  card.appendChild(side);
  return card;
}

function renderResults() {
  const results = $('contentResults');
  results.innerHTML = '';
  if (contentState.results.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'empty-state';
    empty.textContent = 'Ничего не найдено. Попробуйте изменить запрос или источник.';
    results.appendChild(empty);
    $('contentStatus').textContent = '';
    $('contentMoreBtn').hidden = true;
    return;
  }
  const frag = document.createDocumentFragment();
  for (const project of contentState.results) {
    frag.appendChild(renderProjectCard(project));
  }
  results.appendChild(frag);
  const total = Number(contentState.total) || contentState.results.length;
  $('contentStatus').textContent = `Найдено: ${total.toLocaleString('ru-RU')} · показано ${contentState.results.length}`;
  $('contentMoreBtn').hidden = contentState.results.length >= total;
}

async function searchContent(reset = true) {
  if (contentState.loading && !reset) return;
  const seq = ++contentState.seq;
  contentState.loading = true;
  if (reset) {
    contentState.offset = 0;
    contentState.results = [];
    contentState.total = 0;
    $('contentResults').innerHTML = '<div class="loading-state">Загрузка…</div>';
    $('contentStatus').textContent = '';
    $('contentMoreBtn').hidden = true;
  }
  $('contentSearchBtn').disabled = true;

  const kind = contentState.kind;
  const { gameVersion, loader, category, filtered } = contentFilters();
  const currentProfile = contentProfile();
  const offset = reset ? 0 : contentState.results.length;

  try {
    const [res] = await Promise.all([
      invoke('search_content', {
        query: {
          kind,
          query: contentState.query,
          gameVersion,
          loader,
          category,
          offset,
          limit: contentState.limit,
        },
      }),
      currentProfile ? refreshInstalledIndex(currentProfile.id).catch(() => {}) : Promise.resolve(),
    ]);
    if (seq !== contentState.seq) return;
    const hits = (res && res.projects) || [];
    contentState.results = reset ? hits : contentState.results.concat(hits);
    contentState.total = (res && res.total) || contentState.results.length;
    renderResults();
    if (reset && filtered && hits.length === 0) {
      $('contentStatus').textContent =
        'Для фильтра по профилю ничего не найдено — попробуйте снять галочку «Только для моего профиля».';
    }
  } catch (err) {
    if (seq !== contentState.seq) return;
    const message = contentErrorMessage(err);
    $('contentStatus').textContent = '';
    $('contentMoreBtn').hidden = true;
    showContentMessage('error', `Не удалось выполнить поиск: ${message}`, [
      { label: 'Повторить', onClick: () => searchContent(true) },
    ]);
  } finally {
    if (seq === contentState.seq) {
      contentState.loading = false;
      $('contentSearchBtn').disabled = false;
    }
  }
}

function setContentKind(kind) {
  if (!kind || kind === 'installed') return;
  $('contentProgress').hidden = true;
  clearTimeout(contentState.searchTimer);
  contentState.searchTimer = null;
  contentState.kind = kind;
  $('contentCategory').value = '';
  renderContentChrome();
  searchContent(true);
}

const CONTENT_SEARCH_DEBOUNCE_MS = 280;

function scheduleContentSearch() {
  clearTimeout(contentState.searchTimer);
  // Invalidate any in-flight request so results for the old query never flash back.
  contentState.seq += 1;
  contentState.searchTimer = setTimeout(() => {
    contentState.searchTimer = null;
    contentState.query = $('contentSearch').value.trim();
    searchContent(true);
  }, CONTENT_SEARCH_DEBOUNCE_MS);
}

function runContentSearchNow() {
  clearTimeout(contentState.searchTimer);
  contentState.searchTimer = null;
  contentState.query = $('contentSearch').value.trim();
  searchContent(true);
}

document.querySelectorAll('#contentTabs .tab').forEach((tab) => {
  tab.addEventListener('click', () => setContentKind(tab.dataset.kind));
});

$('contentSearchBtn').addEventListener('click', runContentSearchNow);

$('contentSearch').addEventListener('input', scheduleContentSearch);

$('contentSearch').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') {
    e.preventDefault();
    runContentSearchNow();
  } else if (e.key === 'Escape' && e.currentTarget.value) {
    e.currentTarget.value = '';
    runContentSearchNow();
  }
});

$('contentOnlyProfile').addEventListener('change', () => {
  const kind = contentState.kind;
  if (kind === 'mod' || kind === 'modpack') {
    const profile = activeProfile();
    const verSelect = $('contentGameVersion');
    const loaderSelect = $('contentLoader');
    if ($('contentOnlyProfile').checked && profile) {
      const gv = profile.gameVersion || profile.versionId || '';
      if (verSelect) {
        verSelect.value = Array.from(verSelect.options).some((o) => o.value === gv) ? gv : '';
      }
      if (loaderSelect) {
        const lv = profile.loader && profile.loader !== 'vanilla' ? profile.loader : '';
        loaderSelect.value = Array.from(loaderSelect.options).some((o) => o.value === lv) ? lv : '';
      }
    } else {
      if (verSelect) verSelect.value = '';
      if (loaderSelect) loaderSelect.value = '';
    }
  }
  renderContentFilterChips();
  if (kind === 'mod' || kind === 'modpack') searchContent(true);
});

for (const id of ['contentGameVersion', 'contentLoader', 'contentCategory']) {
  $(id).addEventListener('change', () => {
    handleContentFilterChange();
  });
}

$('contentVersionSearch').addEventListener('input', renderContentFilterChips);
$('contentCategorySearch').addEventListener('input', renderContentFilterChips);

$('contentResetFiltersBtn').addEventListener('click', () => {
  clearTimeout(contentState.searchTimer);
  contentState.searchTimer = null;
  $('contentGameVersion').value = '';
  $('contentLoader').value = '';
  $('contentCategory').value = '';
  $('contentOnlyProfile').checked = false;
  if ($('contentVersionSearch')) $('contentVersionSearch').value = '';
  if ($('contentCategorySearch')) $('contentCategorySearch').value = '';
  renderContentFilterChips();
  searchContent(true);
});

$('contentMoreBtn').addEventListener('click', () => searchContent(false));

$('contentRefreshBtn').addEventListener('click', () => searchContent(true));

if ($('contentScopeExitBtn')) {
  $('contentScopeExitBtn').addEventListener('click', () => {
    contentState.scopeProfileId = null;
    contentState.query = '';
    if ($('contentSearch')) $('contentSearch').value = '';
    renderContentChrome();
    searchContent(true);
  });
}

// ---------------------------------------------------------------------------
// Versions modal & install
// ---------------------------------------------------------------------------
function clearContentProgress() {
  const wrap = $('contentProgress');
  if (!wrap) return;
  wrap.hidden = true;
  const fill = $('contentProgressFill');
  if (fill) {
    fill.className = 'progress-fill';
    fill.style.width = '0%';
  }
  const label = $('contentProgressLabel');
  if (label) label.textContent = '';
}

function setVersionsProgress(payload) {
  const wrap = $('versionsProgress');
  const fill = $('versionsProgressFill');
  const label = $('versionsProgressLabel');
  if (!payload) {
    wrap.hidden = true;
    clearContentProgress();
    return;
  }
  wrap.hidden = false;
  fill.classList.remove('done', 'error', 'indeterminate');
  fill.style.width = '0%';
  label.textContent = payload.label || '';
  if (payload.total > 0 && payload.current >= 0) {
    const pct = Math.min(100, Math.max(0, Math.floor((payload.current / payload.total) * 100)));
    fill.style.width = `${pct}%`;
    if (payload.current >= payload.total) fill.classList.add('done');
  } else {
    fill.classList.add('indeterminate');
    fill.style.width = '100%';
  }
  // Mirror progress in the content view as well, except while the auto-build
  // wizard is running: its progress belongs to the wizard modal and must not
  // leave a stale bar in the content view afterwards.
  if (typeof wizardState !== 'undefined' && wizardState && wizardState.busy) {
    return;
  }
  const mainWrap = $('contentProgress');
  const mainFill = $('contentProgressFill');
  mainWrap.hidden = false;
  mainFill.className = 'progress-fill';
  if (payload.total > 0 && payload.current >= 0) {
    const pct = Math.min(100, Math.max(0, Math.floor((payload.current / payload.total) * 100)));
    mainFill.style.width = `${pct}%`;
  } else {
    mainFill.classList.add('indeterminate');
    mainFill.style.width = '100%';
  }
  $('contentProgressLabel').textContent = payload.label || '';
}

function releaseBadge(type) {
  const chip = document.createElement('span');
  const t = (type || 'release').toLowerCase();
  if (t === 'beta') {
    chip.className = 'chip beta';
    chip.textContent = 'beta';
  } else if (t === 'alpha') {
    chip.className = 'chip alpha';
    chip.textContent = 'alpha';
  } else {
    chip.className = 'chip release';
    chip.textContent = 'release';
  }
  return chip;
}

function modalKind() {
  return contentState.versionsKind || contentState.kind;
}

function modalProfile() {
  if (contentState.versionsProfileId) {
    const found = profilesState.profiles.find((p) => p.id === contentState.versionsProfileId);
    if (found) return found;
  }
  return activeProfile();
}

function resetVersionsContext() {
  contentState.versionsProject = null;
  contentState.versionsKind = 'mod';
  contentState.versionsProfileId = null;
  contentState.versionsChooser = false;
  contentState.versionsChooserFile = null;
  contentState.versionsFiltered = false;
}

function installedVersionInfo(profile, kind, projectId) {
  const ids = new Set();
  const fileNames = new Set();
  if (!profile || !projectId) return { ids, fileNames };
  const entry = getInstalledEntry(profile, kind, projectId);
  if (entry) {
    for (const id of entry.versionIds) if (id) ids.add(id);
    for (const name of entry.fileNames) if (name) fileNames.add(name);
  }
  const records = readInstallRecords();
  for (const rec of Object.values(records)) {
    if (rec && rec.profileId === profile.id && rec.kind === kind && rec.projectId === projectId) {
      if (rec.versionId) ids.add(rec.versionId);
      if (rec.fileName) fileNames.add(rec.fileName);
    }
  }
  return { ids, fileNames };
}

function renderVersions(versions) {
  const body = $('buildsList');
  body.innerHTML = '';
  if (!versions.length) {
    const empty = document.createElement('div');
    empty.className = 'empty-state';
    empty.textContent = 'Подходящих версий не найдено.';
    body.appendChild(empty);
    return;
  }
  const projectId = contentState.versionsProject && contentState.versionsProject.id;
  const installed = installedVersionInfo(modalProfile(), modalKind(), projectId);
  for (const v of versions) {
    const row = document.createElement('div');
    row.className = 'version-row';

    const main = document.createElement('div');
    main.className = 'version-main';

    const nameRow = document.createElement('div');
    nameRow.className = 'version-name';
    const nameSpan = document.createElement('span');
    nameSpan.textContent = v.name || v.versionNumber || v.fileName || 'Версия';
    nameRow.appendChild(nameSpan);
    nameRow.appendChild(releaseBadge(v.releaseType));
    if (v.versionNumber && v.versionNumber !== v.name) {
      const vn = document.createElement('span');
      vn.className = 'chip';
      vn.textContent = v.versionNumber;
      nameRow.appendChild(vn);
    }
    const isInstalled =
      installed.ids.has(v.id) || (!!v.fileName && installed.fileNames.has(v.fileName));
    if (isInstalled) {
      const cur = document.createElement('span');
      cur.className = 'chip build-chip-active';
      cur.textContent = 'установлена';
      nameRow.appendChild(cur);
    }
    main.appendChild(nameRow);

    const sub = document.createElement('div');
    sub.className = 'version-sub';
    const subParts = [];
    if (v.fileName) subParts.push(v.fileName);
    if (v.size) subParts.push(formatBytes(v.size));
    if (v.downloads) subParts.push(`${formatCount(v.downloads)} загрузок`);
    sub.textContent = subParts.join(' · ');
    main.appendChild(sub);

    const chips = document.createElement('div');
    chips.className = 'chips';
    (v.gameVersions || []).slice(0, 5).forEach((gv) => {
      const chip = document.createElement('span');
      chip.className = 'chip';
      chip.textContent = gv;
      chips.appendChild(chip);
    });
    if ((v.gameVersions || []).length > 5) {
      const chip = document.createElement('span');
      chip.className = 'chip';
      chip.textContent = `+${v.gameVersions.length - 5}`;
      chips.appendChild(chip);
    }
    (v.loaders || []).slice(0, 3).forEach((l) => {
      const chip = document.createElement('span');
      chip.className = 'chip';
      chip.textContent = l;
      chips.appendChild(chip);
    });
    main.appendChild(chips);

    const btn = document.createElement('button');
    btn.type = 'button';
    btn.dataset.versionId = v.id;
    if (isInstalled) {
      btn.className = 'btn small installed';
      btn.textContent = 'Установлено ✓';
      btn.title = 'Эта версия уже установлена в сборке';
      btn.disabled = true;
    } else {
      btn.className = 'btn primary small';
      btn.textContent = 'Установить';
      btn.addEventListener('click', () => installVersion(v, btn));
    }

    row.appendChild(main);
    row.appendChild(btn);
    body.appendChild(row);
  }
}

function renderInstallTab(project) {
  const kind = modalKind();
  const profile = modalProfile();
  const subtitle = $('installProjectSubtitle');
  const latestInfo = $('installLatestInfo');
  const hint = $('installLatestHint');
  const btn = $('installLatestBtn');

  subtitle.textContent = `${project.title || 'Проект'} — установка последнего релиза`;
  const parts = [];
  if (project.author) parts.push(project.author);
  parts.push(KIND_LABEL[kind] || 'контент');
  if (profile) {
    const loader = profile.loader && profile.loader !== 'vanilla' ? ` + ${loaderName(profile.loader)}` : '';
    parts.push(`для профиля «${profile.name}» (${profile.gameVersion}${loader})`);
  }
  latestInfo.textContent = parts.join(' • ');

  const filters = contentState.versionsChooser
    ? profileVersionFilters(kind, profile)
    : browseFilters(kind);
  let filterDesc = 'последний релиз';
  if (filters.filtered && profile) {
    const loader = filters.loader ? ` + ${loaderName(profile.loader)}` : '';
    filterDesc += ` (${profile.gameVersion}${loader})`;
  } else if (filters.gameVersion || filters.loader || filters.category) {
    const active = [];
    if (filters.gameVersion) active.push(`версия ${filters.gameVersion}`);
    if (filters.loader) active.push(loaderName(filters.loader));
    if (filters.category) active.push(`тема «${filters.category}»`);
    filterDesc += ` (${active.join(', ')})`;
  } else {
    filterDesc = 'последний релиз проекта (без фильтра по версии и загрузчику)';
  }
  hint.textContent = `Кнопка установит ${filterDesc}.`;

  if (isProjectInstalled(profile, kind, project.id, filters)) {
    btn.className = 'btn installed';
    btn.textContent = 'Установлено ✓';
    btn.title = 'Проект уже установлен в этой сборке — сменить версию можно на вкладке «Сборки»';
    btn.disabled = true;
    btn.onclick = null;
  } else {
    btn.className = 'btn primary';
    btn.disabled = false;
    btn.title = '';
    btn.onclick = () =>
      installLatestRelease(project, {
        kind,
        profile,
        filters,
        button: btn,
        inModal: true,
      });
  }
}

async function installLatestRelease(project, opts = {}) {
  if (contentState.installing) return;
  const inModal = !!opts.inModal;
  const kind = opts.kind || modalKind();
  const profile = 'profile' in opts ? opts.profile : activeProfile();
  const filters =
    opts.filters ||
    (inModal && contentState.versionsChooser
      ? profileVersionFilters(kind, profile)
      : browseFilters(kind));
  const btn = opts.button || (inModal ? $('installLatestBtn') : null);
  if (!project || !profile) return;

  if (kind === 'mod' && (!profile.loader || profile.loader === 'vanilla')) {
    const ok = await uiConfirm(
      `Профиль «${profile.name}» без загрузчика (Vanilla). Моды не будут работать в игре, но файл можно установить в папку mods. Продолжить?`,
      { title: 'Сборка без загрузчика', confirmLabel: 'Установить', danger: false }
    );
    if (!ok) return;
  }

  contentState.installing = true;
  const origText = btn ? btn.textContent : '';
  if (btn) {
    btn.textContent = 'Поиск релиза…';
    btn.disabled = true;
  }
  if (inModal) {
    $('versionsProgress').hidden = false;
    $('versionsProgressFill').className = 'progress-fill indeterminate';
    $('versionsProgressFill').style.width = '100%';
    $('versionsProgressLabel').textContent = 'Поиск последнего релиза…';
  }
  $('contentProgress').hidden = false;
  $('contentProgressFill').className = 'progress-fill indeterminate';
  $('contentProgressFill').style.width = '100%';
  $('contentProgressLabel').textContent = 'Поиск последнего релиза…';

  const { gameVersion, loader } = filters;
  const resetButton = () => {
    contentState.installing = false;
    if (btn) {
      btn.disabled = false;
      btn.textContent = origText;
    }
    $('versionsProgress').hidden = true;
    $('contentProgress').hidden = true;
  };
  const showInstallError = (message) => {
    if (!inModal || $('versionsTabInstall').classList.contains('hidden')) return;
    const old = $('versionsTabInstall').querySelector('.notice.error');
    if (old) old.remove();
    const box = document.createElement('div');
    box.className = 'notice error';
    box.style.marginBottom = '10px';
    box.textContent = `Ошибка установки: ${message}`;
    $('versionsTabInstall').prepend(box);
  };

  try {
    const versions = await invoke('list_content_versions', {
      kind,
      projectId: project.id,
      gameVersion,
      loader,
    });
    if (!versions || versions.length === 0) {
      const filterNote =
        filters.filtered && profile
          ? ` для профиля «${profile.name}» (${profile.gameVersion}${
              filters.loader ? ' + ' + loaderName(profile.loader) : ''
            })`
          : '';
      throw new Error(
        `Нет версий${filterNote}. Сменить версию вручную можно в разделе «Сборки» у установленного элемента.`
      );
    }
    // Only a stable release: never fall back to beta/alpha/pre-release.
    const latest = versions.find(
      (v) => String(v.releaseType || '').trim().toLowerCase() === 'release'
    );
    if (!latest) {
      throw new Error(
        'У проекта нет стабильных релизов (только beta/alpha). Сменить версию вручную можно в разделе «Сборки» у установленного элемента.'
      );
    }
    const latestLabel = latest.name || latest.versionNumber || latest.fileName || 'релиза';
    if (inModal) $('versionsProgressLabel').textContent = `Установка «${latestLabel}»…`;
    $('contentProgressLabel').textContent = `Установка «${latestLabel}»…`;
    if (btn) btn.textContent = 'Установка…';

    const oldFiles = await collectOldFiles(profile.id, kind, project.id, null);
    const result = await invoke('install_content', {
      kind,
      versionId: latest.id,
      projectTitle: project.title || null,
      profileId: profile.id,
    });
    if (result && result.fileName) {
      if (kind !== 'modpack') {
        await removeReplacedFiles(profile.id, kind, project.id, oldFiles, result.fileName);
      }
      recordInstall(profile.id, kind, project, latest, result.fileName);
    }
    await refreshInstalledIndex(profile.id);
    if (inModal) {
      $('versionsProgressFill').classList.remove('indeterminate');
      $('versionsProgressFill').classList.add('done');
      $('versionsProgressFill').style.width = '100%';
      $('versionsProgressLabel').textContent = result.message || 'Установлено.';
    }
    $('contentProgressFill').classList.remove('indeterminate');
    $('contentProgressFill').classList.add('done');
    $('contentProgressFill').style.width = '100%';
    $('contentProgressLabel').textContent = result.message || 'Установлено.';
    contentState.installing = false;
    if (btn) {
      btn.disabled = true;
      btn.className = 'btn small installed';
      btn.textContent = 'Установлено ✓';
      btn.title = 'Проект уже установлен в этой сборке';
    }
    if (inModal) {
      $('versionsModal').hidden = true;
      resetVersionsContext();
    }
    toast(result.message || 'Установлено.', 'success');
    await afterContentInstall(result, profile);
  } catch (err) {
    resetButton();
    const message = errorText(err);
    showInstallError(message);
    toast(`Ошибка установки: ${message}`, 'error');
  }
}

function renderBuildsInstalled(installedItems) {
  const list = $('buildsInstalledList');
  const countEl = $('buildsInstalledCount');
  list.innerHTML = '';
  if (!installedItems || installedItems.length === 0) {
    countEl.textContent = '—';
    const empty = document.createElement('div');
    empty.className = 'empty-state';
    empty.textContent = 'Для этого проекта ничего не установлено.';
    empty.style.padding = '20px 0';
    empty.style.textAlign = 'center';
    list.appendChild(empty);
    return;
  }
  countEl.textContent = String(installedItems.length);
  for (const item of installedItems || []) {
    const row = document.createElement('div');
    row.className = 'builds-item';
    const name = document.createElement('span');
    name.className = 'builds-name';
    name.textContent = item.name || item.fileName || 'Элемент';
    row.appendChild(name);
    if (item.version) {
      const ver = document.createElement('span');
      ver.className = 'builds-version';
      ver.textContent = item.version;
      row.appendChild(ver);
    }
    const del = document.createElement('button');
    del.type = 'button';
    del.className = 'btn small ghost-danger';
    del.textContent = 'Удалить';
    del.addEventListener('click', async () => {
      const profile = modalProfile();
      const kind = modalKind();
      const project = contentState.versionsProject;
      if (!profile) return;
      const fileName = item.name || item.fileName;
      const ok = await uiConfirm(`Удалить «${fileName}»?`, {
        title: 'Удалить файл?',
        confirmLabel: 'Удалить',
        danger: true,
      });
      if (!ok) return;
      del.disabled = true;
      try {
        await invoke('delete_installed_content', {
          profileId: profile.id,
          kind,
          name: fileName,
        });
        forgetInstallRecord(profile.id, kind, fileName, project && project.id);
        await refreshInstalledIndex(profile.id);
        if (contentState.versionsProject === project && !$('versionsModal').hidden) {
          renderInstallTab(project);
        }
        loadBuildsInstalled(project);
        if (currentView === 'builds') refreshBuildsView();
        toast('Удалено.');
      } catch (e) {
        del.disabled = false;
        toast(`Не удалось удалить: ${errorText(e)}`, 'error');
      }
    });
    row.appendChild(del);
    list.appendChild(row);
  }
}

function installedKeyForKind(kind) {
  if (kind === 'mod') return 'mods';
  if (kind === 'resourcepack') return 'resourcePacks';
  if (kind === 'shader') return 'shaders';
  return null;
}

// Per-profile install records: which project/version a file in a build belongs to.
const INSTALL_RECORDS_KEY = 'vibauncher.installRecords';

function readInstallRecords() {
  try {
    const raw = localStorage.getItem(INSTALL_RECORDS_KEY);
    return raw ? JSON.parse(raw) : {};
  } catch (_) {
    return {};
  }
}

function writeInstallRecords(records) {
  try {
    localStorage.setItem(INSTALL_RECORDS_KEY, JSON.stringify(records));
  } catch (_) {}
}

function installRecordKey(profileId, kind, fileName) {
  return `${profileId}::${kind}::${fileName}`;
}

function recordInstall(profileId, kind, project, version, fileName) {
  if (!fileName) return;
  if (!profileId || !kind || !project || !project.id) return;
  const records = readInstallRecords();
  records[installRecordKey(profileId, kind, fileName)] = {
    profileId,
    kind,
    projectId: project.id,
    projectTitle: project.title || project.id,
    fileName,
    versionId: (version && version.id) || '',
    versionName:
      (version && (version.name || version.versionNumber || version.fileName)) || '',
    gameVersions: normalizeMetaSet(version && version.gameVersions),
    loaders: normalizeMetaSet(version && version.loaders),
    installedAt: Date.now(),
  };
  writeInstallRecords(records);
}

function findInstallRecord(profileId, kind, fileName) {
  if (!fileName || !profileId) return null;
  return readInstallRecords()[installRecordKey(profileId, kind, fileName)] || null;
}

function forgetInstallRecord(profileId, kind, fileName) {
  if (!fileName || !profileId) return;
  const records = readInstallRecords();
  const key = installRecordKey(profileId, kind, fileName);
  if (records[key]) {
    delete records[key];
    writeInstallRecords(records);
  }
}

// Files of the same project currently installed in this profile (to replace on version change).
async function collectOldFiles(profileId, kind, projectId, extraFileName) {
  const key = installedKeyForKind(kind);
  const names = new Set();
  if (extraFileName) names.add(extraFileName);
  if (!key || !profileId) return Array.from(names);
  const records = readInstallRecords();
  for (const rec of Object.values(records)) {
    if (rec && rec.profileId === profileId && rec.kind === kind && rec.projectId === projectId) {
      names.add(rec.fileName);
    }
  }
  try {
    const data = await invoke('list_installed_content', { profileId });
    const installed = (data && data[key]) || [];
    const onDisk = new Set(installed.map((i) => i.name));
    for (const item of installed) {
      if (item && item.projectId === projectId && item.name) names.add(item.name);
    }
    return Array.from(names).filter((n) => onDisk.has(n));
  } catch (_) {
    return Array.from(names);
  }
}

async function removeReplacedFiles(profileId, kind, projectId, oldFiles, newFileName) {
  for (const oldName of oldFiles || []) {
    if (!oldName || oldName === newFileName) continue;
    try {
      await invoke('delete_installed_content', {
        profileId,
        kind,
        name: oldName,
      });
      forgetInstallRecord(profileId, kind, oldName, projectId);
    } catch (err) {
      console.warn('[vibauncher] не удалось удалить старую версию', oldName, err);
    }
  }
}

async function afterContentInstall(result, profile) {
  const targetProfileId = (result && result.profileId) || (profile && profile.id);
  if (targetProfileId) await refreshInstalledIndex(targetProfileId);
  const profileChanged = !!(result && result.profileId && profile && result.profileId !== profile.id);
  if (result && result.profileId) {
    await loadProfiles();
  }
  if (profileChanged) {
    onActiveProfileChanged();
  } else {
    renderContentChrome();
    if (currentView === 'content' && contentState.results.length) renderResults();
  }
  if (currentView === 'builds') refreshBuildsView();
}

async function loadBuildsInstalled(project) {
  const profile = modalProfile();
  const kind = modalKind();
  const key = installedKeyForKind(kind);
  if (!profile || !project || !key) {
    renderBuildsInstalled([]);
    return;
  }
  let data;
  try {
    data = await invoke('list_installed_content', { profileId: profile.id });
  } catch (_) {
    renderBuildsInstalled([]);
    return;
  }
  if (contentState.versionsProject !== project) return;
  const installed = (data && data[key]) || [];
  const entry = getInstalledEntry(profile, kind, project.id);
  const names = new Set(entry ? entry.fileNames : []);
  const records = readInstallRecords();
  for (const rec of Object.values(records)) {
    if (rec && rec.profileId === profile.id && rec.kind === kind && rec.projectId === project.id) {
      if (rec.fileName) names.add(rec.fileName);
    }
  }
  renderBuildsInstalled(
    installed.filter((i) => (i && i.projectId === project.id) || names.has(i && i.name))
  );
}

async function fetchBuilds(project, useFilters) {
  const seq = ++contentState.versionsSeq;
  contentState.versionsProject = project;
  contentState.versionsFiltered = useFilters;
  const kind = modalKind();
  const profile = modalProfile();
  $('buildsProgress').hidden = true;
  $('buildsList').innerHTML = '<div class="loading-state">Загрузка версий…</div>';
  const filters = useFilters
    ? contentState.versionsChooser
      ? profileVersionFilters(kind, profile)
      : browseFilters(kind)
    : { gameVersion: null, loader: null, filtered: false };
  try {
    const versions = await invoke('list_content_versions', {
      kind,
      projectId: project.id,
      gameVersion: filters.gameVersion,
      loader: filters.loader,
    });
    if (seq !== contentState.versionsSeq) return;
    if (!versions || versions.length === 0) {
      if (useFilters) {
        $('buildsList').innerHTML = '';
        const box = document.createElement('div');
        box.className = 'notice info';
        const span = document.createElement('span');
        const loaderPart = filters.loader ? ' + ' + loaderName(profile && profile.loader) : '';
        span.textContent = profile
          ? `Нет версий для сборки «${profile.name}» (${profile.gameVersion}${loaderPart}). `
          : 'Версий не найдено. ';
        box.appendChild(span);
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'link-btn';
        btn.textContent = 'Показать все версии';
        btn.addEventListener('click', () => fetchBuilds(project, false));
        box.appendChild(btn);
        $('buildsList').appendChild(box);
      } else {
        renderVersions([]);
      }
      return;
    }
    renderVersions(versions);
  } catch (err) {
    if (seq !== contentState.versionsSeq) return;
    const message = errorText(err);
    $('buildsList').innerHTML = '';
    const box = document.createElement('div');
    box.className = 'notice error';
    box.textContent = `Не удалось загрузить версии: ${message}`;
    $('buildsList').appendChild(box);
  }
}

function setVersionTab(tab) {
  document.querySelectorAll('#versionsTabs .tab').forEach((t) => {
    t.classList.toggle('active', t.dataset.tab === tab);
  });
  $('versionsTabInstall').classList.toggle('hidden', tab !== 'install');
  $('versionsTabBuilds').classList.toggle('hidden', tab !== 'builds');
  if (tab === 'builds' && contentState.versionsProject) {
    const useFilters = contentState.versionsChooser
      ? true
      : modalKind() === 'mod' && $('contentOnlyProfile').checked;
    fetchBuilds(contentState.versionsProject, useFilters);
    loadBuildsInstalled(contentState.versionsProject);
  }
}

function setInstallTabVisible(visible) {
  const tab = document.querySelector('#versionsTabs .tab[data-tab="install"]');
  if (tab) tab.style.display = visible ? '' : 'none';
}

function setVersionsProjectIcon(url, title) {
  const box = $('versionsProjectIcon');
  if (!box) return;
  box.innerHTML = '';
  box.classList.remove('has-image');
  const fallback = document.createElement('span');
  fallback.textContent = (title || '?').trim().charAt(0).toUpperCase() || '?';
  box.appendChild(fallback);
  if (!url) return;
  const img = document.createElement('img');
  img.alt = '';
  img.referrerPolicy = 'no-referrer';
  img.addEventListener('load', () => box.classList.add('has-image'));
  img.addEventListener('error', () => {
    img.remove();
    box.classList.remove('has-image');
  });
  img.src = url;
  box.appendChild(img);
  if (img.complete && img.naturalWidth > 0) box.classList.add('has-image');
}

function openVersionsModal(project) {
  contentState.versionsKind = contentState.kind;
  contentState.versionsProfileId = null;
  contentState.versionsChooser = false;
  contentState.versionsChooserFile = null;
  contentState.versionsProject = project;
  $('versionsTitle').textContent = project.title || 'Версии';
  const subParts = [KIND_LABEL[contentState.kind] || 'контент'];
  if (project.author) subParts.push(project.author);
  $('versionsSubtitle').textContent = subParts.filter(Boolean).join(' • ');
  setVersionsProjectIcon(project.iconUrl || '', project.title || '');
  $('versionsModal').hidden = false;
  navRegisterModal('versionsModal', () => openVersionsModal(project));
  $('versionsProgress').hidden = true;
  $('buildsProgress').hidden = true;
  setInstallTabVisible(true);
  setVersionTab('install');
  renderInstallTab(project);
  const profile = activeProfile();
  if (profile) {
    refreshInstalledIndex(profile.id)
      .catch(() => {})
      .then(() => {
        if (!$('versionsModal').hidden && contentState.versionsProject === project) {
          renderInstallTab(project);
        }
      });
  }
}

// Version chooser opened from a build item in «Сборки» (works for non-active profiles).
function openVersionChooser(info) {
  if (!info || !info.profileId || !info.kind || !info.projectId) return;
  if (contentState.installing) return;
  const profile = profilesState.profiles.find((p) => p.id === info.profileId);
  if (!profile) {
    toast('Сборка не найдена.', 'error');
    return;
  }
  contentState.versionsKind = info.kind;
  contentState.versionsProfileId = profile.id;
  contentState.versionsChooser = true;
  contentState.versionsChooserFile = info.fileName || null;
  contentState.versionsProject = {
    id: info.projectId,
    title: info.projectTitle || info.projectId,
  };
  $('versionsTitle').textContent = info.projectTitle || 'Смена версии';
  const loaderText =
    profile.loader && profile.loader !== 'vanilla' ? ` + ${loaderName(profile.loader)}` : '';
  $('versionsSubtitle').textContent = `${KIND_LABEL[info.kind] || 'Контент'} • сборка «${profile.name}» (${profile.gameVersion}${loaderText}) • смена версии`;
  setVersionsProjectIcon(info.iconUrl || '', info.projectTitle || '');
  $('versionsModal').hidden = false;
  navRegisterModal('versionsModal', () => openVersionChooser(info));
  $('versionsProgress').hidden = true;
  $('buildsProgress').hidden = true;
  setInstallTabVisible(false);
  setVersionTab('builds');
  refreshInstalledIndex(profile.id)
    .catch(() => {})
    .then(() => {
      if (
        !$('versionsModal').hidden &&
        contentState.versionsProfileId === profile.id &&
        contentState.versionsProject
      ) {
        loadBuildsInstalled(contentState.versionsProject);
      }
    });
}

function closeVersionsModal() {
  if (contentState.installing) return;
  contentState.versionsSeq++;
  $('versionsModal').hidden = true;
  navNotifyModalClosed('versionsModal');
  setInstallTabVisible(true);
  resetVersionsContext();
}

function setVersionButtonsDisabled(disabled) {
  document.querySelectorAll('#buildsList .version-row button:not(.installed)').forEach((b) => {
    b.disabled = disabled;
  });
}

async function installVersion(version, button) {
  if (contentState.installing) return;
  const project = contentState.versionsProject;
  const kind = modalKind();
  const profile = modalProfile();
  if (!project || !profile) return;

  if (kind === 'mod' && (!profile.loader || profile.loader === 'vanilla')) {
    const ok = await uiConfirm(
      `Профиль «${profile.name}» без загрузчика (Vanilla). Моды не будут работать в игре, но файл можно установить в папку mods. Продолжить?`,
      { title: 'Сборка без загрузчика', confirmLabel: 'Установить', danger: false }
    );
    if (!ok) return;
  }

  contentState.installing = true;
  setVersionButtonsDisabled(true);
  const origText = button ? button.textContent : '';
  if (button) button.textContent = 'Установка…';
  $('buildsProgress').hidden = false;
  $('buildsProgressFill').className = 'progress-fill indeterminate';
  $('buildsProgressFill').style.width = '100%';
  $('buildsProgressLabel').textContent = 'Подготовка…';
  $('contentProgress').hidden = false;
  $('contentProgressFill').className = 'progress-fill indeterminate';
  $('contentProgressFill').style.width = '100%';
  $('contentProgressLabel').textContent = 'Подготовка…';

  const chooserFile = contentState.versionsChooser ? contentState.versionsChooserFile : null;
  try {
    const oldFiles = await collectOldFiles(profile.id, kind, project.id, chooserFile);
    const result = await invoke('install_content', {
      kind,
      versionId: version.id,
      projectTitle: project.title || null,
      profileId: profile.id,
    });
    if (result && result.fileName) {
      if (kind !== 'modpack') {
        await removeReplacedFiles(profile.id, kind, project.id, oldFiles, result.fileName);
      }
      recordInstall(profile.id, kind, project, version, result.fileName);
    }
    await refreshInstalledIndex(profile.id);
    $('buildsProgressFill').classList.remove('indeterminate');
    $('buildsProgressFill').classList.add('done');
    $('buildsProgressFill').style.width = '100%';
    $('buildsProgressLabel').textContent = result.message || 'Установлено.';
    $('contentProgressFill').classList.remove('indeterminate');
    $('contentProgressFill').classList.add('done');
    $('contentProgressFill').style.width = '100%';
    $('contentProgressLabel').textContent = result.message || 'Установлено.';
    contentState.installing = false;
    $('versionsModal').hidden = true;
    setInstallTabVisible(true);
    resetVersionsContext();
    toast(result.message || 'Установлено.', 'success');
    await afterContentInstall(result, profile);
  } catch (err) {
    contentState.installing = false;
    const message = errorText(err);
    $('buildsProgress').hidden = true;
    $('contentProgress').hidden = true;
    contentState.installing = false;
    setVersionButtonsDisabled(false);
    if (button && !button.classList.contains('installed')) {
      button.textContent = origText || 'Установить';
    }
    const box = document.createElement('div');
    box.className = 'notice error';
    box.style.marginBottom = '10px';
    box.textContent = `Ошибка установки: ${message}`;
    $('buildsList').prepend(box);
    toast(`Ошибка установки: ${message}`, 'error');
  }
}

$('versionsCloseBtn').addEventListener('click', closeVersionsModal);

document.querySelectorAll('#versionsTabs .tab').forEach((tab) => {
  tab.addEventListener('click', () => setVersionTab(tab.dataset.tab));
});

// ---------------------------------------------------------------------------
// Installed content
// ---------------------------------------------------------------------------
function renderInstalled(data) {
  const groups = $('installedGroups');
  groups.innerHTML = '';
  $('installedDir').textContent = data && data.instanceDir ? `Папка инстанса: ${data.instanceDir}` : '';

  const profile = activeProfile();
  for (const def of CONTENT_GROUPS) {
    const allItems = (data && data[def.key]) || [];
    const items = allItems.filter((item) => installedItemCompatible(profile, def.kind, item));
    const hiddenCount = allItems.length - items.length;
    const card = document.createElement('section');
    card.className = 'installed-group';

    const h3 = document.createElement('h3');
    h3.textContent = def.title;
    const count = document.createElement('span');
    count.className = 'installed-count';
    count.textContent = String(items.length);
    h3.appendChild(count);
    card.appendChild(h3);

    if (hiddenCount > 0) {
      const note = document.createElement('p');
      note.className = 'muted small installed-hidden-note';
      note.textContent = `Скрыто файлов для других версий или загрузчиков: ${hiddenCount}`;
      card.appendChild(note);
    }

    if (items.length === 0) {
      const empty = document.createElement('p');
      empty.className = 'muted small';
      empty.textContent = 'Пока ничего нет.';
      card.appendChild(empty);
    } else {
      for (const item of items) {
        const row = document.createElement('div');
        row.className = 'installed-item';

        const name = document.createElement('span');
        name.className = 'installed-name';
        name.textContent = item.title || item.name;
        row.appendChild(name);

        if (item.title && item.title !== item.name) {
          const file = document.createElement('span');
          file.className = 'installed-size';
          file.textContent = item.name;
          row.appendChild(file);
        }

        const cats = (item.categories || []).slice(0, 3);
        if (cats.length) {
          const chips = document.createElement('span');
          chips.className = 'installed-item-chips';
          for (const cat of cats) chips.appendChild(categoryChip(cat));
          row.appendChild(chips);
        }

        if (item.size != null) {
          const size = document.createElement('span');
          size.className = 'installed-size';
          size.textContent = formatBytes(item.size);
          row.appendChild(size);
        }

        const del = document.createElement('button');
        del.type = 'button';
        del.className = 'btn small ghost-danger';
        del.textContent = 'Удалить';
        del.addEventListener('click', async () => {
          if (
            !(await uiConfirm(`Удалить «${item.name}»? Это действие нельзя отменить.`, {
              title: 'Удалить файл?',
              confirmLabel: 'Удалить',
              danger: true,
            }))
          ) {
            return;
          }
          del.disabled = true;
          try {
            const profile = activeProfile();
            const updated = await invoke('delete_installed_content', {
              profileId: profile ? profile.id : null,
              kind: def.kind,
              name: item.name,
            });
            forgetInstallRecord(profile ? profile.id : null, def.kind, item.name);
            await refreshInstalledIndex(profile ? profile.id : null);
            renderInstalled(updated);
            if (currentView === 'builds') refreshBuildsView();
            toast(`«${item.name}» удалён(а).`);
          } catch (err) {
            del.disabled = false;
            toast(`Не удалось удалить: ${errorText(err)}`, 'error');
          }
        });
        row.appendChild(del);
        card.appendChild(row);
      }
    }
    groups.appendChild(card);
  }
}

async function loadInstalled() {
  const seq = ++contentState.installedSeq;
  const profile = activeProfile();
  $('installedGroups').innerHTML = '<div class="loading-state">Сканирование папки инстанса…</div>';
  $('installedDir').textContent = '';
  try {
    const data = await invoke('list_installed_content', {
      profileId: profile ? profile.id : null,
    });
    if (seq !== contentState.installedSeq) return;
    renderInstalled(data);
    if (profile) refreshInstalledIndex(profile.id).catch(() => {});
  } catch (err) {
    if (seq !== contentState.installedSeq) return;
    $('installedGroups').innerHTML = '';
    const box = document.createElement('div');
    box.className = 'notice error';
    box.textContent = `Не удалось прочитать установленный контент: ${errorText(err)}`;
    $('installedGroups').appendChild(box);
  }
}

// ---------------------------------------------------------------------------
// Builds view (user profiles + their installed content)
// ---------------------------------------------------------------------------
async function activateProfile(id) {
  if (!id) return false;
  if (id === profilesState.activeId) return true;
  try {
    profilesState = await invoke('set_active_profile', { id });
  } catch (err) {
    toast(`Не удалось выбрать профиль: ${errorText(err)}`, 'error');
    return false;
  }
  onActiveProfileChanged();
  return true;
}

async function refreshBuildsView() {
  const seq = ++buildsState.seq;
  const profiles = profilesState.profiles;
  buildsState.loading = true;

  // Extra tabs (servers/worlds/screenshots) are cached per profile; the
  // refresh button re-reads them from disk. The currently open extra tab
  // reloads automatically on the next render.
  buildsState.extras.clear();

  if (profiles.length === 0) {
    buildsState.data = new Map();
    buildsState.loading = false;
    renderBuildsView();
    return;
  }

  renderBuildsView();

  const results = await Promise.all(
    profiles.map(async (profile) => {
      try {
        const data = await invoke('list_installed_content', { profileId: profile.id });
        return [profile.id, { data }];
      } catch (err) {
        return [profile.id, { error: errorText(err) }];
      }
    })
  );

  if (seq !== buildsState.seq) return;
  buildsState.data = new Map(results);
  buildsState.loading = false;
  renderBuildsView();
}

// ---------------------------------------------------------------------------
// Build tile appearance (persisted in localStorage per profile id)
// ---------------------------------------------------------------------------
function tileHash(text) {
  let h = 2166136261;
  const source = String(text || '');
  for (let i = 0; i < source.length; i++) {
    h ^= source.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

function loadBuildTiles() {
  if (buildTilesState.loaded) return buildTilesState;
  let map = {};
  try {
    const parsed = JSON.parse(localStorage.getItem(BUILD_TILES_KEY) || '{}');
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) map = parsed;
  } catch (_) {
    map = {};
  }
  buildTilesState.map = map;
  buildTilesState.loaded = true;
  return buildTilesState;
}

function saveBuildTiles() {
  try {
    localStorage.setItem(BUILD_TILES_KEY, JSON.stringify(buildTilesState.map));
  } catch (_) {}
}

function isHexColor(value) {
  return /^#[0-9a-f]{6}$/i.test(String(value || ''));
}

function defaultTileFor(profile) {
  const hash = tileHash(`${profile.id || ''}:${profile.name || ''}`);
  return {
    color: TILE_COLORS[hash % TILE_COLORS.length].value,
    icon: MC_TILE_ICONS[(hash >>> 5) % MC_TILE_ICONS.length].id,
    shape: 'rounded',
    size: 'medium',
  };
}

function normalizeTile(raw, profile) {
  const defaults = defaultTileFor(profile);
  const source = raw && typeof raw === 'object' ? raw : {};
  const hasValidIcon =
    typeof source.icon === 'string' &&
    (source.icon === '' || MC_TILE_ICONS.some((icon) => icon.id === source.icon));
  return {
    color: isHexColor(source.color) ? source.color : defaults.color,
    icon: hasValidIcon ? source.icon : defaults.icon,
    shape: TILE_SHAPES.some((shape) => shape.id === source.shape) ? source.shape : 'rounded',
    size: TILE_SIZES.some((size) => size.id === source.size) ? source.size : 'medium',
  };
}

function getBuildTile(profile) {
  return normalizeTile(loadBuildTiles().map[profile.id], profile);
}

function setBuildTile(profileId, tile) {
  const st = loadBuildTiles();
  st.map[profileId] = {
    color: tile.color,
    icon: tile.icon,
    shape: tile.shape,
    size: tile.size,
  };
  saveBuildTiles();
}

function tileInitial(profile) {
  return (profile.name || '?').trim().charAt(0).toUpperCase() || '?';
}

function makeTileIconNode(profile, tile) {
  const wrap = document.createElement('span');
  wrap.className = 'build-tile-icon';
  wrap.setAttribute('aria-hidden', 'true');
  const fallback = () => {
    wrap.innerHTML = '';
    const letter = document.createElement('span');
    letter.className = 'build-tile-letter';
    letter.textContent = tileInitial(profile);
    wrap.appendChild(letter);
  };
  if (tile.icon && MC_TILE_ICONS.some((icon) => icon.id === tile.icon)) {
    const img = document.createElement('img');
    img.src = `mc-icons/${tile.icon}.png`;
    img.alt = '';
    img.draggable = false;
    img.addEventListener('error', fallback, { once: true });
    wrap.appendChild(img);
  } else {
    fallback();
  }
  return wrap;
}

function makeTileBadge(text, cls, title) {
  const badge = document.createElement('span');
  badge.className = `build-tile-badge ${cls}`;
  badge.textContent = text;
  if (title) badge.title = title;
  return badge;
}

function createBuildTile(profile) {
  const tile = getBuildTile(profile);
  const isActive = profile.id === profilesState.activeId;
  const isRunning = !!(
    gameRunning && (runningProfileId || profilesState.activeId) === profile.id
  );
  const isHidden = isBuildHidden(profile.id);

  const el = document.createElement('div');
  el.className = `build-tile shape-${tile.shape} size-${tile.size}${
    isActive ? ' active' : ''
  }${isRunning ? ' is-running' : ''}`;
  el.style.setProperty('--tile-color', tile.color);
  el.dataset.profileId = profile.id;
  el.setAttribute('role', 'button');
  el.tabIndex = 0;
  el.title = `${profile.name || 'Без названия'} — открыть содержимое сборки`;

  el.addEventListener('click', (e) => {
    if (e.target.closest('.build-tile-settings')) return;
    openBuildDetail(profile.id);
  });
  el.addEventListener('keydown', (e) => {
    if (e.target.closest('.build-tile-settings')) return;
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      openBuildDetail(profile.id);
    }
  });
  el.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    e.stopPropagation();
    openBuildContextMenu(profile, e.clientX, e.clientY);
  });

  const glow = document.createElement('span');
  glow.className = 'build-tile-glow';
  glow.setAttribute('aria-hidden', 'true');
  el.appendChild(glow);

  const badges = document.createElement('div');
  badges.className = 'build-tile-badges';
  if (isRunning) badges.appendChild(makeTileBadge('▶ В игре', 'is-running', 'Игра сейчас запущена'));
  if (isActive) badges.appendChild(makeTileBadge('✓ Активна', 'is-active', 'Активная сборка'));
  if (isHidden) badges.appendChild(makeTileBadge('Скрыта', 'is-hidden', 'Скрыта с левой панели'));
  if (badges.childNodes.length) el.appendChild(badges);

  const settings = document.createElement('button');
  settings.type = 'button';
  settings.className = 'build-tile-settings';
  settings.textContent = '🎨';
  settings.title = 'Настроить плитку: цвет, иконка, форма, размер';
  settings.setAttribute('aria-label', `Настроить плитку «${profile.name || 'Без названия'}»`);
  settings.addEventListener('click', (e) => {
    e.stopPropagation();
    openTileCustomize(profile.id);
  });
  el.appendChild(settings);

  el.appendChild(makeTileIconNode(profile, tile));

  const body = document.createElement('div');
  body.className = 'build-tile-body';
  const name = document.createElement('strong');
  name.className = 'build-tile-name';
  name.textContent = profile.name || 'Без названия';
  body.appendChild(name);
  const meta = document.createElement('small');
  meta.className = 'build-tile-meta';
  meta.textContent = buildPanelMeta(profile);
  body.appendChild(meta);

  const entry = buildsState.data.get(profile.id);
  if (entry && entry.data) {
    const data = entry.data;
    const parts = [];
    for (const def of [
      { key: 'mods', icon: '🧩' },
      { key: 'resourcePacks', icon: '🖼️' },
      { key: 'shaders', icon: '🌅' },
    ]) {
      if (Array.isArray(data[def.key]) && data[def.key].length > 0) {
        parts.push(`${def.icon} ${data[def.key].length}`);
      }
    }
    if (parts.length) {
      const counts = document.createElement('small');
      counts.className = 'build-tile-counts';
      counts.textContent = parts.join('  ');
      body.appendChild(counts);
    }
  }

  el.appendChild(body);
  return el;
}

function openBuildDetail(profileId) {
  if (!profilesState.profiles.some((p) => p.id === profileId)) return;
  selectedBuildId = profileId;
  if (currentView !== 'builds') {
    const wasApplying = navApplying;
    navApplying = true;
    try {
      setView('builds');
    } finally {
      navApplying = wasApplying;
    }
  } else {
    renderBuildsView();
  }
  navPush({ kind: 'build', profileId });
  const view = $('view-builds');
  if (view && typeof view.scrollIntoView === 'function') {
    view.scrollIntoView({ block: 'start' });
  }
}

function closeBuildDetail() {
  const current = navCurrentEntry();
  if (
    !navApplying &&
    current &&
    current.kind === 'build' &&
    current.profileId === selectedBuildId &&
    navIndex > 0
  ) {
    navIndex -= 1;
  }
  selectedBuildId = null;
  renderBuildsView();
}

// ---------------------------------------------------------------------------
// Tile customization modal
// ---------------------------------------------------------------------------
function currentTileProfile() {
  return profilesState.profiles.find((p) => p.id === tileCustomizeProfileId) || null;
}

function openTileCustomize(profileId) {
  const profile = profilesState.profiles.find((p) => p.id === profileId);
  const modal = $('tileCustomizeModal');
  if (!profile || !modal) return;
  tileCustomizeProfileId = profile.id;
  tileCustomizeDraft = { ...getBuildTile(profile) };
  modal.hidden = false;
  navRegisterModal('tileCustomizeModal', () => openTileCustomize(profileId));
  renderTileCustomizeModal();
}

function closeTileCustomize() {
  const modal = $('tileCustomizeModal');
  if (modal) modal.hidden = true;
  navNotifyModalClosed('tileCustomizeModal');
  tileCustomizeProfileId = null;
  tileCustomizeDraft = null;
}

function updateTilePreview() {
  const profile = currentTileProfile();
  const draft = tileCustomizeDraft;
  const preview = $('tilePreview');
  if (!profile || !draft || !preview) return;
  preview.className = `build-tile tile-preview shape-${draft.shape} size-${draft.size}`;
  preview.style.setProperty('--tile-color', draft.color);
  preview.innerHTML = '';
  preview.appendChild(makeTileIconNode(profile, draft));
  const body = document.createElement('div');
  body.className = 'build-tile-body';
  const name = document.createElement('strong');
  name.className = 'build-tile-name';
  name.textContent = profile.name || 'Без названия';
  const meta = document.createElement('small');
  meta.className = 'build-tile-meta';
  meta.textContent = buildPanelMeta(profile);
  body.append(name, meta);
  preview.appendChild(body);
}

function renderTileCustomizeModal() {
  const profile = currentTileProfile();
  const draft = tileCustomizeDraft;
  if (!profile || !draft) return;

  $('tileCustomizeName').textContent = `Сборка «${profile.name || 'Без названия'}»`;

  const shapeRow = $('tileShapeOptions');
  shapeRow.innerHTML = '';
  for (const shape of TILE_SHAPES) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `tile-option-btn${draft.shape === shape.id ? ' active' : ''}`;
    btn.dataset.tileShape = shape.id;
    btn.textContent = shape.label;
    btn.addEventListener('click', () => {
      if (!tileCustomizeDraft) return;
      tileCustomizeDraft.shape = shape.id;
      renderTileCustomizeModal();
    });
    shapeRow.appendChild(btn);
  }

  const sizeRow = $('tileSizeOptions');
  sizeRow.innerHTML = '';
  for (const size of TILE_SIZES) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `tile-option-btn${draft.size === size.id ? ' active' : ''}`;
    btn.dataset.tileSize = size.id;
    btn.textContent = size.label;
    btn.addEventListener('click', () => {
      if (!tileCustomizeDraft) return;
      tileCustomizeDraft.size = size.id;
      renderTileCustomizeModal();
    });
    sizeRow.appendChild(btn);
  }

  const swatches = $('tileColorSwatches');
  swatches.innerHTML = '';
  for (const color of TILE_COLORS) {
    const sw = document.createElement('button');
    sw.type = 'button';
    sw.className = `tile-color-swatch${
      draft.color.toLowerCase() === color.value.toLowerCase() ? ' active' : ''
    }`;
    sw.dataset.color = color.value;
    sw.style.setProperty('--swatch-color', color.value);
    sw.title = color.name;
    sw.setAttribute('aria-label', `Цвет: ${color.name}`);
    sw.addEventListener('click', () => {
      if (!tileCustomizeDraft) return;
      tileCustomizeDraft.color = color.value;
      renderTileCustomizeModal();
    });
    swatches.appendChild(sw);
  }
  const customColor = $('tileCustomColor');
  if (customColor) customColor.value = isHexColor(draft.color) ? draft.color : '#6366f1';

  const grid = $('tileIconGrid');
  grid.innerHTML = '';

  const letterBtn = document.createElement('button');
  letterBtn.type = 'button';
  letterBtn.className = `tile-icon-option${draft.icon === '' ? ' active' : ''}`;
  letterBtn.dataset.tileIcon = '';
  letterBtn.title = 'Без иконки — первая буква названия';
  const letter = document.createElement('span');
  letter.className = 'tile-icon-letter';
  letter.textContent = tileInitial(profile);
  const letterLabel = document.createElement('span');
  letterLabel.className = 'tile-icon-label';
  letterLabel.textContent = 'Буква';
  letterBtn.append(letter, letterLabel);
  letterBtn.addEventListener('click', () => {
    if (!tileCustomizeDraft) return;
    tileCustomizeDraft.icon = '';
    renderTileCustomizeModal();
  });
  grid.appendChild(letterBtn);

  for (const icon of MC_TILE_ICONS) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `tile-icon-option${draft.icon === icon.id ? ' active' : ''}`;
    btn.dataset.tileIcon = icon.id;
    btn.title = icon.name;
    btn.setAttribute('aria-label', `Иконка: ${icon.name}`);
    const img = document.createElement('img');
    img.src = `mc-icons/${icon.id}.png`;
    img.alt = '';
    img.draggable = false;
    img.addEventListener('error', () => {
      img.replaceWith(Object.assign(document.createElement('span'), {
        className: 'tile-icon-letter',
        textContent: '?',
      }));
    }, { once: true });
    const label = document.createElement('span');
    label.className = 'tile-icon-label';
    label.textContent = icon.name;
    btn.append(img, label);
    btn.addEventListener('click', () => {
      if (!tileCustomizeDraft) return;
      tileCustomizeDraft.icon = icon.id;
      renderTileCustomizeModal();
    });
    grid.appendChild(btn);
  }

  updateTilePreview();
}

if ($('tileCustomizeCloseBtn')) $('tileCustomizeCloseBtn').addEventListener('click', closeTileCustomize);
if ($('tileCustomizeCancelBtn')) $('tileCustomizeCancelBtn').addEventListener('click', closeTileCustomize);
if ($('tileCustomizeModal')) {
  $('tileCustomizeModal').addEventListener('mousedown', (e) => {
    if (e.target === $('tileCustomizeModal')) closeTileCustomize();
  });
}
if ($('tileResetBtn')) {
  $('tileResetBtn').addEventListener('click', () => {
    const profile = currentTileProfile();
    if (!profile) return;
    tileCustomizeDraft = defaultTileFor(profile);
    renderTileCustomizeModal();
  });
}
if ($('tileCustomColor')) {
  $('tileCustomColor').addEventListener('input', () => {
    if (!tileCustomizeDraft) return;
    const value = $('tileCustomColor').value;
    if (!isHexColor(value)) return;
    tileCustomizeDraft.color = value;
    document.querySelectorAll('#tileColorSwatches .tile-color-swatch').forEach((sw) => {
      sw.classList.toggle('active', String(sw.dataset.color).toLowerCase() === value.toLowerCase());
    });
    updateTilePreview();
  });
}
if ($('tileCustomizeSaveBtn')) {
  $('tileCustomizeSaveBtn').addEventListener('click', () => {
    const profile = currentTileProfile();
    const draft = tileCustomizeDraft;
    if (!profile || !draft) {
      closeTileCustomize();
      return;
    }
    setBuildTile(profile.id, { ...draft });
    closeTileCustomize();
    renderBuildsView();
    toast(`Оформление сборки «${profile.name || 'Без названия'}» сохранено.`);
  });
}

function closeBuildContextMenu() {
  const menu = $('buildContextMenu');
  if (menu) menu.hidden = true;
}

function openBuildContextMenu(profile, x, y) {
  const menu = $('buildContextMenu');
  if (!menu) return;
  menu.innerHTML = '';

  const title = document.createElement('div');
  title.className = 'context-menu-title';
  title.textContent = profile.name || 'Без названия';
  menu.appendChild(title);

  const openBtn = document.createElement('button');
  openBtn.type = 'button';
  openBtn.className = 'context-menu-item';
  openBtn.textContent = '📂 Открыть сборку';
  openBtn.addEventListener('click', () => {
    closeBuildContextMenu();
    openBuildDetail(profile.id);
  });
  menu.appendChild(openBtn);

  const editBtn = document.createElement('button');
  editBtn.type = 'button';
  editBtn.className = 'context-menu-item';
  editBtn.textContent = '✏️ Изменить';
  editBtn.title = 'Название, версия, загрузчик, оперативная память и другие настройки сборки';
  editBtn.addEventListener('click', () => {
    closeBuildContextMenu();
    openEditor(profile, profile);
  });
  menu.appendChild(editBtn);

  const duplicateBtn = document.createElement('button');
  duplicateBtn.type = 'button';
  duplicateBtn.className = 'context-menu-item';
  duplicateBtn.textContent = '📋 Создать копию';
  duplicateBtn.title = profile.separateDir
    ? 'Скопировать сборку вместе с папкой инстанса (моды, ресурспаки, миры и настройки)'
    : 'Создать сборку с такими же настройками';
  duplicateBtn.addEventListener('click', () => {
    closeBuildContextMenu();
    duplicateBuild(profile);
  });
  menu.appendChild(duplicateBtn);

  const customizeBtn = document.createElement('button');
  customizeBtn.type = 'button';
  customizeBtn.className = 'context-menu-item';
  customizeBtn.textContent = '🎨 Настроить плитку';
  customizeBtn.addEventListener('click', () => {
    closeBuildContextMenu();
    openTileCustomize(profile.id);
  });
  menu.appendChild(customizeBtn);

  const sep = document.createElement('div');
  sep.className = 'context-menu-sep';
  menu.appendChild(sep);

  const hideBtn = document.createElement('button');
  hideBtn.type = 'button';
  hideBtn.className = 'context-menu-item';
  if (isBuildHidden(profile.id)) {
    hideBtn.textContent = '👁 Вернуть на панель';
    hideBtn.addEventListener('click', () => {
      closeBuildContextMenu();
      setBuildHidden(profile.id, false);
    });
  } else {
    hideBtn.textContent = '🙈 Скрыть с панели';
    hideBtn.title = 'Убрать сборку из левой панели; плитка останется в разделе «Сборки»';
    hideBtn.addEventListener('click', () => {
      closeBuildContextMenu();
      setBuildHidden(profile.id, true);
    });
  }
  menu.appendChild(hideBtn);

  const dangerSep = document.createElement('div');
  dangerSep.className = 'context-menu-sep';
  menu.appendChild(dangerSep);

  const deleteBtn = document.createElement('button');
  deleteBtn.type = 'button';
  deleteBtn.className = 'context-menu-item danger';
  deleteBtn.textContent = '🗑 Удалить сборку';
  deleteBtn.title = 'Удалить сборку из лаунчера (файлы игры и сохранения останутся на диске)';
  deleteBtn.addEventListener('click', () => {
    closeBuildContextMenu();
    deleteBuildProfile(profile);
  });
  menu.appendChild(deleteBtn);

  menu.hidden = false;
  menu.style.left = '0px';
  menu.style.top = '0px';
  const rect = menu.getBoundingClientRect();
  const left = Math.max(8, Math.min(x, window.innerWidth - rect.width - 8));
  const top = Math.max(8, Math.min(y, window.innerHeight - rect.height - 8));
  menu.style.left = `${left}px`;
  menu.style.top = `${top}px`;
}

function loadHiddenBuilds() {
  if (hiddenBuildsState.loaded) return hiddenBuildsState;
  let ids = [];
  try {
    const parsed = JSON.parse(localStorage.getItem(HIDDEN_BUILDS_KEY) || '[]');
    if (Array.isArray(parsed)) ids = parsed.map(String);
  } catch (_) {
    ids = [];
  }
  hiddenBuildsState.ids = new Set(ids);
  hiddenBuildsState.loaded = true;
  return hiddenBuildsState;
}

function saveHiddenBuilds() {
  try {
    localStorage.setItem(HIDDEN_BUILDS_KEY, JSON.stringify(Array.from(hiddenBuildsState.ids)));
  } catch (_) {}
}

function isBuildHidden(profileId) {
  return loadHiddenBuilds().ids.has(profileId);
}

function setBuildHidden(profileId, hidden) {
  const st = loadHiddenBuilds();
  const profile = profilesState.profiles.find((p) => p.id === profileId);
  if (!profile) return;
  if (hidden) st.ids.add(profileId);
  else st.ids.delete(profileId);
  if (st.ids.size === 0) st.showHidden = false;
  saveHiddenBuilds();
  renderBuildsView();
  toast(
    hidden
      ? `Сборка «${profile.name}» скрыта с левой панели. Вернуть её можно в «Скрытые сборки» на панели.`
      : `Сборка «${profile.name}» возвращена на панель.`
  );
}

function buildPanelMeta(profile) {
  const parts = [`Minecraft ${profile.gameVersion || profile.versionId || '—'}`];
  if (profile.loader && profile.loader !== 'vanilla') {
    parts.push(`${loaderName(profile.loader)} ${profile.loaderVersion || ''}`.trim());
  }
  return parts.join(' • ');
}

function buildPanelRow(profile, activeId, hidden) {
  const row = document.createElement('div');
  row.className = `builds-panel-row${hidden ? ' is-hidden-build' : ''}`;

  const item = document.createElement('button');
  item.type = 'button';
  item.className = `builds-panel-item${profile.id === activeId ? ' active' : ''}`;
  item.dataset.profileId = profile.id;
  item.title = hidden
    ? `${profile.name} (скрыта с панели — ПКМ, чтобы вернуть)`
    : `${profile.name} — сделать активной (ПКМ: открыть или скрыть)`;
  const icon = document.createElement('span');
  icon.className = 'builds-panel-avatar';
  icon.setAttribute('aria-hidden', 'true');
  icon.textContent = (profile.name || '?').trim().charAt(0).toUpperCase() || '?';
  item.appendChild(icon);
  const text = document.createElement('span');
  text.className = 'builds-panel-text';
  const name = document.createElement('strong');
  name.className = 'builds-panel-name';
  name.textContent = profile.name || 'Без названия';
  text.appendChild(name);
  const meta = document.createElement('small');
  meta.className = 'builds-panel-meta';
  meta.textContent = buildPanelMeta(profile);
  text.appendChild(meta);
  item.appendChild(text);
  if (profile.id === activeId) {
    const check = document.createElement('span');
    check.className = 'builds-panel-active-mark';
    check.textContent = '✓';
    check.title = 'Активная сборка';
    item.appendChild(check);
  }
  item.addEventListener('click', () => activateProfile(profile.id));
  item.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    e.stopPropagation();
    openBuildContextMenu(profile, e.clientX, e.clientY);
  });
  row.appendChild(item);

  if (hidden) {
    const restore = document.createElement('button');
    restore.type = 'button';
    restore.className = 'builds-panel-restore';
    restore.textContent = 'Вернуть';
    restore.title = `Вернуть сборку «${profile.name}» на панель`;
    restore.addEventListener('click', (e) => {
      e.stopPropagation();
      setBuildHidden(profile.id, false);
    });
    row.appendChild(restore);
  }
  return row;
}

function renderBuildsPanel() {
  const nameEl = $('buildsActiveName');
  const metaEl = $('buildsActiveMeta');
  const nowLabel = $('buildsNowLabel');
  if (!nameEl || !metaEl) return;
  const st = loadHiddenBuilds();
  const profiles = profilesState.profiles;
  const profileIds = new Set(profiles.map((p) => p.id));
  let pruned = false;
  for (const id of Array.from(st.ids)) {
    if (!profileIds.has(id)) {
      st.ids.delete(id);
      pruned = true;
    }
  }
  if (pruned) saveHiddenBuilds();

  const tiles = loadBuildTiles();
  let tilesPruned = false;
  for (const id of Object.keys(tiles.map)) {
    if (!profileIds.has(id)) {
      delete tiles.map[id];
      tilesPruned = true;
    }
  }
  if (tilesPruned) saveBuildTiles();

  const active = activeProfile();
  const runningProfile =
    gameRunning && runningProfileId
      ? profiles.find((p) => p.id === runningProfileId) || null
      : null;
  const nowProfile = runningProfile || active;
  const nowBox = $('buildsNow');
  const initialEl = $('buildsActiveInitial');
  if (nowProfile) {
    if (nowLabel) nowLabel.textContent = runningProfile ? 'Сейчас в игре' : 'Активная сборка';
    if (nowBox) {
      nowBox.classList.toggle('is-running', !!runningProfile);
      nowBox.title = `${nowProfile.name || 'Без названия'}${runningProfile ? ' — игра запущена' : ''}`;
    }
    if (initialEl) initialEl.textContent = (nowProfile.name || '?').trim().charAt(0).toUpperCase() || '?';
    nameEl.textContent = nowProfile.name || 'Без названия';
    metaEl.textContent = `${buildPanelMeta(nowProfile)} • ОЗУ ${nowProfile.minMemoryMb}–${nowProfile.maxMemoryMb} МБ`;
  } else {
    if (nowLabel) nowLabel.textContent = 'Активная сборка';
    if (nowBox) {
      nowBox.classList.remove('is-running');
      nowBox.title = 'Нет активной сборки';
    }
    if (initialEl) initialEl.textContent = '+';
    nameEl.textContent = 'Нет сборки';
    metaEl.textContent = 'Создайте первую сборку или импортируйте .mrpack / .zip';
  }

  const hiddenProfiles = profiles.filter((p) => st.ids.has(p.id));
  const wrap = $('buildsPanelHiddenWrap');
  const toggle = $('buildsHiddenToggleBtn');
  const hiddenList = $('buildsHiddenList');
  if (!wrap || !toggle || !hiddenList) return;
  wrap.hidden = hiddenProfiles.length === 0;
  if (hiddenProfiles.length === 0) {
    st.showHidden = false;
    return;
  }
  toggle.textContent = `${st.showHidden ? '▾' : '▸'} Скрытые сборки (${hiddenProfiles.length})`;
  hiddenList.hidden = !st.showHidden;
  hiddenList.innerHTML = '';
  if (st.showHidden) {
    const frag = document.createDocumentFragment();
    for (const profile of hiddenProfiles) {
      frag.appendChild(buildPanelRow(profile, profilesState.activeId, true));
    }
    hiddenList.appendChild(frag);
  }
}

if ($('buildsHiddenToggleBtn')) {
  $('buildsHiddenToggleBtn').addEventListener('click', () => {
    const st = loadHiddenBuilds();
    st.showHidden = !st.showHidden;
    renderBuildsPanel();
  });
}

// ---------------------------------------------------------------------------
// Build extra tabs: servers, worlds, screenshots
// ---------------------------------------------------------------------------
function extraTabState(profileId, kind) {
  const key = `${profileId}::${kind}`;
  let st = buildsState.extras.get(key);
  if (!st) {
    st = { loading: false, loaded: false, error: null, data: null, seq: 0 };
    buildsState.extras.set(key, st);
  }
  return st;
}

function extraTabCommand(kind) {
  if (kind === 'servers') return 'get_servers';
  if (kind === 'network') return 'network_status';
  if (kind === 'worlds') return 'list_worlds';
  if (kind === 'screenshots') return 'list_screenshots';
  if (kind === 'crashes') return 'list_crashes';
  if (kind === 'backups') return 'list_backups';
  if (kind === 'compat') return 'check_profile_compat';
  return null;
}

async function loadBuildExtra(profileId, kind, force = false) {
  const cmd = extraTabCommand(kind);
  if (!cmd) return null;
  const st = extraTabState(profileId, kind);
  if (st.loading || (st.loaded && !force)) return st;
  const seq = ++st.seq;
  st.loading = true;
  st.error = null;
  try {
    const data = await invoke(cmd, kind === 'network' ? {} : { profileId });
    if (seq !== st.seq) return st;
    st.data = kind === 'compat' || kind === 'network' ? data || null : Array.isArray(data) ? data : [];
    st.loaded = true;
  } catch (err) {
    if (seq !== st.seq) return st;
    // Mark as "loaded" (attempted) so the view doesn't retry in a loop; the
    // error box offers an explicit «Повторить».
    st.loaded = true;
    st.error = errorText(err);
  } finally {
    if (seq === st.seq) {
      st.loading = false;
      if (currentView === 'builds') renderBuildsView();
    }
  }
  return st;
}

function reloadBuildExtra(profileId, kind) {
  // Force a reload; `loadBuildExtra` flips `loading` synchronously so the
  // immediate re-render shows the spinner.
  const st = extraTabState(profileId, kind);
  st.loaded = false;
  st.data = null;
  loadBuildExtra(profileId, kind, true);
  if (currentView === 'builds') renderBuildsView();
}

function formatDateTime(ms) {
  const value = Number(ms);
  if (!Number.isFinite(value) || value <= 0) return '';
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return '';
  try {
    return date.toLocaleString('ru-RU', {
      day: '2-digit',
      month: '2-digit',
      year: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  } catch (_) {
    return date.toLocaleString();
  }
}

async function openGameFolder(profileId, folder) {
  try {
    await invoke('open_game_folder', { profileId, folder: folder || null });
  } catch (err) {
    toast(`Не удалось открыть папку: ${errorText(err)}`, 'error');
  }
}

function serverPingKey(profileId, ip) {
  return `${profileId}::${ip}`;
}

async function pingBuildServer(profileId, ip) {
  const key = serverPingKey(profileId, ip);
  const current = serverPingState.get(key);
  if (current && current.loading) return;
  serverPingState.set(key, { loading: true, status: current ? current.status : null });
  if (currentView === 'builds') renderBuildsView();
  try {
    const status = await invoke('ping_server', { ip });
    serverPingState.set(key, { loading: false, status });
  } catch (err) {
    serverPingState.set(key, {
      loading: false,
      status: { ip, online: false, error: errorText(err) },
    });
  }
  if (currentView === 'builds') renderBuildsView();
}

function showServerEditorError(message) {
  const el = $('serverModalError');
  if (!el) return;
  el.textContent = message || '';
  el.hidden = !message;
}

function openServerEditor(profile, existing) {
  const modal = $('serverModal');
  if (!modal) return;
  serverEditor = {
    profileId: profile.id,
    originalIp: existing ? existing.ip : null,
    existing: existing || null,
  };
  $('serverModalTitle').textContent = existing ? 'Изменить сервер' : 'Добавить сервер';
  $('serverModalSubtitle').textContent = `Сборка «${profile.name || 'Без названия'}»`;
  $('serverNameInput').value = existing ? existing.name || '' : '';
  $('serverIpInput').value = existing ? existing.ip || '' : '';
  $('serverSaveBtn').disabled = false;
  $('serverSaveBtn').textContent = 'Сохранить';
  showServerEditorError('');
  modal.hidden = false;
  navRegisterModal('serverModal', () => openServerEditor(profile, existing));
  setTimeout(() => {
    if (!serverEditor) return;
    (existing ? $('serverNameInput') : $('serverIpInput')).focus();
  }, 0);
}

function closeServerEditor() {
  serverEditor = null;
  const modal = $('serverModal');
  if (modal && !modal.hidden) navNotifyModalClosed('serverModal');
  if (modal) modal.hidden = true;
  showServerEditorError('');
}

async function saveServerEditor() {
  if (!serverEditor) return;
  const profileId = serverEditor.profileId;
  const originalIp = serverEditor.originalIp;
  const existing = serverEditor.existing;
  const ip = $('serverIpInput').value.trim();
  const name = $('serverNameInput').value.trim();
  if (!ip) {
    showServerEditorError('Укажите адрес сервера, например play.example.com или 127.0.0.1:25565.');
    $('serverIpInput').focus();
    return;
  }
  const btn = $('serverSaveBtn');
  btn.disabled = true;
  btn.textContent = 'Сохранение…';
  showServerEditorError('');
  try {
    const server = {
      ip,
      name: name || ip,
      icon: existing && existing.icon ? existing.icon : '',
      acceptTextures:
        existing && typeof existing.acceptTextures === 'number' ? existing.acceptTextures : null,
    };
    const updated = await invoke('save_server', {
      profileId,
      server,
      originalIp: originalIp || null,
    });
    const st = extraTabState(profileId, 'servers');
    st.data = Array.isArray(updated) ? updated : [];
    st.loaded = true;
    st.error = null;
    if (originalIp && originalIp !== ip) {
      serverPingState.delete(serverPingKey(profileId, originalIp));
    }
    const label = name || ip;
    closeServerEditor();
    toast(existing ? `Сервер «${label}» обновлён.` : `Сервер «${label}» добавлен.`, 'success');
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    btn.disabled = false;
    btn.textContent = 'Сохранить';
    showServerEditorError(errorText(err));
  }
}

async function deleteBuildServer(profile, server) {
  const label = server.name || server.ip;
  const ok = await uiConfirm(`Удалить сервер «${label}» (${server.ip}) из списка?`, {
    title: 'Удалить сервер?',
    confirmLabel: 'Удалить',
    danger: true,
  });
  if (!ok) return;
  try {
    const updated = await invoke('delete_server', { profileId: profile.id, ip: server.ip });
    const st = extraTabState(profile.id, 'servers');
    st.data = Array.isArray(updated) ? updated : [];
    st.loaded = true;
    st.error = null;
    serverPingState.delete(serverPingKey(profile.id, server.ip));
    toast(`Сервер «${label}» удалён.`);
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось удалить сервер: ${errorText(err)}`, 'error');
  }
}

async function deleteBuildWorld(profile, world) {
  const ok = await uiConfirm(
    `Удалить мир «${world.name}» (папка ${world.folder})? Все файлы мира будут удалены безвозвратно.`,
    { title: 'Удалить мир?', confirmLabel: 'Удалить', danger: true }
  );
  if (!ok) return;
  try {
    const updated = await invoke('delete_world', { profileId: profile.id, folder: world.folder });
    const st = extraTabState(profile.id, 'worlds');
    st.data = Array.isArray(updated) ? updated : [];
    st.loaded = true;
    st.error = null;
    toast(`Мир «${world.name}» удалён.`);
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось удалить мир: ${errorText(err)}`, 'error');
  }
}

async function deleteBuildScreenshot(profile, shot) {
  const ok = await uiConfirm(`Удалить скриншот «${shot.name}»? Файл будет удалён с диска.`, {
    title: 'Удалить скриншот?',
    confirmLabel: 'Удалить',
    danger: true,
  });
  if (!ok) return;
  try {
    const updated = await invoke('delete_screenshot', { profileId: profile.id, name: shot.name });
    const st = extraTabState(profile.id, 'screenshots');
    st.data = Array.isArray(updated) ? updated : [];
    st.loaded = true;
    st.error = null;
    toast('Скриншот удалён.');
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось удалить скриншот: ${errorText(err)}`, 'error');
  }
}

function screenshotMetaText(shot) {
  const parts = [];
  if (shot.width && shot.height) parts.push(`${shot.width}×${shot.height}`);
  if (shot.size != null) parts.push(formatBytes(shot.size));
  const date = formatDateTime(shot.modifiedMs);
  if (date) parts.push(date);
  return parts.join(' · ');
}

function openScreenshotLightbox(profile, shot) {
  if (!shot || !shot.preview) return;
  screenshotLightbox = { profileId: profile.id, shot };
  $('screenshotModalTitle').textContent = shot.name;
  $('screenshotModalMeta').textContent = screenshotMetaText(shot);
  $('screenshotModalImg').src = shot.preview;
  $('screenshotModalImg').alt = shot.name;
  $('screenshotModal').hidden = false;
  navRegisterModal('screenshotModal', () => openScreenshotLightbox(profile, shot));
}

function closeScreenshotLightbox() {
  screenshotLightbox = null;
  const modal = $('screenshotModal');
  if (modal && !modal.hidden) navNotifyModalClosed('screenshotModal');
  if (modal) modal.hidden = true;
  if ($('screenshotModalImg')) $('screenshotModalImg').removeAttribute('src');
}

async function deleteLightboxScreenshot() {
  if (!screenshotLightbox) return;
  const { profileId, shot } = screenshotLightbox;
  const ok = await uiConfirm(`Удалить скриншот «${shot.name}»? Файл будет удалён с диска.`, {
    title: 'Удалить скриншот?',
    confirmLabel: 'Удалить',
    danger: true,
  });
  if (!ok) return;
  try {
    const updated = await invoke('delete_screenshot', { profileId, name: shot.name });
    const st = extraTabState(profileId, 'screenshots');
    st.data = Array.isArray(updated) ? updated : [];
    st.loaded = true;
    st.error = null;
    closeScreenshotLightbox();
    toast('Скриншот удалён.');
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось удалить скриншот: ${errorText(err)}`, 'error');
  }
}

if ($('serverModalCloseBtn')) $('serverModalCloseBtn').addEventListener('click', closeServerEditor);
if ($('serverCancelBtn')) $('serverCancelBtn').addEventListener('click', closeServerEditor);
if ($('serverSaveBtn')) $('serverSaveBtn').addEventListener('click', saveServerEditor);
if ($('serverModal')) {
  $('serverModal').addEventListener('mousedown', (e) => {
    if (e.target === $('serverModal')) closeServerEditor();
  });
  $('serverIpInput').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      saveServerEditor();
    }
  });
  $('serverNameInput').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      $('serverIpInput').focus();
    }
  });
  ['serverIpInput', 'serverNameInput'].forEach((id) => {
    $(id).addEventListener('input', () => showServerEditorError(''));
  });
}
if ($('screenshotModalCloseBtn')) {
  $('screenshotModalCloseBtn').addEventListener('click', closeScreenshotLightbox);
}
if ($('screenshotModalFolderBtn')) {
  $('screenshotModalFolderBtn').addEventListener('click', () => {
    if (screenshotLightbox) openGameFolder(screenshotLightbox.profileId, 'screenshots');
  });
}
if ($('screenshotModalDeleteBtn')) {
  $('screenshotModalDeleteBtn').addEventListener('click', deleteLightboxScreenshot);
}
if ($('screenshotModal')) {
  $('screenshotModal').addEventListener('mousedown', (e) => {
    if (e.target === $('screenshotModal')) closeScreenshotLightbox();
  });
}

function renderBuildsView() {
  const container = $('buildsViewList');
  const refreshBtn = $('buildsRefreshBtn');
  if (refreshBtn) refreshBtn.disabled = buildsState.loading;

  renderBuildsPanel();
  container.innerHTML = '';
  const profiles = profilesState.profiles;

  if (profiles.length === 0) {
    selectedBuildId = null;
    const empty = document.createElement('div');
    empty.className = 'empty-state';
    empty.textContent = 'Сборок пока нет. Нажмите «Новая сборка», чтобы создать первую.';
    container.appendChild(empty);
    return;
  }

  let selected = null;
  if (selectedBuildId) {
    selected = profiles.find((p) => p.id === selectedBuildId) || null;
    if (!selected) selectedBuildId = null;
  }

  if (selected) {
    const detail = document.createElement('div');
    detail.className = 'build-detail';

    const bar = document.createElement('div');
    bar.className = 'build-detail-bar';

    const back = document.createElement('button');
    back.type = 'button';
    back.className = 'btn small tonal build-detail-back';
    back.textContent = '← Все сборки';
    back.title = 'Вернуться к плиткам сборок';
    back.addEventListener('click', closeBuildDetail);
    bar.appendChild(back);

    const crumb = document.createElement('span');
    crumb.className = 'build-detail-crumb muted small';
    crumb.textContent = 'Содержимое сборки';
    bar.appendChild(crumb);

    const detailActions = document.createElement('div');
    detailActions.className = 'build-detail-actions';
    const duplicateDetail = document.createElement('button');
    duplicateDetail.type = 'button';
    duplicateDetail.className = 'btn small ghost';
    duplicateDetail.textContent = '📋 Копия';
    duplicateDetail.title = selected.separateDir
      ? 'Создать копию сборки вместе с папкой инстанса (моды, ресурспаки, миры и настройки)'
      : 'Создать сборку с такими же настройками';
    duplicateDetail.addEventListener('click', () => duplicateBuild(selected));
    detailActions.appendChild(duplicateDetail);

    const customize = document.createElement('button');
    customize.type = 'button';
    customize.className = 'btn small ghost';
    customize.textContent = '🎨 Вид плитки';
    customize.title = 'Изменить цвет, иконку, форму и размер плитки этой сборки';
    customize.addEventListener('click', () => openTileCustomize(selected.id));
    detailActions.appendChild(customize);
    bar.appendChild(detailActions);

    detail.appendChild(bar);
    detail.appendChild(renderBuildCard(selected));
    container.appendChild(detail);
    return;
  }

  const hint = document.createElement('div');
  hint.className = 'build-tiles-hint muted small';
  hint.textContent = 'Нажмите на плитку, чтобы открыть сборку и её контент. Кнопка 🎨 на плитке меняет цвет, иконку, форму и размер.';
  container.appendChild(hint);

  const grid = document.createElement('div');
  grid.className = 'build-tile-grid';
  const frag = document.createDocumentFragment();
  for (const profile of profiles) {
    frag.appendChild(createBuildTile(profile));
  }
  grid.appendChild(frag);
  container.appendChild(grid);

  if (buildsState.loading && buildsState.data.size === 0) {
    const loading = document.createElement('div');
    loading.className = 'build-tiles-loading muted small';
    loading.textContent = 'Сканирование содержимого сборок…';
    container.appendChild(loading);
  }
}

function getBuildUi(profileId) {
  let ui = buildsState.ui.get(profileId);
  if (!ui) {
    ui = { tab: 'mods', query: '', category: '' };
    buildsState.ui.set(profileId, ui);
  }
  return ui;
}

async function reloadBuildProfile(profileId) {
  try {
    const data = await invoke('list_installed_content', { profileId });
    buildsState.data.set(profileId, { data });
  } catch (err) {
    buildsState.data.set(profileId, { error: errorText(err) });
  }
  if (currentView === 'builds') renderBuildsView();
}

function makeBuildItemIcon(item, titleText) {
  const icon = document.createElement('div');
  icon.className = 'project-icon mini';
  const fallback = document.createElement('span');
  fallback.textContent = (titleText.trim().charAt(0) || '?').toUpperCase();
  icon.appendChild(fallback);
  if (item.iconUrl) {
    const img = document.createElement('img');
    img.alt = '';
    img.loading = 'lazy';
    img.referrerPolicy = 'no-referrer';
    img.addEventListener('load', () => icon.classList.add('has-image'));
    img.addEventListener('error', () => {
      img.remove();
      icon.classList.remove('has-image');
    });
    img.src = item.iconUrl;
    icon.appendChild(img);
    if (img.complete && img.naturalWidth > 0) icon.classList.add('has-image');
  }
  return icon;
}

function kindUpdatesFor(profileId, kind) {
  const state = buildsState.updates.get(profileId);
  const map = state && state.byKind && state.byKind[kind];
  return map instanceof Map ? map : null;
}

function updateForItem(profileId, kind, item) {
  const map = kindUpdatesFor(profileId, kind);
  if (!map) return null;
  if (map.has(item.name)) return map.get(item.name);
  if (item.projectId) {
    for (const upd of map.values()) {
      if (upd.projectId === item.projectId) return upd;
    }
  }
  return null;
}

async function checkBuildUpdates(profile) {
  const prev = buildsState.updates.get(profile.id) || {};
  if (prev.loading) return;
  buildsState.updates.set(profile.id, { ...prev, loading: true, error: null });
  if (currentView === 'builds') renderBuildsView();
  try {
    const list = await invoke('check_content_updates', { profileId: profile.id });
    const byKind = { mod: new Map(), resourcepack: new Map(), shader: new Map() };
    for (const upd of Array.isArray(list) ? list : []) {
      if (!upd || !upd.kind || !upd.name) continue;
      const map = byKind[upd.kind] || (byKind[upd.kind] = new Map());
      map.set(upd.name, upd);
    }
    buildsState.updates.set(profile.id, {
      loading: false,
      checked: true,
      checkedAt: Date.now(),
      error: null,
      byKind,
      count: Array.isArray(list) ? list.length : 0,
    });
  } catch (err) {
    buildsState.updates.set(profile.id, {
      ...prev,
      loading: false,
      checked: true,
      checkedAt: Date.now(),
      error: errorText(err),
      byKind: {},
      count: 0,
    });
  }
  if (currentView === 'builds') renderBuildsView();
}

async function setContentEnabled(profile, def, item, enabled, button) {
  if (button) button.disabled = true;
  const label = item.title || item.name;
  try {
    const updated = await invoke('set_content_enabled', {
      profileId: profile.id,
      kind: def.kind,
      name: item.name,
      enabled,
    });
    buildsState.data.set(profile.id, { data: updated });
    if (currentView === 'builds') renderBuildsView();
    toast(enabled ? `Мод «${label}» включён.` : `Мод «${label}» отключён.`, 'success');
  } catch (err) {
    if (button) button.disabled = false;
    toast(`Не удалось ${enabled ? 'включить' : 'отключить'} мод «${label}»: ${errorText(err)}`, 'error');
  }
}

async function performContentUpdate(profile, def, item, update, options = {}) {
  const button = options.button || null;
  const quiet = !!options.quiet;
  const label = item.title || update.title || item.name;
  const oldText = button ? button.textContent : '';
  if (button) {
    button.disabled = true;
    button.textContent = 'Обновление…';
  }
  try {
    const oldFiles = await collectOldFiles(profile.id, def.kind, update.projectId, item.name);
    const result = await invoke('install_content', {
      kind: def.kind,
      versionId: update.latestVersionId,
      projectTitle: update.title || label,
      profileId: profile.id,
    });
    if (result && result.fileName) {
      await removeReplacedFiles(profile.id, def.kind, update.projectId, oldFiles, result.fileName);
      if (item.disabled) {
        try {
          await invoke('set_content_enabled', {
            profileId: profile.id,
            kind: def.kind,
            name: result.fileName,
            enabled: false,
          });
        } catch (err) {
          console.warn('[vibauncher] не удалось сохранить отключённое состояние мода', err);
        }
      }
      recordInstall(
        profile.id,
        def.kind,
        { id: update.projectId, title: update.title || label },
        {
          id: update.latestVersionId,
          name: update.latestName,
          versionNumber: update.latestVersionNumber,
          gameVersions: profile.gameVersion ? [profile.gameVersion] : [],
          loaders:
            profile.loader && profile.loader !== 'vanilla' ? [profile.loader] : [],
        },
        result.fileName
      );
    }
    const map = kindUpdatesFor(profile.id, def.kind);
    if (map) {
      for (const [key, upd] of Array.from(map.entries())) {
        if (key === item.name || (upd && upd.projectId === update.projectId)) map.delete(key);
      }
    }
    const state = buildsState.updates.get(profile.id);
    if (state && state.byKind) {
      state.count = Object.values(state.byKind).reduce(
        (total, m) => total + (m instanceof Map ? m.size : 0),
        0
      );
    }
    if (!quiet) {
      toast(result && result.message ? result.message : `«${label}» обновлён.`, 'success');
    }
    await afterContentInstall(result, profile);
    return { ok: true, label };
  } catch (err) {
    if (button && button.isConnected) {
      button.disabled = false;
      button.textContent = oldText || 'Обновить';
    }
    if (!quiet) toast(`Не удалось обновить «${label}»: ${errorText(err)}`, 'error');
    return { ok: false, label, error: errorText(err) };
  }
}

async function applyContentUpdate(profile, def, item, update, button) {
  if (buildUpdateBusy) {
    toast('Другое обновление уже устанавливается, подождите…');
    return;
  }
  const label = item.title || update.title || item.name;
  const targetVersion = update.latestVersionNumber || update.latestName || update.latestVersionId;
  const disabledNote = item.disabled ? ' Мод останется отключённым.' : '';
  const ok = await uiConfirm(
    `Обновить «${label}» до версии ${targetVersion}? Текущий файл будет заменён.${disabledNote}`,
    { title: 'Обновить файл?', confirmLabel: 'Обновить', danger: false }
  );
  if (!ok) return;
  buildUpdateBusy = true;
  try {
    await performContentUpdate(profile, def, item, update, { button });
  } finally {
    buildUpdateBusy = false;
  }
}

async function applyAllContentUpdates(profile, def, items, button) {
  if (buildUpdateBusy) {
    toast('Обновление уже выполняется, подождите…');
    return;
  }
  const tasks = [];
  for (const item of items) {
    const update = updateForItem(profile.id, def.kind, item);
    if (update) tasks.push({ item, update });
  }
  if (!tasks.length) {
    toast('Доступных обновлений нет.');
    return;
  }
  const preview = tasks
    .slice(0, 15)
    .map(
      ({ item, update }) =>
        `• ${item.title || update.title || item.name} → ${update.latestVersionNumber || update.latestName || update.latestVersionId}`
    )
    .join('\n');
  const more = tasks.length > 15 ? `\n…и ещё ${tasks.length - 15}` : '';
  const ok = await uiConfirm(
    `Обновить все доступные файлы (${tasks.length})?\n\n${preview}${more}\n\nСтарые версии будут заменены по очереди. Отключённые моды останутся отключёнными.`,
    { title: 'Обновить всё?', confirmLabel: `Обновить (${tasks.length})`, danger: false }
  );
  if (!ok) return;
  if (buildUpdateBusy) {
    toast('Обновление уже выполняется, подождите…');
    return;
  }

  const updated = [];
  let failed = [];
  const runBatch = async (batch) => {
    buildUpdateBusy = true;
    if (button) {
      button.disabled = true;
      button.textContent = 'Обновление…';
    }
    try {
      for (const task of batch) {
        const res = await performContentUpdate(profile, def, task.item, task.update, { quiet: true });
        if (res.ok) updated.push(res.label);
        else failed.push({ label: res.label, error: res.error });
      }
    } finally {
      buildUpdateBusy = false;
    }
  };

  try {
    await runBatch(tasks);
    while (failed.length) {
      const failedText = failed
        .slice(0, 10)
        .map((f) => `• ${f.label}: ${f.error}`)
        .join('\n');
      const failedMore = failed.length > 10 ? `\n…и ещё ${failed.length - 10}` : '';
      const retry = await uiConfirm(
        `Обновлено: ${updated.length} из ${tasks.length}. Не удалось обновить: ${failed.length}.\n\n${failedText}${failedMore}\n\nПовторить обновление неудачных файлов?`,
        { title: 'Обновление завершено', confirmLabel: 'Повторить неудачные', cancelLabel: 'Закрыть', danger: false }
      );
      if (!retry) break;
      const retryTasks = tasks.filter((task) => {
        const label = task.item.title || task.update.title || task.item.name;
        return failed.some((f) => f.label === label);
      });
      if (!retryTasks.length) break;
      const freshFailed = [];
      failed = freshFailed;
      buildUpdateBusy = true;
      try {
        for (const task of retryTasks) {
          const res = await performContentUpdate(profile, def, task.item, task.update, { quiet: true });
          if (res.ok) updated.push(res.label);
          else failed.push({ label: res.label, error: res.error });
        }
      } finally {
        buildUpdateBusy = false;
      }
    }
    if (!failed.length) {
      toast(`Обновлено файлов: ${tasks.length}.`, 'success');
    } else {
      toast(`Обновлено: ${updated.length}, ошибок: ${failed.length}.`, 'error');
    }
  } finally {
    buildUpdateBusy = false;
    if (button && button.isConnected) {
      button.disabled = false;
    }
    refreshInstalledIndex(profile.id).catch(() => {});
    if (currentView === 'builds') renderBuildsView();
  }
}

function buildItemRow(profile, def, item) {
  const update = updateForItem(profile.id, def.kind, item);
  const row = document.createElement('div');
  row.className = `build-item${item.disabled ? ' is-disabled' : ''}${update ? ' has-update' : ''}`;

  const titleText = (item.title || item.name || 'Файл').trim();
  row.appendChild(makeBuildItemIcon(item, titleText));

  const body = document.createElement('div');
  body.className = 'build-item-body';

  const titleRow = document.createElement('div');
  titleRow.className = 'build-item-title-row';
  const name = document.createElement('span');
  name.className = 'build-item-name';
  name.textContent = titleText;
  titleRow.appendChild(name);

  const source = document.createElement('span');
  if (item.fromModrinth) {
    source.className = 'chip source-chip modrinth';
    source.textContent = 'Modrinth';
    source.title = 'Файл найден в базе Modrinth (проверено по SHA1) — доступна смена версии';
  } else {
    source.className = 'chip source-chip local';
    source.textContent = 'Локальный';
    source.title = 'Файл не найден в базе Modrinth — версия не определяется';
  }
  titleRow.appendChild(source);

  if (item.disabled) {
    const off = document.createElement('span');
    off.className = 'chip build-chip-disabled';
    off.textContent = 'Отключён';
    off.title = 'Файл лежит на диске как .disabled и не загружается игрой. Нажмите «Включить», чтобы вернуть мод.';
    titleRow.appendChild(off);
  }
  if (update) {
    const badge = document.createElement('span');
    badge.className = 'chip build-chip-update';
    badge.textContent = `↑ ${update.latestVersionNumber || 'обновление'}`;
    badge.title = `Доступна версия ${update.latestVersionNumber || update.latestName || update.latestVersionId}`;
    titleRow.appendChild(badge);
  }
  body.appendChild(titleRow);

  const file = document.createElement('div');
  file.className = 'build-item-file';
  file.textContent =
    item.name +
    (item.size != null ? ` · ${formatBytes(item.size)}` : '') +
    (item.disabled ? ' · не загружается игрой' : '');
  file.title = item.name;
  body.appendChild(file);

  if (Array.isArray(item.categories) && item.categories.length) {
    const chips = document.createElement('div');
    chips.className = 'chips';
    item.categories.slice(0, 3).forEach((cat) => {
      chips.appendChild(categoryChip(cat));
    });
    body.appendChild(chips);
  }
  row.appendChild(body);

  const actions = document.createElement('div');
  actions.className = 'build-item-actions';

  const rec = findInstallRecord(profile.id, def.kind, item.name);
  const projectId = item.projectId || (rec && rec.projectId) || '';

  if (update) {
    const updBtn = document.createElement('button');
    updBtn.type = 'button';
    updBtn.className = 'btn small primary build-update-btn';
    updBtn.textContent = 'Обновить';
    updBtn.title = `Обновить до версии ${update.latestVersionNumber || update.latestName || update.latestVersionId}`;
    updBtn.addEventListener('click', () =>
      applyContentUpdate(profile, def, item, update, updBtn)
    );
    actions.appendChild(updBtn);
  }

  if (def.kind === 'mod') {
    const toggleBtn = document.createElement('button');
    toggleBtn.type = 'button';
    toggleBtn.className = `btn small tonal build-toggle-btn${item.disabled ? ' is-off' : ''}`;
    toggleBtn.textContent = item.disabled ? 'Включить' : 'Отключить';
    toggleBtn.title = item.disabled
      ? 'Вернуть мод в игру: файл снова станет .jar'
      : 'Отключить мод без удаления: файл будет переименован в .jar.disabled и не загрузится игрой';
    toggleBtn.addEventListener('click', () =>
      setContentEnabled(profile, def, item, !!item.disabled, toggleBtn)
    );
    actions.appendChild(toggleBtn);
  }

  if (projectId) {
    const projectTitle = item.title || (rec && rec.projectTitle) || projectId;
    const versionBtn = document.createElement('button');
    versionBtn.type = 'button';
    versionBtn.className = 'btn small';
    versionBtn.textContent = 'Сменить версию';
    versionBtn.title = `Сменить версию: ${projectTitle}`;
    versionBtn.addEventListener('click', () =>
      openVersionChooser({
        profileId: profile.id,
        kind: def.kind,
        projectId,
        projectTitle,
        fileName: item.name,
        iconUrl: item.iconUrl || '',
      })
    );
    actions.appendChild(versionBtn);
  }

  const del = document.createElement('button');
  del.type = 'button';
  del.className = 'btn small ghost-danger';
  del.textContent = 'Удалить';
  del.addEventListener('click', async () => {
    const ok = await uiConfirm(`Удалить «${titleText}»? Это действие нельзя отменить.`, {
      title: 'Удалить файл?',
      confirmLabel: 'Удалить',
      danger: true,
    });
    if (!ok) return;
    del.disabled = true;
    try {
      const updated = await invoke('delete_installed_content', {
        profileId: profile.id,
        kind: def.kind,
        name: item.name,
      });
      forgetInstallRecord(profile.id, def.kind, item.name, projectId || undefined);
      buildsState.data.set(profile.id, { data: updated });
      refreshInstalledIndex(profile.id).catch(() => {});
      renderBuildsView();
      toast(`«${titleText}» удалён(а).`);
    } catch (err) {
      del.disabled = false;
      toast(`Не удалось удалить: ${errorText(err)}`, 'error');
    }
  });
  actions.appendChild(del);
  row.appendChild(actions);
  return row;
}

function buildVisibleItems(profile, kind, rawItems) {
  const list = Array.isArray(rawItems) ? rawItems : [];
  const filters = profileVersionFilters(kind, profile);
  const items = list.filter((item) => itemCompatibleWithFilters(item, filters, kind));
  return { items, hidden: list.length - items.length };
}

function buildContentSection(profile, def, rawItems, ui) {
  const frag = document.createDocumentFragment();
  const visible = buildVisibleItems(profile, def.kind, rawItems);
  const items = visible.items;

  const tools = document.createElement('div');
  tools.className = 'build-content-tools';

  const searchBox = document.createElement('div');
  searchBox.className = 'search-box';
  const searchInput = document.createElement('input');
  searchInput.type = 'search';
  searchInput.className = 'input search-input build-search';
  searchInput.placeholder = `Поиск: ${def.title.toLowerCase()} — название, файл, тема…`;
  searchInput.autocomplete = 'off';
  searchInput.spellcheck = false;
  searchInput.value = ui.query || '';
  searchBox.appendChild(searchInput);

  const allCats = new Set();
  for (const item of items) {
    for (const cat of item.categories || []) allCats.add(cat);
  }
  const catList = Array.from(allCats).sort((a, b) => a.localeCompare(b, 'ru'));
  if (ui.category && !allCats.has(ui.category)) ui.category = '';

  const catSelect = document.createElement('select');
  catSelect.className = 'input select build-category';
  catSelect.title = 'Фильтр по теме (категории Modrinth)';
  const anyOpt = document.createElement('option');
  anyOpt.value = '';
  anyOpt.textContent = '🏷️ Все темы';
  catSelect.appendChild(anyOpt);
  for (const cat of catList) {
    const opt = document.createElement('option');
    opt.value = cat;
    opt.textContent = categoryLabel(cat);
    catSelect.appendChild(opt);
  }
  catSelect.value = ui.category || '';
  catSelect.hidden = catList.length === 0;

  tools.appendChild(searchBox);
  tools.appendChild(catSelect);

  const updState = buildsState.updates.get(profile.id);
  const updLoading = !!(updState && updState.loading);
  const updButton = document.createElement('button');
  updButton.type = 'button';
  updButton.className = 'btn small tonal build-updates-btn';
  updButton.textContent = updLoading
    ? 'Проверка обновлений…'
    : updState && updState.checked
    ? '🔄 Проверить снова'
    : '🔄 Проверить обновления';
  updButton.disabled = updLoading;
  updButton.title =
    'Найти на Modrinth новые версии установленных файлов, совместимые с версией игры и загрузчиком этой сборки';
  updButton.addEventListener('click', () => checkBuildUpdates(profile));
  tools.appendChild(updButton);
  const kindUpdateMap = kindUpdatesFor(profile.id, def.kind);
  const updateCount = kindUpdateMap ? kindUpdateMap.size : 0;
  if (updateCount > 0 && items.length > 0) {
    const allBtn = document.createElement('button');
    allBtn.type = 'button';
    allBtn.className = 'btn small primary build-updates-all-btn';
    allBtn.textContent = `⬇ Обновить всё (${updateCount})`;
    allBtn.title = 'Обновить все доступные файлы этого раздела по очереди: подтверждение со списком, отчёт об итогах и повтор для неудачных';
    allBtn.disabled = updLoading || buildUpdateBusy;
    allBtn.addEventListener('click', () => applyAllContentUpdates(profile, def, items, allBtn));
    tools.appendChild(allBtn);
  }
  tools.hidden = items.length === 0;

  const hint = document.createElement('div');
  hint.className = 'build-drop-hint';
  hint.textContent =
    def.kind === 'resourcepack' || def.kind === 'shader'
      ? `Перетащите .zip (или папку) в карточку сборки — файл попадёт в раздел «${def.title}». Моды (.jar) добавляются во вкладку «Моды».`
      : 'Перетащите .jar (моды) или .zip (ресурспаки и шейдеры) в карточку сборки — файлы добавятся без выбора папок.';

  const list = document.createElement('div');
  list.className = 'build-group-items';

  function applyBuildFilter() {
    const q = (ui.query || '').trim().toLowerCase();
    const filtered = items.filter((item) => {
      if (ui.category && !(item.categories || []).includes(ui.category)) return false;
      if (!q) return true;
      const hay = [
        item.title,
        item.name,
        item.projectId,
        item.slug,
        item.projectType,
        (item.categories || []).join(' '),
        item.fromModrinth ? 'modrinth' : 'локальный',
      ]
        .filter(Boolean)
        .join(' ')
        .toLowerCase();
      return hay.includes(q);
    });

    list.innerHTML = '';
    if (filtered.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'build-group-empty';
      if (items.length === 0) {
        if (visible.hidden > 0) {
          empty.textContent = `Пока пусто для этой версии/загрузчика. Скрыто файлов от других версий: ${visible.hidden}. Добавьте ${def.title.toLowerCase()} через раздел «Контент» или перетащите файлы в карточку сборки.`;
        } else {
          empty.textContent = `Пока пусто. Добавьте ${def.title.toLowerCase()} через раздел «Контент» или перетащите файлы в карточку сборки.`;
        }
      } else {
        empty.appendChild(document.createTextNode('Ничего не найдено по запросу или теме. '));
        const reset = document.createElement('button');
        reset.type = 'button';
        reset.className = 'link-btn';
        reset.textContent = 'Сбросить поиск и тему';
        reset.addEventListener('click', () => {
          ui.query = '';
          ui.category = '';
          searchInput.value = '';
          catSelect.value = '';
          applyBuildFilter();
        });
        empty.appendChild(reset);
      }
      list.appendChild(empty);
      return;
    }

    const rows = document.createDocumentFragment();
    for (const item of filtered) rows.appendChild(buildItemRow(profile, def, item));
    list.appendChild(rows);
  }

  searchInput.addEventListener('input', () => {
    ui.query = searchInput.value;
    applyBuildFilter();
  });
  catSelect.addEventListener('change', () => {
    ui.category = catSelect.value;
    applyBuildFilter();
  });
  applyBuildFilter();

  frag.appendChild(tools);
  if (updState && updState.checked && !updState.loading) {
    if (updState.error) {
      const box = document.createElement('div');
      box.className = 'notice error build-updates-status';
      box.textContent = `Не удалось проверить обновления: ${updState.error}`;
      frag.appendChild(box);
    } else if (items.length > 0) {
      const kindMap = kindUpdatesFor(profile.id, def.kind);
      const count = kindMap ? kindMap.size : 0;
      const box = document.createElement('div');
      box.className = `notice ${count > 0 ? 'warn' : 'info'} build-updates-status`;
      if (count > 0) {
        const loaderNote =
          profile.loader && profile.loader !== 'vanilla'
            ? ` · ${loaderName(profile.loader)}`
            : '';
        box.textContent = `Доступны обновления: ${count} (Minecraft ${profile.gameVersion || '—'}${loaderNote}). Нажмите «Обновить» у нужного файла или «Обновить всё», чтобы установить новые версии вместо старых.`;
      } else {
        box.textContent =
          'Обновлений не найдено: установлены последние совместимые версии. Локальные файлы без привязки к Modrinth не проверяются.';
      }
      frag.appendChild(box);
    }
  }
  frag.appendChild(hint);
  if (visible.hidden > 0) {
    const hiddenNote = document.createElement('div');
    hiddenNote.className = 'build-hidden-note';
    hiddenNote.textContent = `Скрыто файлов для других версий или загрузчиков: ${visible.hidden}`;
    frag.appendChild(hiddenNote);
  }
  frag.appendChild(list);
  return frag;
}

// ---------------------------------------------------------------------------
// Build extra tabs rendering: servers, worlds, screenshots
// ---------------------------------------------------------------------------
function extraRefreshButton(profile, key, loading) {
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'btn small ghost build-extra-refresh';
  btn.textContent = loading ? 'Обновление…' : '🔄 Обновить';
  btn.disabled = !!loading;
  btn.title = 'Перечитать данные с диска';
  btn.addEventListener('click', () => reloadBuildExtra(profile.id, key));
  return btn;
}

function extraHint(text) {
  const hint = document.createElement('div');
  hint.className = 'build-drop-hint';
  hint.textContent = text;
  return hint;
}

function extraPlaceholder(text) {
  const el = document.createElement('div');
  el.className = 'build-extra-status muted small';
  el.textContent = text;
  return el;
}

function extraEmpty(text) {
  const el = document.createElement('div');
  el.className = 'build-group-empty build-extra-empty';
  el.textContent = text;
  return el;
}

function extraErrorBox(profile, key, message) {
  const box = document.createElement('div');
  box.className = 'notice error build-extra-error';
  box.appendChild(document.createTextNode(`Не удалось загрузить данные: ${message} `));
  const retry = document.createElement('button');
  retry.type = 'button';
  retry.className = 'link-btn';
  retry.textContent = 'Повторить';
  retry.addEventListener('click', () => reloadBuildExtra(profile.id, key));
  box.appendChild(retry);
  return box;
}

function serverIconSrc(icon) {
  const value = String(icon || '').trim();
  if (!value) return '';
  if (value.startsWith('data:image/')) return value;
  if (!/^[A-Za-z0-9+/=\s]+$/.test(value)) return '';
  return `data:image/png;base64,${value.replace(/\s+/g, '')}`;
}

function serverItemRow(profile, server) {
  const row = document.createElement('div');
  row.className = 'server-item';

  const icon = document.createElement('div');
  icon.className = 'server-icon';
  const src = serverIconSrc(server.icon);
  if (src) {
    const img = document.createElement('img');
    img.alt = '';
    img.loading = 'lazy';
    img.src = src;
    img.addEventListener('error', () => {
      img.remove();
      icon.textContent = '🌐';
    });
    icon.appendChild(img);
  } else {
    icon.textContent = '🌐';
  }
  row.appendChild(icon);

  const body = document.createElement('div');
  body.className = 'server-body';

  const titleRow = document.createElement('div');
  titleRow.className = 'server-title-row';
  const name = document.createElement('span');
  name.className = 'server-name';
  name.textContent = server.name || server.ip;
  name.title = server.name || server.ip;
  titleRow.appendChild(name);
  const ipEl = document.createElement('span');
  ipEl.className = 'server-ip';
  ipEl.textContent = server.ip;
  titleRow.appendChild(ipEl);
  body.appendChild(titleRow);

  const ping = serverPingState.get(serverPingKey(profile.id, server.ip));
  const status = ping && ping.status;
  const statusLine = document.createElement('div');
  statusLine.className = 'server-status-line small';
  if (ping && ping.loading) {
    statusLine.classList.add('muted');
    statusLine.textContent = 'Проверка статуса…';
  } else if (status) {
    if (status.online) {
      const online = document.createElement('span');
      online.className = 'server-online';
      online.textContent = '● Онлайн';
      statusLine.appendChild(online);
      const details = [`${status.playersOnline != null ? status.playersOnline : 0}/${status.playersMax != null ? status.playersMax : 0} игроков`];
      if (status.pingMs != null) details.push(`${status.pingMs} мс`);
      if (status.version) details.push(status.version);
      const rest = document.createElement('span');
      rest.className = 'muted';
      rest.textContent = ` · ${details.join(' · ')}`;
      statusLine.appendChild(rest);
    } else {
      const offline = document.createElement('span');
      offline.className = 'server-offline';
      offline.textContent = '● Недоступен';
      statusLine.appendChild(offline);
      if (status.error) {
        const err = document.createElement('span');
        err.className = 'muted';
        err.textContent = ` · ${status.error}`;
        statusLine.appendChild(err);
      }
    }
  } else {
    statusLine.classList.add('muted');
    statusLine.textContent = 'Статус не проверен — нажмите «Проверить».';
  }
  body.appendChild(statusLine);

  if (status && status.online && status.motd) {
    const motd = document.createElement('div');
    motd.className = 'server-motd small';
    motd.textContent = status.motd;
    motd.title = status.motd;
    body.appendChild(motd);
  }
  row.appendChild(body);

  const actions = document.createElement('div');
  actions.className = 'server-actions';
  const loading = !!(ping && ping.loading);
  const join = document.createElement('button');
  join.type = 'button';
  join.className = 'btn small primary server-join-btn';
  join.textContent = '▶ Зайти';
  join.title = `Сделать сборку активной и сразу подключиться к ${server.ip}`;
  join.disabled = playBusy;
  join.addEventListener('click', async () => {
    if (playBusy) return;
    const ok = await activateProfile(profile.id);
    if (!ok) return;
    if (javaRefreshPromise) {
      await javaRefreshPromise;
    } else {
      await refreshJavaForProfile(true);
    }
    if (!javaOk || playBusy) return;
    playGame(server.ip);
  });
  actions.appendChild(join);
  const check = document.createElement('button');
  check.type = 'button';
  check.className = 'btn small tonal server-check-btn';
  check.textContent = loading ? 'Проверка…' : 'Проверить';
  check.disabled = loading;
  check.title = `Опросить сервер ${server.ip}: статус, версия, игроки, MOTD и пинг`;
  check.addEventListener('click', () => pingBuildServer(profile.id, server.ip));
  actions.appendChild(check);

  const edit = document.createElement('button');
  edit.type = 'button';
  edit.className = 'btn small ghost';
  edit.textContent = 'Изменить';
  edit.title = 'Изменить название или адрес сервера';
  edit.addEventListener('click', () => openServerEditor(profile, server));
  actions.appendChild(edit);

  const del = document.createElement('button');
  del.type = 'button';
  del.className = 'btn small ghost-danger';
  del.textContent = 'Удалить';
  del.addEventListener('click', () => deleteBuildServer(profile, server));
  actions.appendChild(del);
  row.appendChild(actions);
  return row;
}

function buildServersTab(profile, st) {
  const frag = document.createDocumentFragment();
  const bar = document.createElement('div');
  bar.className = 'build-extra-bar';
  const addBtn = document.createElement('button');
  addBtn.type = 'button';
  addBtn.className = 'btn small primary';
  addBtn.textContent = '➕ Добавить сервер';
  addBtn.title = 'Сохранить адрес сервера в servers.dat этой сборки';
  addBtn.addEventListener('click', () => openServerEditor(profile));
  bar.appendChild(addBtn);
  bar.appendChild(extraRefreshButton(profile, 'servers', st.loading));
  frag.appendChild(bar);
  frag.appendChild(
    extraHint(
      'Серверы хранятся в servers.dat этой сборки и появляются в игре в меню «Сетевая игра». «Проверить» опрашивает сервер по протоколу Minecraft: статус, версия, игроки, MOTD и пинг.'
    )
  );
  if (st.error) {
    frag.appendChild(extraErrorBox(profile, 'servers', st.error));
    return frag;
  }
  if (!st.loaded) {
    frag.appendChild(extraPlaceholder('Загрузка списка серверов…'));
    return frag;
  }
  const list = document.createElement('div');
  list.className = 'build-group-items server-list';
  const servers = Array.isArray(st.data) ? st.data : [];
  if (servers.length === 0) {
    list.appendChild(
      extraEmpty(
        'Серверов пока нет. Нажмите «Добавить сервер», чтобы сохранить адрес в servers.dat этой сборки.'
      )
    );
  } else {
    for (const server of servers) list.appendChild(serverItemRow(profile, server));
  }
  frag.appendChild(list);
  return frag;
}

// --- Network tab (UPnP LAN port forwarding) --------------------------------

function networkUi(st) {
  if (!st.ui) {
    st.ui = { port: '', busy: false, detectBusy: false, opened: null, actionError: null };
  }
  return st.ui;
}

function networkActionError(frag, ui) {
  if (!ui.actionError) return;
  const box = document.createElement('div');
  box.className = 'notice error build-extra-error network-action-error';
  box.textContent = ui.actionError;
  frag.appendChild(box);
}

function networkMappingRow(profile, st, mapping, ui) {
  const row = document.createElement('div');
  row.className = 'server-item network-mapping';

  const info = document.createElement('div');
  info.className = 'network-mapping-info';
  const address = document.createElement('div');
  address.className = 'network-address';
  address.textContent = mapping.publicAddress || '';
  info.appendChild(address);
  const sub = document.createElement('div');
  sub.className = 'muted small';
  sub.textContent = `TCP-порт ${mapping.port} → ${mapping.internalIp}:${mapping.port}`;
  info.appendChild(sub);
  row.appendChild(info);

  const actions = document.createElement('div');
  actions.className = 'row-actions';
  const copy = document.createElement('button');
  copy.type = 'button';
  copy.className = 'btn small tonal';
  copy.textContent = '📋 Копировать';
  copy.disabled = !mapping.publicAddress || ui.busy;
  copy.addEventListener('click', () => {
    copyToClipboard(mapping.publicAddress, 'Адрес для друга скопирован.');
  });
  actions.appendChild(copy);

  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'btn small ghost-danger';
  close.textContent = 'Закрыть';
  close.title = 'Снять правило проброса порта на роутере';
  close.disabled = ui.busy;
  close.addEventListener('click', async () => {
    if (ui.busy) return;
    ui.busy = true;
    ui.actionError = null;
    renderBuildsView();
    try {
      await invoke('close_lan_port', { port: mapping.port });
      if (st.data && Array.isArray(st.data.mappedPorts)) {
        st.data.mappedPorts = st.data.mappedPorts.filter((p) => p.port !== mapping.port);
      }
      if (ui.opened && ui.opened.port === mapping.port) ui.opened = null;
      toast(`Доступ к порту ${mapping.port} закрыт.`);
    } catch (err) {
      ui.actionError = errorText(err);
    } finally {
      ui.busy = false;
      renderBuildsView();
    }
  });
  actions.appendChild(close);
  row.appendChild(actions);
  return row;
}

function buildNetworkTab(profile, st) {
  const ui = networkUi(st);
  const frag = document.createDocumentFragment();
  const data = st.data || {};
  const mapped = Array.isArray(data.mappedPorts) ? data.mappedPorts : [];

  const bar = document.createElement('div');
  bar.className = 'build-extra-bar';
  bar.appendChild(extraRefreshButton(profile, 'network', st.loading || ui.detectBusy));
  if (mapped.length) {
    const closeAll = document.createElement('button');
    closeAll.type = 'button';
    closeAll.className = 'btn small ghost-danger';
    closeAll.textContent = 'Закрыть все порты';
    closeAll.disabled = ui.busy;
    closeAll.addEventListener('click', async () => {
      if (ui.busy) return;
      ui.busy = true;
      ui.actionError = null;
      renderBuildsView();
      try {
        await invoke('close_all_lan_ports');
        if (st.data) st.data.mappedPorts = [];
        ui.opened = null;
        toast('Все правила проброса портов закрыты.');
      } catch (err) {
        ui.actionError = errorText(err);
      } finally {
        ui.busy = false;
        renderBuildsView();
      }
    });
    bar.appendChild(closeAll);
  }
  frag.appendChild(bar);
  frag.appendChild(
    extraHint(
      'Откройте мир в Minecraft (Esc → «Открыть для сети»), затем нажмите «Определить порт» или введите порт из чата вручную. Лаунчер попросит роутер открыть TCP-порт по UPnP — друг подключится по адресу «Сетевая игра → Добавить сервер».'
    )
  );

  if (st.error) {
    frag.appendChild(extraErrorBox(profile, 'network', st.error));
    return frag;
  }
  if (!st.loaded) {
    frag.appendChild(extraPlaceholder('Проверка сети и UPnP-роутера…'));
    return frag;
  }

  const status = document.createElement('div');
  status.className = `notice network-status ${data.upnpAvailable ? 'info' : 'warn'}`;
  const statusTitle = document.createElement('div');
  statusTitle.className = 'network-status-title';
  statusTitle.textContent = data.upnpAvailable
    ? 'UPnP-роутер найден'
    : 'UPnP-роутер не найден';
  status.appendChild(statusTitle);

  const facts = [
    ['Локальный IP', data.localIp || '—'],
    ['Внешний IP', data.externalIp || '—'],
    ['Шлюз UPnP', data.gateway || '—'],
  ];
  const grid = document.createElement('div');
  grid.className = 'network-facts';
  for (const [label, value] of facts) {
    const item = document.createElement('div');
    item.className = 'network-fact';
    const k = document.createElement('span');
    k.className = 'network-fact-label';
    k.textContent = label;
    const v = document.createElement('span');
    v.className = 'network-fact-value';
    v.textContent = value;
    item.appendChild(k);
    item.appendChild(v);
    grid.appendChild(item);
  }
  status.appendChild(grid);
  frag.appendChild(status);

  if (data.error) {
    const errBox = document.createElement('div');
    errBox.className = 'notice warn build-extra-error network-data-error';
    errBox.textContent = data.error;
    frag.appendChild(errBox);
  }
  if (data.warning) {
    const warnBox = document.createElement('div');
    warnBox.className = 'notice warn build-extra-error network-data-error';
    warnBox.textContent = data.warning;
    frag.appendChild(warnBox);
  }
  networkActionError(frag, ui);

  if (mapped.length) {
    const list = document.createElement('div');
    list.className = 'server-list network-list';
    for (const mapping of mapped) {
      list.appendChild(networkMappingRow(profile, st, mapping, ui));
    }
    frag.appendChild(list);
  }

  const form = document.createElement('div');
  form.className = 'network-form';
  const field = document.createElement('label');
  field.className = 'field network-port-field';
  const fieldLabel = document.createElement('span');
  fieldLabel.className = 'field-label';
  fieldLabel.textContent = 'Порт для проброса (TCP)';
  field.appendChild(fieldLabel);
  const input = document.createElement('input');
  input.type = 'number';
  input.className = 'input';
  input.min = '1024';
  input.max = '65535';
  input.placeholder = '25565';
  input.value = ui.port || '';
  input.disabled = ui.busy || ui.detectBusy;
  input.addEventListener('input', () => {
    ui.port = input.value;
  });
  field.appendChild(input);
  form.appendChild(field);

  const detectBtn = document.createElement('button');
  detectBtn.type = 'button';
  detectBtn.className = 'btn small tonal';
  detectBtn.textContent = ui.detectBusy ? 'Поиск в логе…' : '🔎 Определить порт';
  detectBtn.title = 'Найти «Local game hosted on port …» в logs/latest.log этой сборки';
  detectBtn.disabled = ui.busy || ui.detectBusy;
  detectBtn.addEventListener('click', async () => {
    if (ui.detectBusy || ui.busy) return;
    ui.detectBusy = true;
    ui.actionError = null;
    renderBuildsView();
    try {
      const port = await invoke('detect_lan_port', { profileId: profile.id });
      if (port) {
        ui.port = String(port);
        toast(`Порт из лога Minecraft: ${port}.`);
      } else {
        ui.actionError =
          'В последнем логе Minecraft не найден открытый для сети мир. Откройте мир в игре (Esc → «Открыть для сети») и нажмите «Определить порт» ещё раз.';
      }
    } catch (err) {
      ui.actionError = errorText(err);
    } finally {
      ui.detectBusy = false;
      renderBuildsView();
    }
  });
  form.appendChild(detectBtn);

  const openBtn = document.createElement('button');
  openBtn.type = 'button';
  openBtn.className = 'btn small primary';
  openBtn.textContent = ui.busy ? 'Открываю порт…' : '📡 Открыть доступ';
  openBtn.disabled = ui.busy || ui.detectBusy;
  openBtn.addEventListener('click', async () => {
    if (ui.busy || ui.detectBusy) return;
    const port = Number(ui.port);
    if (!Number.isInteger(port) || port < 1024 || port > 65535) {
      ui.actionError = 'Укажите порт от 1024 до 65535 (например, 25565 или порт из чата Minecraft).';
      renderBuildsView();
      return;
    }
    ui.busy = true;
    ui.actionError = null;
    renderBuildsView();
    try {
      const res = await invoke('open_lan_port', { port });
      ui.opened = res;
      if (!st.data) st.data = {};
      if (!Array.isArray(st.data.mappedPorts)) st.data.mappedPorts = [];
      if (!st.data.mappedPorts.some((p) => p.port === res.port)) {
        st.data.mappedPorts.push({
          port: res.port,
          publicAddress: res.publicAddress,
          internalIp: res.internalIp,
          externalIp: res.externalIp,
        });
      }
      toast(`Порт ${port} открыт для друзей.`);
    } catch (err) {
      ui.actionError = errorText(err);
    } finally {
      ui.busy = false;
      renderBuildsView();
    }
  });
  form.appendChild(openBtn);
  frag.appendChild(form);

  const help = document.createElement('div');
  help.className = 'notice info network-help';
  help.textContent =
    'Друг добавляет сервер: Minecraft → «Сетевая игра» → «Добавить сервер» → адрес из строки выше. Доступ работает, пока мир открыт для сети и правило не закрыто; при выходе из игры лаунчер сам снимает проброс. UPnP — это проброс порта на вашем роутере, а не туннель через сервер: нужен публичный IP и включённый UPnP. Если провайдер прячет вас за NAT, используйте Radmin VPN, ZeroTier или Tailscale.';
  frag.appendChild(help);

  return frag;
}

// --- Standalone «Сетевая игра» view ----------------------------------------
const networkViewState = {
  profileId: null,
  loading: false,
  loaded: false,
  loadedKey: '',
  error: null,
  data: null,
  ui: { port: '', busy: false, detectBusy: false, opened: null, actionError: null },
  seq: 0,
  detectedPort: null,
  notifiedPort: null,
};

const portholeState = {
  status: null,
  sig: '',
  loaded: false,
  loading: false,
  busy: '',
  error: '',
  hostPort: '',
  joinCode: '',
};

async function refreshPortholeStatus() {
  if (portholeState.loading) return;
  portholeState.loading = true;
  try {
    const res = await invoke('porthole_status');
    const sig = JSON.stringify(res || null);
    const changed = sig !== portholeState.sig;
    portholeState.status = res || null;
    portholeState.sig = sig;
    portholeState.loaded = true;
    if (changed && currentView === 'network' && !portholeState.busy) renderNetworkView();
  } catch (err) {
    if (!portholeState.loaded) {
      portholeState.error = errorText(err);
      portholeState.loaded = true;
      if (currentView === 'network' && !portholeState.busy) renderNetworkView();
    }
  } finally {
    portholeState.loading = false;
  }
}

setInterval(() => {
  if (currentView === 'network') refreshPortholeStatus();
}, 4000);

async function runPortholeAction(kind, action, okMessage) {
  if (portholeState.busy) return;
  portholeState.busy = kind;
  portholeState.error = '';
  renderNetworkView();
  try {
    await action();
    portholeState.sig = '';
    toast(okMessage, 'success');
    await refreshPortholeStatus();
  } catch (err) {
    portholeState.error = errorText(err);
  } finally {
    portholeState.busy = '';
    portholeState.sig = '';
    if (currentView === 'network') renderNetworkView();
  }
}

function buildPortholeBlock(ui) {
  const box = document.createElement('div');
  box.className = 'card network-porthole';

  const title = document.createElement('div');
  title.className = 'network-status-title';
  title.textContent = '📡 Porthole — друг по интернету без настройки роутера';
  box.appendChild(title);

  const intro = document.createElement('p');
  intro.className = 'muted small network-porthole-intro';
  intro.textContent =
    'Porthole (© SeStudio, GPL-3.0-or-later) создаёт защищённый туннель между вами и другом. Анонимный код приглашения временный и работает, пока у вас открыт доступ. При первом запуске лаунчер скачает Porthole с GitHub (~44 МБ) и проверит SHA-256.';
  box.appendChild(intro);

  const sourceRow = document.createElement('div');
  sourceRow.className = 'network-porthole-actions';
  const source = document.createElement('button');
  source.type = 'button';
  source.className = 'link-btn small';
  source.textContent = 'Открыть Porthole на GitHub';
  source.addEventListener('click', () => openExternal('https://github.com/SeStudio/porthole'));
  sourceRow.appendChild(source);
  const status = portholeState.status;
  if (status && status.installed && status.version) {
    const ver = document.createElement('span');
    ver.className = 'muted small';
    ver.textContent = `Porthole ${status.version} установлен`;
    sourceRow.appendChild(ver);
  }
  box.appendChild(sourceRow);

  if (!portholeState.loaded) {
    const wait = document.createElement('div');
    wait.className = 'notice info small network-porthole-wait';
    wait.textContent = 'Проверка установленного Porthole…';
    box.appendChild(wait);
    refreshPortholeStatus();
  }
  if (portholeState.error) {
    const err = document.createElement('div');
    err.className = 'notice error build-extra-error network-data-error';
    err.textContent = portholeState.error;
    box.appendChild(err);
  }

  const busy = portholeState.busy;
  const host = status && status.host;
  const join = status && status.join;

  const hostSec = document.createElement('div');
  hostSec.className = 'network-porthole-section';
  const hostTitle = document.createElement('div');
  hostTitle.className = 'field-label';
  hostTitle.textContent = 'Пригласить друга';
  hostSec.appendChild(hostTitle);

  if (host) {
    const codeRow = document.createElement('div');
    codeRow.className = 'network-invite-row';
    const code = document.createElement('code');
    code.className = 'network-invite-code';
    code.textContent = host.code;
    codeRow.appendChild(code);
    const copy = document.createElement('button');
    copy.type = 'button';
    copy.className = 'btn small tonal';
    copy.textContent = '📋 Копировать код';
    copy.disabled = !!busy;
    copy.addEventListener('click', () => {
      copyToClipboard(host.code, 'Код приглашения скопирован.');
    });
    codeRow.appendChild(copy);
    const stop = document.createElement('button');
    stop.type = 'button';
    stop.className = 'btn small ghost-danger';
    stop.textContent = busy === 'stop-host' ? 'Закрываю…' : 'Закрыть доступ';
    stop.disabled = !!busy;
    stop.addEventListener('click', () => {
      runPortholeAction('stop-host', () => invoke('porthole_stop_host'), 'Доступ Porthole закрыт.');
    });
    codeRow.appendChild(stop);
    hostSec.appendChild(codeRow);
    const sub = document.createElement('div');
    sub.className = 'muted small';
    sub.textContent = `TCP-порт ${host.port} на вашем компьютере. Друг вводит код ниже в разделе «Сетевая игра» или в Porthole.`;
    hostSec.appendChild(sub);
  } else {
    const row = document.createElement('div');
    row.className = 'network-form network-porthole-form';
    const field = document.createElement('label');
    field.className = 'field network-port-field';
    const label = document.createElement('span');
    label.className = 'field-label';
    label.textContent = 'Порт мира (TCP)';
    field.appendChild(label);
    const input = document.createElement('input');
    input.type = 'number';
    input.className = 'input';
    input.min = '1024';
    input.max = '65535';
    input.placeholder = '25565';
    input.value = portholeState.hostPort || ui.port || '';
    input.disabled = !!busy;
    input.addEventListener('input', () => {
      portholeState.hostPort = input.value;
    });
    field.appendChild(input);
    row.appendChild(field);
    const start = document.createElement('button');
    start.type = 'button';
    start.className = 'btn small primary';
    start.textContent = busy === 'host' ? 'Создаю код…' : '🔗 Создать код приглашения';
    start.disabled = !!busy || !portholeState.loaded;
    start.addEventListener('click', () => {
      const port = Number(portholeState.hostPort || ui.port);
      if (!Number.isInteger(port) || port < 1024 || port > 65535) {
        portholeState.error =
          'Укажите порт от 1024 до 65535 (например, 25565 или порт из лога Minecraft).';
        renderNetworkView();
        return;
      }
      runPortholeAction(
        'host',
        () => invoke('porthole_start_host', { port }),
        `Код приглашения готов (порт ${port}).`
      );
    });
    row.appendChild(start);
    hostSec.appendChild(row);
    const sub = document.createElement('div');
    sub.className = 'muted small';
    sub.textContent =
      'Порт можно взять из строки выше (кнопка «Определить порт»). При первом запуске Porthole скачается автоматически.';
    hostSec.appendChild(sub);
  }
  box.appendChild(hostSec);

  const joinSec = document.createElement('div');
  joinSec.className = 'network-porthole-section';
  const joinTitle = document.createElement('div');
  joinTitle.className = 'field-label';
  joinTitle.textContent = 'Подключиться к другу';
  joinSec.appendChild(joinTitle);

  if (join) {
    const addrRow = document.createElement('div');
    addrRow.className = 'network-invite-row';
    const addr = document.createElement('code');
    addr.className = 'network-invite-code';
    addr.textContent = join.localAddress;
    addrRow.appendChild(addr);
    const copy = document.createElement('button');
    copy.type = 'button';
    copy.className = 'btn small tonal';
    copy.textContent = '📋 Копировать адрес';
    copy.disabled = !!busy;
    copy.addEventListener('click', () => {
      copyToClipboard(join.localAddress, 'Адрес для Minecraft скопирован.');
    });
    addrRow.appendChild(copy);
    const stop = document.createElement('button');
    stop.type = 'button';
    stop.className = 'btn small ghost-danger';
    stop.textContent = busy === 'stop-join' ? 'Отключаюсь…' : 'Отключиться';
    stop.disabled = !!busy;
    stop.addEventListener('click', () => {
      runPortholeAction('stop-join', () => invoke('porthole_stop_join'), 'Подключение Porthole закрыто.');
    });
    addrRow.appendChild(stop);
    joinSec.appendChild(addrRow);
    const sub = document.createElement('div');
    sub.className = 'muted small';
    sub.textContent = `Код ${join.code}. В Minecraft: «Сетевая игра» → «Добавить сервер» → адрес выше.`;
    joinSec.appendChild(sub);
  } else {
    const row = document.createElement('div');
    row.className = 'network-form network-porthole-form';
    const input = document.createElement('input');
    input.type = 'text';
    input.className = 'input network-porthole-code-input';
    input.placeholder = 'Код приглашения друга';
    input.autocomplete = 'off';
    input.value = portholeState.joinCode;
    input.disabled = !!busy;
    input.addEventListener('input', () => {
      portholeState.joinCode = input.value;
    });
    row.appendChild(input);
    const connect = document.createElement('button');
    connect.type = 'button';
    connect.className = 'btn small primary';
    connect.textContent = busy === 'join' ? 'Подключаюсь…' : '🔌 Подключиться';
    connect.disabled = !!busy || !portholeState.loaded;
    connect.addEventListener('click', () => {
      const code = portholeState.joinCode.trim();
      if (code.length < 4 || code.length > 64 || !/^[A-Za-z0-9][A-Za-z0-9-]*$/.test(code)) {
        portholeState.error =
          'Некорректный код приглашения. Скопируйте код у друга целиком.';
        renderNetworkView();
        return;
      }
      runPortholeAction(
        'join',
        () => invoke('porthole_join', { code }),
        'Подключение установлено — адрес для Minecraft готов.'
      );
    });
    row.appendChild(connect);
    joinSec.appendChild(row);
    const sub = document.createElement('div');
    sub.className = 'muted small';
    sub.textContent =
      'Попросите друга создать код в его лаунчере («Сетевая игра» → «Пригласить друга») и вставьте код сюда.';
    joinSec.appendChild(sub);
  }
  box.appendChild(joinSec);

  const note = document.createElement('div');
  note.className = 'muted small network-porthole-source';
  note.textContent =
    'Анонимный режим Porthole не требует Steam-аккаунта. Туннель закрывается автоматически при выходе из игры или лаунчера.';
  box.appendChild(note);
  return box;
}

function networkSelectedProfile() {
  const list = profilesState.profiles || [];
  if (networkViewState.profileId) {
    const found = list.find((p) => p.id === networkViewState.profileId);
    if (found) return found;
  }
  const active = activeProfile();
  networkViewState.profileId = active ? active.id : null;
  return active;
}

function syncNetworkProfileSelect() {
  const select = $('networkProfileSelect');
  if (!select) return;
  const list = profilesState.profiles || [];
  const selected = networkViewState.profileId || (activeProfile() && activeProfile().id) || '';
  select.innerHTML = '';
  if (!list.length) {
    const opt = document.createElement('option');
    opt.value = '';
    opt.textContent = 'Нет сборок';
    select.appendChild(opt);
    select.disabled = true;
    return;
  }
  select.disabled = false;
  for (const p of list) {
    const opt = document.createElement('option');
    opt.value = p.id;
    opt.textContent = `${p.name || 'Сборка'}${
      p.id === profilesState.activeId ? ' (активна)' : ''
    }`;
    select.appendChild(opt);
  }
  select.value = selected;
}

function updateNetworkPortBadge(port) {
  let p = Number(port);
  if (!Number.isInteger(p) || p < 1024 || p > 65535) p = 0;
  const badge = $('networkPortBadge');
  const navBadge = $('navNetworkBadge');
  if (badge) {
    badge.hidden = !p;
    badge.textContent = p ? `Порт ${p}` : '';
  }
  if (navBadge) {
    navBadge.hidden = !p;
    navBadge.textContent = p ? String(p) : '';
  }
}

function networkKnownPort() {
  if (networkViewState.detectedPort) return networkViewState.detectedPort;
  const mapped = (networkViewState.data && networkViewState.data.mappedPorts) || [];
  return mapped.length ? mapped[0].port : 0;
}

async function loadNetworkView(force = false) {
  const profile = networkSelectedProfile();
  if (!profile) {
    networkViewState.loaded = true;
    networkViewState.data = null;
    renderNetworkView();
    return;
  }
  if (networkViewState.loading) return;
  if (!force && networkViewState.loaded && networkViewState.loadedKey === profile.id) {
    renderNetworkView();
    return;
  }
  const seq = ++networkViewState.seq;
  networkViewState.loading = true;
  networkViewState.error = null;
  renderNetworkView();
  try {
    const data = await invoke('network_status');
    if (seq !== networkViewState.seq) return;
    networkViewState.data = data || {};
    networkViewState.loaded = true;
    networkViewState.loadedKey = profile.id;
  } catch (err) {
    if (seq !== networkViewState.seq) return;
    networkViewState.error = errorText(err);
    networkViewState.data = null;
    networkViewState.loaded = true;
    networkViewState.loadedKey = profile.id;
  } finally {
    if (seq === networkViewState.seq) {
      networkViewState.loading = false;
      if (currentView === 'network') renderNetworkView();
    }
  }
}

function buildNetworkViewMappingRow(profile, mapping, ui) {
  const row = document.createElement('div');
  row.className = 'server-item network-mapping';
  const info = document.createElement('div');
  info.className = 'network-mapping-info';
  const address = document.createElement('div');
  address.className = 'network-address';
  address.textContent = mapping.publicAddress || '';
  info.appendChild(address);
  const sub = document.createElement('div');
  sub.className = 'muted small';
  sub.textContent = `TCP-порт ${mapping.port} → ${mapping.internalIp}:${mapping.port}`;
  info.appendChild(sub);
  row.appendChild(info);

  const actions = document.createElement('div');
  actions.className = 'row-actions';
  const copy = document.createElement('button');
  copy.type = 'button';
  copy.className = 'btn small tonal';
  copy.textContent = '📋 Копировать';
  copy.disabled = !mapping.publicAddress || ui.busy;
  copy.addEventListener('click', () => {
    copyToClipboard(mapping.publicAddress, 'Адрес для друга скопирован.');
  });
  actions.appendChild(copy);

  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'btn small ghost-danger';
  close.textContent = 'Закрыть';
  close.title = 'Снять правило проброса порта на роутере';
  close.disabled = ui.busy;
  close.addEventListener('click', async () => {
    if (ui.busy) return;
    ui.busy = true;
    ui.actionError = null;
    renderNetworkView();
    try {
      await invoke('close_lan_port', { port: mapping.port });
      if (networkViewState.data && Array.isArray(networkViewState.data.mappedPorts)) {
        networkViewState.data.mappedPorts = networkViewState.data.mappedPorts.filter(
          (p) => p.port !== mapping.port
        );
      }
      if (ui.opened && ui.opened.port === mapping.port) ui.opened = null;
      if (networkViewState.detectedPort === mapping.port) {
        networkViewState.detectedPort = null;
      }
      updateNetworkPortBadge(networkKnownPort());
      toast(`Доступ к порту ${mapping.port} закрыт.`);
    } catch (err) {
      ui.actionError = errorText(err);
    } finally {
      ui.busy = false;
      renderNetworkView();
    }
  });
  actions.appendChild(close);
  row.appendChild(actions);
  return row;
}

function renderNetworkView() {
  const body = $('networkViewBody');
  if (!body) return;
  syncNetworkProfileSelect();
  const profile = networkSelectedProfile();
  const st = networkViewState;
  const ui = st.ui;
  const frag = document.createDocumentFragment();
  body.innerHTML = '';

  if (!profile) {
    const box = document.createElement('div');
    box.className = 'card network-view-placeholder';
    const p = document.createElement('p');
    p.className = 'muted small';
    p.textContent =
      'Сначала создайте сборку в разделе «Сборки» — здесь появится статус локальной сети, порт и управление доступом.';
    box.appendChild(p);
    frag.appendChild(box);
    body.appendChild(frag);
    updateNetworkPortBadge(networkKnownPort());
    return;
  }

  const data = st.data || {};
  const mapped = Array.isArray(data.mappedPorts) ? data.mappedPorts : [];

  const bar = document.createElement('div');
  bar.className = 'network-view-bar';
  const refresh = document.createElement('button');
  refresh.type = 'button';
  refresh.className = 'btn small tonal';
  refresh.textContent = st.loading || ui.detectBusy ? 'Проверка…' : '🔄 Проверить сеть';
  refresh.disabled = st.loading || ui.busy;
  refresh.addEventListener('click', () => loadNetworkView(true));
  bar.appendChild(refresh);
  if (mapped.length) {
    const closeAll = document.createElement('button');
    closeAll.type = 'button';
    closeAll.className = 'btn small ghost-danger';
    closeAll.textContent = 'Закрыть все порты';
    closeAll.disabled = ui.busy;
    closeAll.addEventListener('click', async () => {
      if (ui.busy) return;
      ui.busy = true;
      ui.actionError = null;
      renderNetworkView();
      try {
        await invoke('close_all_lan_ports');
        if (st.data) st.data.mappedPorts = [];
        ui.opened = null;
        st.detectedPort = null;
        updateNetworkPortBadge(0);
        toast('Все правила проброса портов закрыты.');
      } catch (err) {
        ui.actionError = errorText(err);
      } finally {
        ui.busy = false;
        renderNetworkView();
      }
    });
    bar.appendChild(closeAll);
  }
  frag.appendChild(bar);

  const hint = document.createElement('p');
  hint.className = 'notice info small network-view-hint';
  hint.textContent = `Сборка «${profile.name || 'Сборка'}»: откройте мир в Minecraft (Esc → «Открыть для сети»), затем нажмите «Определить порт» или введите порт из чата вручную. Лаунчер попросит роутер открыть TCP-порт по UPnP — друг подключится по адресу «Сетевая игра → Добавить сервер». Пока игра запущена, лаунчер сам проверяет лог и подставляет порт.`;
  frag.appendChild(hint);

  if (st.error) {
    const errBox = document.createElement('div');
    errBox.className = 'notice error build-extra-error';
    errBox.textContent = st.error;
    frag.appendChild(errBox);
    body.appendChild(frag);
    return;
  }
  if (!st.loaded && st.loading) {
    const ph = document.createElement('div');
    ph.className = 'notice info';
    ph.textContent = 'Проверка сети и UPnP-роутера…';
    frag.appendChild(ph);
    body.appendChild(frag);
    return;
  }

  const status = document.createElement('div');
  status.className = `notice network-status ${data.upnpAvailable ? 'info' : 'warn'}`;
  const statusTitle = document.createElement('div');
  statusTitle.className = 'network-status-title';
  statusTitle.textContent = data.upnpAvailable ? 'UPnP-роутер найден' : 'UPnP-роутер не найден';
  status.appendChild(statusTitle);
  const facts = [
    ['Локальный IP', data.localIp || '—'],
    ['Внешний IP', data.externalIp || '—'],
    ['Шлюз UPnP', data.gateway || '—'],
  ];
  const grid = document.createElement('div');
  grid.className = 'network-facts';
  for (const [label, value] of facts) {
    const item = document.createElement('div');
    item.className = 'network-fact';
    const k = document.createElement('span');
    k.className = 'network-fact-label';
    k.textContent = label;
    const v = document.createElement('span');
    v.className = 'network-fact-value';
    v.textContent = value;
    item.appendChild(k);
    item.appendChild(v);
    grid.appendChild(item);
  }
  status.appendChild(grid);
  frag.appendChild(status);

  if (data.error) {
    const errBox = document.createElement('div');
    errBox.className = 'notice warn build-extra-error network-data-error';
    errBox.textContent = data.error;
    frag.appendChild(errBox);
  }
  if (data.warning) {
    const warnBox = document.createElement('div');
    warnBox.className = 'notice warn build-extra-error network-data-error';
    warnBox.textContent = data.warning;
    frag.appendChild(warnBox);
  }
  if (ui.actionError) {
    const box = document.createElement('div');
    box.className = 'notice error build-extra-error network-action-error';
    box.textContent = ui.actionError;
    frag.appendChild(box);
  }

  if (mapped.length) {
    const list = document.createElement('div');
    list.className = 'server-list network-list';
    for (const mapping of mapped) {
      list.appendChild(buildNetworkViewMappingRow(profile, mapping, ui));
    }
    frag.appendChild(list);
  }

  const form = document.createElement('div');
  form.className = 'network-form';
  const field = document.createElement('label');
  field.className = 'field network-port-field';
  const fieldLabel = document.createElement('span');
  fieldLabel.className = 'field-label';
  fieldLabel.textContent = 'Порт для проброса (TCP)';
  field.appendChild(fieldLabel);
  const input = document.createElement('input');
  input.type = 'number';
  input.className = 'input';
  input.min = '1024';
  input.max = '65535';
  input.placeholder = '25565';
  input.value = ui.port || '';
  input.disabled = ui.busy || ui.detectBusy;
  input.addEventListener('input', () => {
    ui.port = input.value;
  });
  field.appendChild(input);
  form.appendChild(field);

  const detectBtn = document.createElement('button');
  detectBtn.type = 'button';
  detectBtn.className = 'btn small tonal';
  detectBtn.textContent = ui.detectBusy ? 'Поиск в логе…' : '🔎 Определить порт';
  detectBtn.title = 'Найти «Local game hosted on port …» в logs/latest.log этой сборки';
  detectBtn.disabled = ui.busy || ui.detectBusy;
  detectBtn.addEventListener('click', async () => {
    if (ui.detectBusy || ui.busy) return;
    ui.detectBusy = true;
    ui.actionError = null;
    renderNetworkView();
    try {
      const port = await invoke('detect_lan_port', { profileId: profile.id });
      if (port) {
        ui.port = String(port);
        st.detectedPort = Number(port);
        updateNetworkPortBadge(st.detectedPort);
        toast(`Порт из лога Minecraft: ${port}.`);
      } else {
        ui.actionError =
          'В последнем логе Minecraft не найден открытый для сети мир. Откройте мир в игре (Esc → «Открыть для сети») и нажмите «Определить порт» ещё раз.';
      }
    } catch (err) {
      ui.actionError = errorText(err);
    } finally {
      ui.detectBusy = false;
      renderNetworkView();
    }
  });
  form.appendChild(detectBtn);

  const openBtn = document.createElement('button');
  openBtn.type = 'button';
  openBtn.className = 'btn small primary';
  openBtn.textContent = ui.busy ? 'Открываю порт…' : '📡 Открыть доступ';
  openBtn.disabled = ui.busy || ui.detectBusy;
  openBtn.addEventListener('click', async () => {
    if (ui.busy || ui.detectBusy) return;
    const port = Number(ui.port);
    if (!Number.isInteger(port) || port < 1024 || port > 65535) {
      ui.actionError = 'Укажите порт от 1024 до 65535 (например, 25565 или порт из чата Minecraft).';
      renderNetworkView();
      return;
    }
    ui.busy = true;
    ui.actionError = null;
    renderNetworkView();
    try {
      const res = await invoke('open_lan_port', { port });
      ui.opened = res;
      if (!st.data) st.data = {};
      if (!Array.isArray(st.data.mappedPorts)) st.data.mappedPorts = [];
      if (!st.data.mappedPorts.some((p) => p.port === res.port)) {
        st.data.mappedPorts.push({
          port: res.port,
          publicAddress: res.publicAddress,
          internalIp: res.internalIp,
          externalIp: res.externalIp,
        });
      }
      updateNetworkPortBadge(networkKnownPort());
      toast(`Порт ${port} открыт для друзей.`);
    } catch (err) {
      ui.actionError = errorText(err);
    } finally {
      ui.busy = false;
      renderNetworkView();
    }
  });
  form.appendChild(openBtn);
  frag.appendChild(form);

  frag.appendChild(buildPortholeBlock(ui));

  const help = document.createElement('div');
  help.className = 'notice info network-help';
  help.textContent =
    'Друг добавляет сервер: Minecraft → «Сетевая игра» → «Добавить сервер» → адрес из строки выше. Доступ работает, пока мир открыт для сети и правило не закрыто; при выходе из игры лаунчер сам снимает проброс. UPnP — это проброс порта на вашем роутере, а не туннель через сервер: нужен публичный IP и включённый UPnP. Если провайдер прячет вас за NAT, используйте Radmin VPN, ZeroTier или Tailscale.';
  frag.appendChild(help);

  body.appendChild(frag);
  updateNetworkPortBadge(networkKnownPort());
}

let lanPollTimer = null;
let lanPollBusy = false;
let lanPollProfileId = null;

async function lanPollTick() {
  if (lanPollBusy || !lanPollProfileId || !gameRunning) return;
  const pid = lanPollProfileId;
  lanPollBusy = true;
  try {
    const port = await invoke('detect_lan_port', { profileId: pid });
    if (!port || lanPollProfileId !== pid || !gameRunning) return;
    const p = Number(port);
    if (!Number.isInteger(p) || p < 1024 || p > 65535) return;
    if (networkViewState.detectedPort !== p) {
      networkViewState.detectedPort = p;
      networkViewState.ui.port = String(p);
      updateNetworkPortBadge(p);
      if (currentView === 'network') renderNetworkView();
      if (networkViewState.notifiedPort !== p) {
        networkViewState.notifiedPort = p;
        toast(`Minecraft открыл порт для сети: ${p}. Можно нажать «Открыть доступ».`, 'success');
      }
    }
  } catch (_) {
  } finally {
    lanPollBusy = false;
  }
}

function startLanPortPolling(profileId) {
  if (lanPollTimer) clearInterval(lanPollTimer);
  lanPollTimer = null;
  lanPollBusy = false;
  lanPollProfileId = profileId || profilesState.activeId || null;
  if (!lanPollProfileId) return;
  lanPollTick();
  lanPollTimer = setInterval(lanPollTick, 2500);
}

function stopLanPortPolling(clearDetected = true) {
  if (lanPollTimer) clearInterval(lanPollTimer);
  lanPollTimer = null;
  lanPollBusy = false;
  lanPollProfileId = null;
  if (clearDetected) {
    networkViewState.detectedPort = null;
    networkViewState.notifiedPort = null;
    updateNetworkPortBadge(networkKnownPort());
    if (currentView === 'network') renderNetworkView();
  }
}

if ($('networkRefreshBtn')) {
  $('networkRefreshBtn').addEventListener('click', () => loadNetworkView(true));
}
if ($('networkProfileSelect')) {
  $('networkProfileSelect').addEventListener('change', () => {
    networkViewState.profileId = $('networkProfileSelect').value || null;
    networkViewState.loaded = false;
    networkViewState.loadedKey = '';
    networkViewState.data = null;
    networkViewState.error = null;
    renderNetworkView();
    loadNetworkView(true);
  });
}

function worldCard(profile, world) {
  const card = document.createElement('div');
  card.className = 'world-card';

  const head = document.createElement('div');
  head.className = 'world-head';

  const icon = document.createElement('div');
  icon.className = 'world-icon';
  if (world.icon) {
    const img = document.createElement('img');
    img.alt = '';
    img.loading = 'lazy';
    img.src = world.icon;
    img.addEventListener('error', () => {
      img.remove();
      icon.textContent = '🧭';
    });
    icon.appendChild(img);
  } else {
    icon.textContent = '🧭';
  }
  head.appendChild(icon);

  const body = document.createElement('div');
  body.className = 'world-body';
  const name = document.createElement('div');
  name.className = 'world-name';
  name.textContent = world.name || world.folder || 'Мир';
  name.title = name.textContent;
  body.appendChild(name);
  const folder = document.createElement('div');
  folder.className = 'world-folder';
  folder.textContent = `saves/${world.folder}`;
  folder.title = `Папка мира: ${world.folder}`;
  body.appendChild(folder);

  const chips = document.createElement('div');
  chips.className = 'chips world-chips';
  const addChip = (text, cls, title) => {
    const chip = document.createElement('span');
    chip.className = `chip${cls ? ' ' + cls : ''}`;
    chip.textContent = text;
    if (title) chip.title = title;
    chips.appendChild(chip);
  };
  addChip(world.gameMode || 'Неизвестный режим');
  if (world.hardcore) addChip('Хардкор', 'world-chip-hardcore', 'Режим «Хардкор»: одна жизнь');
  if (world.version) addChip(`Minecraft ${world.version}`);
  if (world.hasLevel === false) {
    addChip('level.dat не найден', 'world-chip-warning', 'Файл level.dat отсутствует или повреждён — мир может не открыться в игре.');
  }
  body.appendChild(chips);

  const meta = document.createElement('div');
  meta.className = 'world-meta muted small';
  const last = world.lastPlayedMs
    ? `Последний вход: ${formatDateTime(world.lastPlayedMs)}`
    : 'Ещё не запускался в игре';
  meta.textContent = `${last} · ${formatBytes(Number(world.sizeBytes) || 0)}`;
  body.appendChild(meta);
  head.appendChild(body);
  card.appendChild(head);

  const actions = document.createElement('div');
  actions.className = 'world-actions';
  const open = document.createElement('button');
  open.type = 'button';
  open.className = 'btn small tonal';
  open.textContent = '📂 Открыть папку';
  open.title = `Открыть папку мира «${world.folder}» в проводнике`;
  open.addEventListener('click', () => openGameFolder(profile.id, `saves/${world.folder}`));
  actions.appendChild(open);
  const del = document.createElement('button');
  del.type = 'button';
  del.className = 'btn small ghost-danger';
  del.textContent = 'Удалить';
  del.title = 'Удалить мир вместе со всеми файлами';
  del.addEventListener('click', () => deleteBuildWorld(profile, world));
  actions.appendChild(del);
  card.appendChild(actions);
  return card;
}

function buildWorldsTab(profile, st) {
  const frag = document.createDocumentFragment();
  const bar = document.createElement('div');
  bar.className = 'build-extra-bar';
  const folderBtn = document.createElement('button');
  folderBtn.type = 'button';
  folderBtn.className = 'btn small tonal';
  folderBtn.textContent = '📂 Папка миров (saves)';
  folderBtn.title = 'Открыть папку saves этой сборки в проводнике';
  folderBtn.addEventListener('click', () => openGameFolder(profile.id, 'saves'));
  bar.appendChild(folderBtn);
  bar.appendChild(extraRefreshButton(profile, 'worlds', st.loading));
  frag.appendChild(bar);
  frag.appendChild(
    extraHint(
      'Миры лежат в папке saves этой сборки. Здесь видно название из level.dat, режим, версию, размер и дату последнего входа; папку мира можно открыть в проводнике или удалить.'
    )
  );
  if (st.error) {
    frag.appendChild(extraErrorBox(profile, 'worlds', st.error));
    return frag;
  }
  if (!st.loaded) {
    frag.appendChild(extraPlaceholder('Сканирование миров…'));
    return frag;
  }
  const worlds = Array.isArray(st.data) ? st.data : [];
  if (worlds.length === 0) {
    frag.appendChild(
      extraEmpty(
        'Миров пока нет. Создайте мир в игре — он появится в папке saves и в этом списке.'
      )
    );
    return frag;
  }
  const grid = document.createElement('div');
  grid.className = 'world-grid';
  for (const world of worlds) grid.appendChild(worldCard(profile, world));
  frag.appendChild(grid);
  return frag;
}

function screenshotCard(profile, shot) {
  const card = document.createElement('div');
  card.className = 'shot-card';

  let thumb;
  if (shot.preview) {
    thumb = document.createElement('button');
    thumb.type = 'button';
    thumb.className = 'shot-thumb-btn';
    thumb.title = 'Открыть скриншот';
    const img = document.createElement('img');
    img.className = 'shot-thumb';
    img.alt = shot.name;
    img.loading = 'lazy';
    img.src = shot.preview;
    img.addEventListener('error', () => {
      thumb.classList.add('shot-thumb-broken');
      thumb.disabled = true;
      thumb.textContent = '🖼️ Не удалось показать изображение';
    });
    thumb.appendChild(img);
    thumb.addEventListener('click', () => openScreenshotLightbox(profile, shot));
  } else {
    thumb = document.createElement('div');
    thumb.className = 'shot-thumb-empty';
    thumb.textContent = shot.tooLarge
      ? '🖼️ Файл больше 12 МБ — предпросмотр недоступен'
      : '🖼️ Предпросмотр недоступен';
  }
  card.appendChild(thumb);

  const info = document.createElement('div');
  info.className = 'shot-info';
  const name = document.createElement('div');
  name.className = 'shot-name';
  name.textContent = shot.name;
  name.title = shot.name;
  info.appendChild(name);
  const meta = document.createElement('div');
  meta.className = 'shot-meta muted small';
  meta.textContent = screenshotMetaText(shot);
  info.appendChild(meta);
  card.appendChild(info);

  const actions = document.createElement('div');
  actions.className = 'shot-actions';
  const del = document.createElement('button');
  del.type = 'button';
  del.className = 'btn small ghost-danger';
  del.textContent = 'Удалить';
  del.addEventListener('click', () => deleteBuildScreenshot(profile, shot));
  actions.appendChild(del);
  card.appendChild(actions);
  return card;
}

function buildScreenshotsTab(profile, st) {
  const frag = document.createDocumentFragment();
  const bar = document.createElement('div');
  bar.className = 'build-extra-bar';
  const folderBtn = document.createElement('button');
  folderBtn.type = 'button';
  folderBtn.className = 'btn small tonal';
  folderBtn.textContent = '📂 Папка скриншотов';
  folderBtn.title = 'Открыть папку screenshots этой сборки в проводнике';
  folderBtn.addEventListener('click', () => openGameFolder(profile.id, 'screenshots'));
  bar.appendChild(folderBtn);
  bar.appendChild(extraRefreshButton(profile, 'screenshots', st.loading));
  frag.appendChild(bar);
  frag.appendChild(
    extraHint(
      'Скриншоты из папки screenshots этой сборки (клавиша F2 в игре). Нажмите на миниатюру, чтобы открыть снимок целиком; файлы больше 12 МБ показываются без предпросмотра.'
    )
  );
  if (st.error) {
    frag.appendChild(extraErrorBox(profile, 'screenshots', st.error));
    return frag;
  }
  if (!st.loaded) {
    frag.appendChild(extraPlaceholder('Сканирование скриншотов…'));
    return frag;
  }
  const shots = Array.isArray(st.data) ? st.data : [];
  if (shots.length === 0) {
    frag.appendChild(
      extraEmpty(
        'Скриншотов пока нет. Нажмите F2 в игре, чтобы сделать снимок — он появится в папке screenshots и здесь.'
      )
    );
    return frag;
  }
  const grid = document.createElement('div');
  grid.className = 'shot-grid';
  for (const shot of shots) grid.appendChild(screenshotCard(profile, shot));
  frag.appendChild(grid);
  return frag;
}

function buildCompatTab(profile, st) {
  const frag = document.createDocumentFragment();
  const bar = document.createElement('div');
  bar.className = 'build-extra-bar compat-toolbar';
  bar.appendChild(extraRefreshButton(profile, 'compat', st.loading));
  const hint = extraHint(
    'Проверка читает метаданные модов (Fabric/Quilt/Forge/NeoForge): зависимости, конфликты, версию Minecraft и загрузчик. Дополнительно сверяет стороны клиент/сервер через Modrinth. Отключённые моды не проверяются.'
  );
  if (st.error) {
    frag.appendChild(bar);
    frag.appendChild(hint);
    frag.appendChild(extraErrorBox(profile, 'compat', st.error));
    return frag;
  }
  if (!st.loaded) {
    frag.appendChild(bar);
    frag.appendChild(hint);
    frag.appendChild(extraPlaceholder('Проверка совместимости модов…'));
    return frag;
  }
  const report = st.data;
  if (!report) {
    frag.appendChild(bar);
    frag.appendChild(hint);
    frag.appendChild(extraEmpty('Нет данных проверки.'));
    return frag;
  }
  const summary = document.createElement('div');
  summary.className = 'compat-summary';
  const errors = report.findings.filter((f) => f.severity === 'error').length;
  const warnings = report.findings.filter((f) => f.severity === 'warning').length;
  const infos = report.findings.filter((f) => f.severity === 'info').length;
  const stat = (cls, icon, label, value) => {
    const el = uiEl('div', `compat-stat ${cls}`);
    el.appendChild(uiEl('span', 'compat-stat-icon', icon));
    const body = uiEl('div', 'compat-stat-body');
    body.appendChild(uiEl('strong', '', String(value)));
    body.appendChild(uiEl('span', 'muted small', label));
    el.appendChild(body);
    return el;
  };
  summary.appendChild(stat('errors', '🔴', 'Критичные (вероятен краш)', errors));
  summary.appendChild(stat('warnings', '🟠', 'Предупреждения (нюансы/лаги)', warnings));
  summary.appendChild(stat('infos', '🟡', 'Информация', infos));
  frag.appendChild(bar);
  const count = uiEl('div', 'muted small compat-counts');
  count.textContent = `Модов: активно ${report.activeMods}, отключено ${report.disabledMods} из ${report.totalMods}${report.networkChecked ? ' · Modrinth проверен' : ''}`;
  frag.appendChild(count);
  frag.appendChild(hint);
  frag.appendChild(summary);

  if (!report.findings.length) {
    frag.appendChild(uiEl('div', 'notice ok compat-ok', '✓ Проблем совместимости не найдено — сборка должна запускаться штатно.'));
    return frag;
  }
  const copyBtn = uiEl('button', 'btn small tonal compat-copy', '📋 Скопировать отчёт');
  copyBtn.type = 'button';
  copyBtn.addEventListener('click', async () => {
    const lines = [`Проверка совместимости: ${profile.name || 'сборка'} (${report.loader} ${report.gameVersion})`];
    for (const f of report.findings) {
      const tag = f.severity === 'error' ? '🔴' : f.severity === 'warning' ? '🟠' : '🟡';
      lines.push(`${tag} ${f.title}: ${f.message}${f.mods && f.mods.length ? ' [' + f.mods.join(', ') + ']' : ''}`);
    }
    try {
      await navigator.clipboard.writeText(lines.join('\n'));
      toast('Отчёт скопирован в буфер обмена.');
    } catch (_) {
      toast('Не удалось скопировать отчёт.', 'error');
    }
  });
  frag.appendChild(copyBtn);

  const list = uiEl('div', 'compat-list');
  for (const f of report.findings) {
    const sev = f.severity === 'error' ? 'error' : f.severity === 'warning' ? 'warning' : 'info';
    const card = uiEl('div', `compat-finding ${sev}`);
    const head = uiEl('div', 'compat-finding-head');
    head.appendChild(uiEl('span', 'compat-finding-dot', sev === 'error' ? '🔴' : sev === 'warning' ? '🟠' : '🟡'));
    head.appendChild(uiEl('strong', '', f.title));
    card.appendChild(head);
    card.appendChild(uiEl('p', 'small compat-finding-message', f.message));
    if (f.missingMod) {
      const actionRow = uiEl('div', 'compat-finding-actions');
      const installBtn = uiEl('button', 'btn small primary compat-install-btn', '⬇ Установить');
      installBtn.type = 'button';
      installBtn.title = `Установить «${f.missingMod}» с Modrinth вместе с зависимостями и повторить проверку`;
      installBtn.addEventListener('click', () => installMissingModForCompat(profile, f, installBtn));
      actionRow.appendChild(installBtn);
      card.appendChild(actionRow);
    }
    if (Array.isArray(f.mods) && f.mods.length) {
      const modsWrap = uiEl('div', 'compat-finding-mods');
      for (const raw of f.mods) {
        const m = String(raw);
        const match = m.match(/\[([^\]]+)\]$/);
        const file = match ? match[1] : '';
        const label = match ? m.slice(0, match.index).trim() : m;
        const chip = uiEl('span', 'compat-mod-chip');
        chip.appendChild(uiEl('span', '', label));
        if (file && !file.toLowerCase().endsWith('.disabled')) {
          const off = uiEl('button', 'link-btn compat-disable-btn', 'Отключить');
          off.type = 'button';
          off.title = `Отключить файл ${file}`;
          off.addEventListener('click', async () => {
            try {
              await invoke('set_content_enabled', { profileId: profile.id, kind: 'mod', name: file, enabled: false });
              toast(`Мод ${label} отключён.`);
              runsAfterCompatChange(profile.id);
            } catch (err) {
              toast(`Не удалось отключить мод: ${errorText(err)}`, 'error');
            }
          });
          chip.appendChild(off);
        }
        modsWrap.appendChild(chip);
      }
      card.appendChild(modsWrap);
    }
    list.appendChild(card);
  }
  frag.appendChild(list);
  return frag;
}

async function installMissingModForCompat(profile, finding, btn) {
  if (!profile || !finding || !finding.missingMod) return;
  const modId = finding.missingMod;
  const label = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = 'Установка…';
  }
  try {
    const result = await invoke('install_missing_mod', {
      profileId: profile.id,
      modId,
    });
    const summary = (result && result.summary) || {};
    const installed = Number(summary.installed) || 0;
    const failed = Number(summary.failed) || 0;
    let text = `Установлено модов и зависимостей: ${installed}`;
    if (Number(summary.skipped)) text += `, пропущено: ${Number(summary.skipped)}`;
    if (failed) text += `, с ошибкой: ${failed}`;
    if (installed > 0) toast(`${text}. Проверка совместимости обновлена.`, failed > 0 ? 'error' : 'success');
    else toast(`Не удалось установить «${modId}»${failed ? ` (ошибок: ${failed})` : ''}.`, 'error');
    if (btn) btn.textContent = installed > 0 ? 'Установлено' : label || 'Установить';
    runsAfterCompatChange(profile.id);
  } catch (err) {
    if (btn) {
      btn.disabled = false;
      btn.textContent = label || 'Установить';
    }
    toast(`Не удалось установить мод: ${errorText(err)}`, 'error');
  }
}

function runsAfterCompatChange(profileId) {
  buildsState.extras.delete(`${profileId}::compat`);
  reloadBuildExtra(profileId, 'compat');
}

function buildExtraSection(profile, def) {
  const st = extraTabState(profile.id, def.key);
  if (!st.loaded && !st.loading) loadBuildExtra(profile.id, def.key);
  if (def.key === 'servers') return buildServersTab(profile, st);
  if (def.key === 'network') return buildNetworkTab(profile, st);
  if (def.key === 'worlds') return buildWorldsTab(profile, st);
  if (def.key === 'screenshots') return buildScreenshotsTab(profile, st);
  if (def.key === 'crashes') return buildCrashesTab(profile, st);
  if (def.key === 'backups') return buildBackupsTab(profile, st);
  if (def.key === 'compat') return buildCompatTab(profile, st);
  return buildScreenshotsTab(profile, st);
}

function renderBuildCard(profile) {
  const entry = buildsState.data.get(profile.id);
  const isActive = profile.id === profilesState.activeId;
  const hasLoader = !!(profile.loader && profile.loader !== 'vanilla');

  const card = document.createElement('section');
  card.className = `card build-card${isActive ? ' active' : ''}`;
  card.dataset.profileId = profile.id;

  const head = document.createElement('div');
  head.className = 'build-card-head';

  const info = document.createElement('div');
  info.className = 'build-card-info';

  const titleRow = document.createElement('div');
  titleRow.className = 'build-card-title-row';

  const title = document.createElement('h2');
  title.className = 'build-card-title';
  title.textContent = profile.name || 'Без названия';
  titleRow.appendChild(title);

  const gameChip = document.createElement('span');
  gameChip.className = 'chip';
  gameChip.textContent = hasLoader
    ? `Minecraft ${profile.gameVersion || ''} · ${loaderName(profile.loader)} ${profile.loaderVersion || ''}`.trim()
    : `Minecraft ${profile.gameVersion || profile.versionId || ''}`.trim();
  titleRow.appendChild(gameChip);

  if (isActive) {
    const activeChip = document.createElement('span');
    activeChip.className = 'chip build-chip-active';
    activeChip.textContent = 'активна';
    titleRow.appendChild(activeChip);
  }

  info.appendChild(titleRow);

  const meta = document.createElement('p');
  meta.className = 'build-card-meta muted small';
  const metaParts = [
    `ОЗУ ${profile.minMemoryMb}–${profile.maxMemoryMb} МБ`,
    profile.separateDir
      ? `отдельный инстанс${profile.instanceName ? ' «' + profile.instanceName + '»' : ''}`
      : 'общая папка игры',
  ];
  if (!hasLoader) metaParts.push('без загрузчика — моды не используются');
  meta.textContent = metaParts.join(' • ');
  info.appendChild(meta);

  head.appendChild(info);

  const actions = document.createElement('div');
  actions.className = 'build-card-actions';

  const play = document.createElement('button');
  play.type = 'button';
  play.className = 'btn small primary build-play-btn';
  play.dataset.playProfile = profile.id;
  play.textContent = playBusy ? 'Запуск…' : '▶ Играть';
  play.disabled = !(loggedIn && javaOk) || playBusy;
  play.title = !loggedIn
    ? 'Войдите в аккаунт (клик по профилю слева внизу), чтобы играть'
    : !javaOk
    ? 'Java не найдена — проверьте установку Java'
    : `Сделать сборку «${profile.name}» активной и запустить игру`;
  play.addEventListener('click', async () => {
    if (playBusy) return;
    const ok = await activateProfile(profile.id);
    if (!ok) return;
    // activateProfile → onActiveProfileChanged starts an async Java check and
    // clears javaOk synchronously; wait for that same check/download so launch
    // isn't rejected or duplicated.
    if (javaRefreshPromise) {
      await javaRefreshPromise;
    } else {
      await refreshJavaForProfile(true);
    }
    if (!javaOk || playBusy) return;
    playGame();
  });
  actions.appendChild(play);

  if (!isActive) {
    const choose = document.createElement('button');
    choose.type = 'button';
    choose.className = 'btn small tonal';
    choose.textContent = 'Выбрать';
    choose.title = 'Сделать сборку активной';
    choose.addEventListener('click', () => activateProfile(profile.id));
    actions.appendChild(choose);
  }

  const contentBtn = document.createElement('button');
  contentBtn.type = 'button';
  contentBtn.className = 'btn small';
  contentBtn.textContent = 'Контент';
  contentBtn.title = 'Открыть поиск контента для этой сборки: фильтры по её версии и загрузчику, установка прямо в неё';
  contentBtn.addEventListener('click', async () => {
    const ok = await activateProfile(profile.id);
    if (!ok) return;
    contentState.scopeProfileId = profile.id;
    if (!contentState.kind || contentState.kind === 'installed') contentState.kind = 'mod';
    contentState.query = '';
    if ($('contentSearch')) $('contentSearch').value = '';
    if ($('contentCategory')) $('contentCategory').value = '';
    if ($('contentCategorySearch')) $('contentCategorySearch').value = '';
    if ($('contentVersionSearch')) $('contentVersionSearch').value = '';
    setView('content');
  });
  actions.appendChild(contentBtn);

  const duplicate = document.createElement('button');
  duplicate.type = 'button';
  duplicate.className = 'btn small ghost';
  duplicate.textContent = 'Копия';
  duplicate.title = profile.separateDir
    ? 'Создать копию сборки вместе с папкой инстанса (моды, ресурспаки, миры и настройки)'
    : 'Создать сборку с такими же настройками';
  duplicate.addEventListener('click', () => duplicateBuild(profile));
  actions.appendChild(duplicate);

  const edit = document.createElement('button');
  edit.type = 'button';
  edit.className = 'btn small ghost';
  edit.textContent = 'Изменить';
  edit.addEventListener('click', () => openEditor(profile, profile));
  actions.appendChild(edit);

  const remove = document.createElement('button');
  remove.type = 'button';
  remove.className = 'btn small ghost-danger build-delete-btn';
  remove.textContent = 'Удалить';
  remove.title = `Удалить сборку «${profile.name}»`;
  remove.addEventListener('click', () => deleteBuildProfile(profile));
  actions.appendChild(remove);

  head.appendChild(actions);
  card.appendChild(head);

  if (!entry) {
    const loading = document.createElement('p');
    loading.className = 'muted small';
    loading.textContent = 'Сканирование содержимого сборки…';
    card.appendChild(loading);
    return card;
  }

  if (entry.error) {
    const box = document.createElement('div');
    box.className = 'notice error';
    box.textContent = `Не удалось прочитать содержимое сборки: ${entry.error}`;
    card.appendChild(box);
    return card;
  }

  const data = entry.data || {};
  if (data.instanceDir) {
    const dir = document.createElement('p');
    dir.className = 'build-card-dir';
    dir.textContent = `Папка инстанса: ${data.instanceDir}`;
    card.appendChild(dir);
  }

  if (!hasLoader) {
    const note = document.createElement('div');
    note.className = 'notice info build-card-note';
    note.textContent = 'Сборка без загрузчика: моды не используются, доступны ресурспаки и шейдеры.';
    card.appendChild(note);
  }

  const availableDefs = CONTENT_GROUPS.filter((def) => !def.needsLoader || hasLoader);
  const ui = getBuildUi(profile.id);
  const validTabKeys = [
    ...availableDefs.map((def) => def.key),
    ...BUILD_EXTRA_TABS.map((def) => def.key),
  ];
  if (!validTabKeys.includes(ui.tab)) {
    ui.tab = availableDefs[0].key;
    ui.query = '';
    ui.category = '';
  }

  const tabBar = document.createElement('div');
  tabBar.className = 'build-tabs';
  tabBar.setAttribute('role', 'tablist');
  const appendBuildTab = (key, title, emoji, cls, count, isExtra) => {
    const active = key === ui.tab;
    const tab = document.createElement('button');
    tab.type = 'button';
    tab.className = `tab build-tab${active ? ' active' : ''}`;
    tab.dataset.buildTab = key;
    tab.setAttribute('role', 'tab');
    tab.setAttribute('aria-selected', active ? 'true' : 'false');
    const icon = document.createElement('span');
    icon.className = `tab-icon build-tab-icon tab-icon-${cls}`;
    icon.setAttribute('aria-hidden', 'true');
    icon.textContent = emoji;
    tab.appendChild(icon);
    const label = document.createElement('span');
    label.className = 'tab-label';
    label.textContent = title;
    tab.appendChild(label);
    if (count != null) {
      const countEl = document.createElement('span');
      countEl.className = 'tab-count';
      countEl.textContent = String(count);
      tab.appendChild(countEl);
    }
    tab.addEventListener('click', () => {
      if (ui.tab === key) return;
      ui.tab = key;
      ui.query = '';
      ui.category = '';
      if (isExtra) loadBuildExtra(profile.id, key);
      renderBuildsView();
    });
    tabBar.appendChild(tab);
  };
  for (const def of availableDefs) {
    const rawItems = Array.isArray(data[def.key]) ? data[def.key] : [];
    const items = buildVisibleItems(profile, def.kind, rawItems).items;
    const iconInfo = BUILD_TAB_ICONS[def.key] || { emoji: '📦', cls: 'mods' };
    appendBuildTab(def.key, def.title, iconInfo.emoji, iconInfo.cls, items.length, false);
  }
  for (const def of BUILD_EXTRA_TABS) {
    const st = extraTabState(profile.id, def.key);
    let count = null;
    if (st.loaded) {
      if (def.key === 'compat') {
        count = st.data && Array.isArray(st.data.findings) ? st.data.findings.length : null;
      } else if (Array.isArray(st.data)) {
        count = st.data.length;
      }
    }
    appendBuildTab(def.key, def.title, def.emoji, def.cls, count, true);
  }
  card.appendChild(tabBar);

  card.addEventListener('contextmenu', (e) => {
    if (e.target.closest('input, select, textarea, a')) return;
    e.preventDefault();
    openBuildContextMenu(profile, e.clientX, e.clientY);
  });

  const activeDef = availableDefs.find((def) => def.key === ui.tab) || null;
  const activeExtra = activeDef ? null : BUILD_EXTRA_TABS.find((def) => def.key === ui.tab) || null;
  if (activeDef) {
    const activeItems = Array.isArray(data[activeDef.key]) ? data[activeDef.key] : [];
    card.appendChild(buildContentSection(profile, activeDef, activeItems, ui));
  } else if (activeExtra) {
    card.appendChild(buildExtraSection(profile, activeExtra));
  }

  return card;
}

// ---------------------------------------------------------------------------
// Drag & drop files into build cards (Tauri native drag-drop)
// ---------------------------------------------------------------------------
function clearBuildDragHighlight() {
  document.querySelectorAll('.build-card.drag-over, .build-tile.drag-over').forEach((el) => {
    el.classList.remove('drag-over');
  });
  const zone = $('buildsDropzone');
  if (zone) zone.classList.remove('drag-over');
}

function isBuildDropzoneAt(payload) {
  const pos = payload && payload.position;
  if (!pos) return false;
  const dpr = window.devicePixelRatio || 1;
  const x = Number(pos.x) / dpr;
  const y = Number(pos.y) / dpr;
  if (!Number.isFinite(x) || !Number.isFinite(y)) return false;
  const el = document.elementFromPoint(x, y);
  return !!(el && el.closest && el.closest('#buildsDropzone'));
}

function isModpackPath(path) {
  const lower = String(path || '').toLowerCase();
  return lower.endsWith('.mrpack') || lower.endsWith('.zip');
}

let modpackImportBusy = false;

async function importLocalModpack(path) {
  if (!path) return false;
  if (!isModpackPath(path)) {
    toast('Нужен файл сборки .mrpack (Modrinth) или .zip (CurseForge).', 'error');
    return false;
  }
  if (modpackImportBusy) {
    toast('Импорт сборки уже выполняется, подождите…');
    return false;
  }
  modpackImportBusy = true;
  const zone = $('buildsDropzone');
  if (zone) zone.classList.add('importing');
  const label = zone && zone.querySelector('.builds-dropzone-text strong');
  const oldLabel = label ? label.textContent : '';
  if (label) label.textContent = 'Импорт сборки… скачиваем файлы и распаковываем overrides';
  try {
    const result = await invoke('import_local_modpack', { path });
    await loadProfiles();
    if (currentView === 'builds') await refreshBuildsView();
    const name = result && (result.profileName || 'Без названия');
    const msg =
      result && result.message
        ? result.message
        : `Сборка «${name}» добавлена.`;
    toast(msg);
    return true;
  } catch (err) {
    toast(`Не удалось импортировать сборку: ${errorText(err)}`, 'error');
    return false;
  } finally {
    modpackImportBusy = false;
    if (zone) zone.classList.remove('importing');
    if (label) label.textContent = oldLabel;
  }
}

async function pickAndImportModpack() {
  if (modpackImportBusy) {
    toast('Импорт сборки уже выполняется, подождите…');
    return;
  }
  try {
    const path = await invoke('pick_modpack_file');
    if (path) await importLocalModpack(path);
  } catch (err) {
    toast(`Не удалось открыть выбор файла: ${errorText(err)}`, 'error');
  }
}

function buildProfileIdAt(payload) {
  const pos = payload && payload.position;
  if (!pos) return null;
  const dpr = window.devicePixelRatio || 1;
  let x = Number(pos.x);
  let y = Number(pos.y);
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  x /= dpr;
  y /= dpr;
  const el = document.elementFromPoint(x, y);
  const target = el && el.closest ? el.closest('.build-card, .build-tile') : null;
  return (target && target.dataset.profileId) || null;
}

function highlightBuildCard(profileId) {
  document.querySelectorAll('.build-card.drag-over, .build-tile.drag-over').forEach((el) => {
    if (el.dataset.profileId !== profileId) el.classList.remove('drag-over');
  });
  if (!profileId) return;
  const selector = `.build-card[data-profile-id="${CSS.escape(profileId)}"], .build-tile[data-profile-id="${CSS.escape(profileId)}"]`;
  const target = document.querySelector(selector);
  if (target) target.classList.add('drag-over');
}

async function handleBuildDrop(profileId, paths) {
  const profile = profilesState.profiles.find((p) => p.id === profileId);
  if (!profile) return;
  if (!Array.isArray(paths) || paths.length === 0) return;

  const modpackPaths = paths.filter((p) => String(p).toLowerCase().endsWith('.mrpack'));
  if (modpackPaths.length) {
    for (const path of modpackPaths) await importLocalModpack(path);
    return;
  }

  const ui = getBuildUi(profileId);
  const tabKind = ui.tab === 'shaders' ? 'shader' : ui.tab === 'resourcePacks' ? 'resourcepack' : 'mod';
  const jarPaths = [];
  const otherPaths = [];
  for (const p of paths) {
    const lower = String(p).toLowerCase();
    if (lower.endsWith('.jar')) jarPaths.push(p);
    else otherPaths.push(p);
  }

  const jobs = [];
  if (jarPaths.length) jobs.push({ kind: 'mod', paths: jarPaths });
  if (otherPaths.length) {
    jobs.push({
      kind: tabKind === 'shader' ? 'shader' : 'resourcepack',
      paths: otherPaths,
    });
  }

  try {
    const all = [];
    for (const job of jobs) {
      const res = await invoke('import_local_content', {
        profileId,
        kind: job.kind,
        paths: job.paths,
      });
      if (Array.isArray(res)) all.push(...res);
    }
    await reloadBuildProfile(profileId);
    refreshInstalledIndex(profileId).catch(() => {});

    const added = all.filter((r) => r && r.added);
    const skipped = all.filter((r) => r && r.skipped);
    const errors = all.filter((r) => r && !r.added && !r.skipped);
    if (added.length) {
      const extra = [];
      if (skipped.length) extra.push(`уже было: ${skipped.length}`);
      if (errors.length) extra.push(`ошибок: ${errors.length}`);
      toast(
        `В сборку «${profile.name}» добавлено файлов: ${added.length}${extra.length ? ` (${extra.join(', ')})` : ''}.`,
        errors.length ? 'error' : ''
      );
    } else if (errors.length) {
      toast(errors[0].message || 'Не удалось добавить файл.', 'error');
    } else if (skipped.length) {
      toast(skipped[0].message || 'Файл уже есть в этой сборке.');
    } else {
      toast('Файлы не добавлены.');
    }
  } catch (err) {
    toast(`Не удалось добавить файлы: ${errorText(err)}`, 'error');
  }
}

async function setupBuildDragDrop() {
  const webviewWindow = window.__TAURI__ && window.__TAURI__.webviewWindow;
  if (!webviewWindow || typeof webviewWindow.getCurrentWebviewWindow !== 'function') return;
  const win = webviewWindow.getCurrentWebviewWindow();
  if (!win || typeof win.onDragDropEvent !== 'function') return;
  try {
    await win.onDragDropEvent(async (event) => {
      const payload = event && event.payload ? event.payload : event;
      const type = payload && payload.type;
      if (type === 'enter' || type === 'over') {
        if (currentView !== 'builds' || !$('profileModal').hidden || !$('versionsModal').hidden) {
          clearBuildDragHighlight();
          return;
        }
        const profileId = buildProfileIdAt(payload);
        highlightBuildCard(profileId);
        const zone = $('buildsDropzone');
        if (zone) zone.classList.toggle('drag-over', !profileId);
      } else if (type === 'leave') {
        clearBuildDragHighlight();
      } else if (type === 'drop') {
        const onBuilds = currentView === 'builds';
        const profileId = onBuilds ? buildProfileIdAt(payload) : null;
        const onZone = onBuilds ? isBuildDropzoneAt(payload) : false;
        clearBuildDragHighlight();
        const paths = (payload && payload.paths) || [];
        if (profileId) {
          await handleBuildDrop(profileId, paths);
        } else if (onBuilds && onZone) {
          for (const path of paths) await importLocalModpack(path);
        } else if (onBuilds && paths.length && paths.every((p) => String(p).toLowerCase().endsWith('.mrpack'))) {
          for (const path of paths) await importLocalModpack(path);
        }
      }
    });
  } catch (_) {
    // Native drag & drop is an enhancement; ignore if unavailable.
  }
}

// ---------------------------------------------------------------------------
// Stage 4: crash viewer, backups, statistics, storage sizes & file check
// ---------------------------------------------------------------------------
function uiEl(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

function formatPlayTime(ms) {
  const total = Math.max(0, Math.floor((Number(ms) || 0) / 1000));
  if (!total) return '0 с';
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (hours > 0) return minutes ? `${hours} ч ${minutes} мин` : `${hours} ч`;
  if (minutes > 0) return minutes < 10 && seconds ? `${minutes} мин ${seconds} с` : `${minutes} мин`;
  return `${seconds} с`;
}

function formatPlayTimeTiny(ms) {
  const total = Math.max(0, Math.floor((Number(ms) || 0) / 1000));
  if (!total) return '';
  if (total < 60) return `${total}с`;
  const minutes = Math.floor(total / 60);
  if (minutes < 60) return `${minutes}м`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest ? `${hours}ч ${rest}м` : `${hours}ч`;
}

function formatDayShort(day) {
  const parts = String(day || '').split('-');
  if (parts.length === 3) return `${parts[2]}.${parts[1]}`;
  return String(day || '');
}

function invalidateProfileExtras(profileId, keepKind) {
  if (!profileId) return;
  for (const key of Array.from(buildsState.extras.keys())) {
    if (key.startsWith(`${profileId}::`) && (!keepKind || !key.endsWith(`::${keepKind}`))) {
      buildsState.extras.delete(key);
    }
  }
}

// --- Log / crash text modal -------------------------------------------------

let logModalCopyText = '';

function openLogModal(opts) {
  const modal = $('logModal');
  if (!modal) return;
  const o = opts || {};
  $('logModalTitle').textContent = o.title || 'Лог';
  const meta = $('logModalMeta');
  if (meta) {
    meta.textContent = o.meta || '';
    meta.hidden = !o.meta;
  }
  const advice = $('logModalAdvice');
  if (advice) {
    advice.textContent = o.advice || '';
    advice.hidden = !o.advice;
  }
  const text = $('logModalText');
  if (text) {
    text.textContent = o.text || '';
    text.scrollTop = 0;
  }
  logModalCopyText = o.text || '';
  modal.hidden = false;
  navRegisterModal('logModal', () => openLogModal(opts));
}

function closeLogModal() {
  const modal = $('logModal');
  if (modal) modal.hidden = true;
  navNotifyModalClosed('logModal');
}

async function copyToClipboard(text, okMessage = 'Скопировано в буфер обмена.') {
  if (!text) return;
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(text);
      toast(okMessage, 'success');
      return;
    }
  } catch (_) {}
  try {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    toast(ok ? okMessage : 'Не удалось скопировать текст.', ok ? 'success' : 'error');
  } catch (_) {
    toast('Не удалось скопировать текст.', 'error');
  }
}

async function copyLogText() {
  const text = logModalCopyText || '';
  if (!text) return;
  await copyToClipboard(text, 'Текст скопирован в буфер обмена.');
}

if ($('logModalCloseBtn')) $('logModalCloseBtn').addEventListener('click', closeLogModal);
if ($('logModalOkBtn')) $('logModalOkBtn').addEventListener('click', closeLogModal);
if ($('logModalCopyBtn')) $('logModalCopyBtn').addEventListener('click', copyLogText);
if ($('logModal')) {
  $('logModal').addEventListener('mousedown', (e) => {
    if (e.target === $('logModal')) closeLogModal();
  });
}

// --- Crashes tab ------------------------------------------------------------

function crashSourceLabel(source) {
  if (source === 'crash-report') return 'Отчёт Minecraft';
  if (source === 'jvm') return 'JVM hs_err';
  if (source === 'launcher') return 'Сессия лаунчера';
  return 'Краш';
}

function crashSourceEmoji(source) {
  if (source === 'crash-report') return '💥';
  if (source === 'jvm') return '☕';
  if (source === 'launcher') return '⚠️';
  return '❗';
}

function crashEntryMeta(entry) {
  const parts = [];
  if (entry.modifiedMs) parts.push(formatDateTime(entry.modifiedMs));
  if (entry.source !== 'launcher' && entry.sizeBytes) parts.push(formatBytes(Number(entry.sizeBytes) || 0));
  if (entry.name) parts.push(entry.name);
  return parts.join(' • ');
}

async function openCrashEntry(profile, entry) {
  let text = '';
  let readError = '';
  try {
    text = await invoke('read_crash_text', {
      profileId: profile.id,
      source: entry.source,
      name: entry.name,
    });
  } catch (err) {
    readError = errorText(err);
  }
  if (!text) {
    const lines = [];
    if (entry.title) lines.push(entry.title);
    if (entry.description) lines.push('', entry.description);
    if (entry.exception) lines.push(`Исключение: ${entry.exception}`);
    if (Array.isArray(entry.excerpt) && entry.excerpt.length) {
      lines.push('', ...entry.excerpt);
    }
    if (Array.isArray(entry.logTail) && entry.logTail.length) {
      lines.push('', '── Хвост лога ──', ...entry.logTail);
    }
    if (readError) lines.push('', `Не удалось прочитать файл: ${readError}`);
    text = lines.join('\n').trim() || 'Текст лога недоступен.';
  }
  openLogModal({
    title: entry.title || entry.name || 'Краш',
    meta: `${crashSourceLabel(entry.source)}${crashEntryMeta(entry) ? ' • ' + crashEntryMeta(entry) : ''}`,
    advice: entry.advice || '',
    text,
  });
}

async function deleteCrashEntry(profile, entry) {
  const isSession = entry.source === 'launcher';
  const ok = await uiConfirm(
    isSession
      ? `Удалить запись о неудачном или аварийном запуске «${entry.title || entry.name}»? Она также исчезнет из статистики.`
      : `Удалить файл «${entry.name}» (${crashSourceLabel(entry.source)}) из папки сборки? Это действие нельзя отменить.`,
    {
      title: isSession ? 'Удалить запись о запуске' : 'Удалить краш-репорт',
      confirmLabel: 'Удалить',
      danger: true,
    }
  );
  if (!ok) return;
  try {
    if (isSession) {
      const rawId = String(entry.id || '').split(':')[1];
      const id = Number(rawId);
      if (!Number.isFinite(id) || id <= 0) {
        throw new Error('Некорректный идентификатор сессии запуска.');
      }
      await invoke('remove_launch_session', { id });
      const st = extraTabState(profile.id, 'crashes');
      st.data = (Array.isArray(st.data) ? st.data : []).filter((e) => e.id !== entry.id);
      st.loaded = true;
      st.error = null;
      statsState.loaded = false;
    } else {
      const data = await invoke('delete_crash', {
        profileId: profile.id,
        source: entry.source,
        name: entry.name,
      });
      const st = extraTabState(profile.id, 'crashes');
      st.data = Array.isArray(data) ? data : [];
      st.loaded = true;
      st.error = null;
    }
    toast('Запись удалена.');
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось удалить: ${errorText(err)}`, 'error');
  }
}

async function runCrashDiagnosisAction(profile, entry, action) {
  if (!profile || !entry || !action) return;
  const diagnosis = entry.diagnosis || {};
  const name = action.fileName || '';
  if (action.kind === 'disable' || action.kind === 'delete') {
    if (!name) {
      toast('Не указан файл мода для этого действия.', 'error');
      return;
    }
    const verb = action.kind === 'disable' ? 'Отключить' : 'Удалить';
    const ok = await uiConfirm(
      action.kind === 'disable'
        ? `Отключить мод «${action.modTitle || action.modId || name}»?\n\nОн будет переименован в .disabled и перестанет загружаться.`
        : `Удалить мод «${action.modTitle || action.modId || name}»?\n\nФайл ${name} будет удалён с диска без возможности отмены.`,
      {
        title: `${verb} мод`,
        confirmLabel: verb,
        danger: action.kind === 'delete',
      }
    );
    if (!ok) return;
  }
  try {
    if (action.kind === 'install') {
      const modId = action.modId || diagnosis.missingModId;
      if (!modId) throw new Error('Не указан идентификатор отсутствующего мода.');
      const result = await invoke('install_missing_mod', {
        profileId: profile.id,
        modId,
      });
      const summary = (result && result.summary) || {};
      const installed = Number(summary.installed) || 0;
      const failed = Number(summary.failed) || 0;
      let text = `Установлено модов и зависимостей: ${installed}`;
      if (Number(summary.skipped)) text += `, пропущено: ${Number(summary.skipped)}`;
      if (failed) text += `, с ошибкой: ${failed}`;
      toast(`${text}. Проверка совместимости обновлена.`, failed > 0 && !installed ? 'error' : 'success');
    } else if (action.kind === 'disable') {
      await invoke('set_content_enabled', {
        profileId: profile.id,
        kind: 'mod',
        name,
        enabled: false,
      });
      toast(`Мод «${action.modTitle || name}» отключён.`, 'success');
    } else if (action.kind === 'delete') {
      await invoke('delete_installed_content', {
        profileId: profile.id,
        kind: 'mod',
        name,
      });
      toast(`Мод «${action.modTitle || name}» удалён из сборки.`, 'success');
    } else {
      throw new Error('Неизвестное действие диагностики.');
    }
    // Refresh dependent tabs/caches; the crash report itself stays on disk.
    invalidateProfileExtras(profile.id, 'crashes');
    buildsState.updates.delete(profile.id);
    if (currentView === 'builds') {
      renderBuildsView();
      reloadBuildExtra(profile.id, 'crashes');
    }
  } catch (err) {
    toast(`Не удалось выполнить действие: ${errorText(err)}`, 'error');
  }
}

function crashCard(profile, entry) {
  const card = uiEl('div', `crash-card crash-source-${entry.source || 'other'}`);
  const head = uiEl('div', 'crash-card-head');
  head.appendChild(
    uiEl('span', `chip crash-badge crash-badge-${entry.source || 'other'}`, `${crashSourceEmoji(entry.source)} ${crashSourceLabel(entry.source)}`)
  );
  head.appendChild(uiEl('strong', 'crash-card-title', entry.title || entry.name || 'Краш'));
  card.appendChild(head);

  const metaText = crashEntryMeta(entry);
  if (metaText) card.appendChild(uiEl('div', 'crash-card-meta muted small', metaText));

  if (entry.exception) {
    card.appendChild(uiEl('div', 'crash-exception mono small', entry.exception));
  }
  if (entry.description && entry.description !== entry.title && entry.description !== entry.exception) {
    card.appendChild(uiEl('div', 'crash-description small', entry.description));
  }
  const diagnosis = entry.diagnosis;
  if (diagnosis && diagnosis.summary) {
    const box = uiEl('div', `crash-diagnosis reason-${diagnosis.reasonKind || 'unknown'}`);
    box.appendChild(uiEl('strong', 'crash-diagnosis-summary', `🩺 ${diagnosis.summary}`));
    if (diagnosis.culprit) {
      box.appendChild(uiEl('div', 'crash-diagnosis-culprit small muted', `Виновник или источник: ${diagnosis.culprit}`));
    }
    if (diagnosis.advice) {
      box.appendChild(uiEl('div', 'crash-diagnosis-advice small', `Что делать: ${diagnosis.advice}`));
    }
    const actions = Array.isArray(diagnosis.actions) ? diagnosis.actions : [];
    if (actions.length) {
      const row = uiEl('div', 'crash-diagnosis-actions');
      for (const action of actions) {
        if (!action || !action.kind) continue;
        const btn = uiEl(
          'button',
          `btn small ${action.kind === 'install' ? 'primary' : action.kind === 'delete' ? 'ghost-danger' : 'tonal'}`,
          action.label || (action.kind === 'install' ? 'Установить' : action.kind === 'disable' ? 'Отключить' : 'Удалить')
        );
        btn.type = 'button';
        btn.addEventListener('click', () => runCrashDiagnosisAction(profile, entry, action));
        row.appendChild(btn);
      }
      box.appendChild(row);
    }
    card.appendChild(box);
  }
  // Diagnosis already includes tailored advice; keep the legacy line only for old entries.
  if (entry.advice && !(diagnosis && diagnosis.advice)) {
    const advice = uiEl('div', 'crash-advice small');
    advice.appendChild(uiEl('strong', null, 'Что проверить: '));
    advice.appendChild(document.createTextNode(entry.advice));
    card.appendChild(advice);
  }
  if (Array.isArray(entry.excerpt) && entry.excerpt.length) {
    const excerpt = uiEl('pre', 'crash-excerpt mono small', entry.excerpt.slice(0, 8).join('\n'));
    card.appendChild(excerpt);
  }

  const actions = uiEl('div', 'crash-actions');
  const openBtn = uiEl('button', 'btn small tonal', '📄 Открыть текст');
  openBtn.type = 'button';
  openBtn.title = 'Показать полный текст отчёта или лога';
  openBtn.addEventListener('click', () => openCrashEntry(profile, entry));
  actions.appendChild(openBtn);
  const delBtn = uiEl('button', 'btn small ghost-danger', 'Удалить');
  delBtn.type = 'button';
  delBtn.title = entry.source === 'launcher'
    ? 'Удалить запись о запуске из статистики'
    : 'Удалить файл краш-репорта с диска';
  delBtn.addEventListener('click', () => deleteCrashEntry(profile, entry));
  actions.appendChild(delBtn);
  card.appendChild(actions);
  return card;
}

function buildCrashesTab(profile, st) {
  const frag = document.createDocumentFragment();
  const bar = document.createElement('div');
  bar.className = 'build-extra-bar';
  const folderBtn = document.createElement('button');
  folderBtn.type = 'button';
  folderBtn.className = 'btn small tonal';
  folderBtn.textContent = '📂 Папка crash-reports';
  folderBtn.title = 'Открыть папку crash-reports этой сборки в проводнике';
  folderBtn.addEventListener('click', () => openGameFolder(profile.id, 'crash-reports'));
  bar.appendChild(folderBtn);
  bar.appendChild(extraRefreshButton(profile, 'crashes', st.loading));
  frag.appendChild(bar);
  frag.appendChild(
    extraHint(
      'Краш-репорты Minecraft (crash-reports/*.txt), фатальные логи Java (hs_err_pid*.log) и аварийные или неудачные запуски этой сборки. Лаунчер показывает исключение и совет, что проверить, а полный текст можно открыть и скопировать.'
    )
  );
  if (st.error) {
    frag.appendChild(extraErrorBox(profile, 'crashes', st.error));
    return frag;
  }
  if (!st.loaded) {
    frag.appendChild(extraPlaceholder('Поиск крашей и аварийных запусков…'));
    return frag;
  }
  const entries = Array.isArray(st.data) ? st.data : [];
  if (entries.length === 0) {
    frag.appendChild(
      extraEmpty(
        'Крашей не найдено: в папке сборки нет отчётов и фатальных логов Java, а все запуски прошли без ошибок.'
      )
    );
    return frag;
  }
  const list = uiEl('div', 'crash-list');
  for (const entry of entries) list.appendChild(crashCard(profile, entry));
  frag.appendChild(list);
  return frag;
}

// --- Backups tab ------------------------------------------------------------

let backupScopeChoice = 'light';

function backupScopeLabel(scope) {
  if (scope === 'light') return 'Лёгкий: миры и настройки';
  if (scope === 'full') return 'Полный: + моды, ресурспаки, шейдеры';
  return 'Неизвестный тип';
}

async function openBackupsFolder(profile) {
  try {
    await invoke('open_backups_folder', { profileId: profile.id });
  } catch (err) {
    toast(`Не удалось открыть папку бэкапов: ${errorText(err)}`, 'error');
  }
}

async function createBuildBackup(profile, scope, btn) {
  if (btn) btn.disabled = true;
  try {
    const data = await invoke('create_backup', { profileId: profile.id, scope });
    const st = extraTabState(profile.id, 'backups');
    st.data = Array.isArray(data) ? data : [];
    st.loaded = true;
    st.error = null;
    st.loading = false;
    storageState.loaded = false;
    toast(scope === 'full' ? 'Полный бэкап создан.' : 'Бэкап миров и настроек создан.', 'success');
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось создать бэкап: ${errorText(err)}`, 'error');
    if (btn) btn.disabled = false;
  }
}

async function restoreBuildBackup(profile, backup) {
  const when = formatDateTime(backup.createdMs);
  const ok = await uiConfirm(
    `Восстановить файлы из копии «${backup.name}»${when ? ' от ' + when : ''}? Файлы с теми же именами в папке сборки будут перезаписаны; остальные файлы не тронуты.`,
    { title: 'Восстановить бэкап', confirmLabel: 'Восстановить', danger: true }
  );
  if (!ok) return;
  try {
    const res = await invoke('restore_backup', { profileId: profile.id, name: backup.name });
    storageState.loaded = false;
    invalidateProfileExtras(profile.id, 'backups');
    toast((res && res.message) || 'Файлы восстановлены.', 'success');
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось восстановить бэкап: ${errorText(err)}`, 'error');
  }
}

async function deleteBuildBackup(profile, backup) {
  const ok = await uiConfirm(
    `Удалить резервную копию «${backup.name}» (${formatBytes(Number(backup.sizeBytes) || 0)})? Это действие нельзя отменить.`,
    { title: 'Удалить бэкап', confirmLabel: 'Удалить', danger: true }
  );
  if (!ok) return;
  try {
    const data = await invoke('delete_backup', { profileId: profile.id, name: backup.name });
    const st = extraTabState(profile.id, 'backups');
    st.data = Array.isArray(data) ? data : [];
    st.loaded = true;
    st.error = null;
    storageState.loaded = false;
    toast('Резервная копия удалена.');
    if (currentView === 'builds') renderBuildsView();
  } catch (err) {
    toast(`Не удалось удалить бэкап: ${errorText(err)}`, 'error');
  }
}

function backupMetaText(entry) {
  const parts = [];
  const when = formatDateTime(entry.createdMs);
  if (when) parts.push(when);
  parts.push(formatBytes(Number(entry.sizeBytes) || 0));
  if (entry.files) parts.push(`файлов: ${entry.files}`);
  if (entry.unpackedBytes) parts.push(`распаковано: ${formatBytes(Number(entry.unpackedBytes) || 0)}`);
  const src = [entry.profileName, entry.gameVersion, entry.loader && entry.loader !== 'vanilla' ? loaderName(entry.loader) : '']
    .filter(Boolean)
    .join(' · ');
  if (src) parts.push(src);
  return parts.join(' • ');
}

function backupCard(profile, entry) {
  const card = uiEl('div', `backup-card${entry.manifestOk ? '' : ' backup-card-broken'}`);
  const head = uiEl('div', 'backup-card-head');
  head.appendChild(uiEl('strong', 'backup-card-name mono', entry.name));
  head.appendChild(
    uiEl(
      'span',
      `chip backup-scope-chip${entry.manifestOk ? '' : ' backup-scope-warn'}`,
      entry.manifestOk ? backupScopeLabel(entry.scope) : 'Без манифеста Vibauncher'
    )
  );
  card.appendChild(head);
  card.appendChild(uiEl('div', 'muted small', backupMetaText(entry)));
  if (!entry.manifestOk) {
    card.appendChild(
      uiEl(
        'div',
        'small backup-warning',
        'В архиве нет манифеста Vibauncher — такой файл нельзя восстановить средствами лаунчера (это не бэкап или он создан другой версией).'
      )
    );
  }
  const actions = uiEl('div', 'backup-actions');
  const restoreBtn = uiEl('button', 'btn small tonal', '↩ Восстановить');
  restoreBtn.type = 'button';
  restoreBtn.disabled = !entry.manifestOk;
  restoreBtn.title = entry.manifestOk
    ? 'Вернуть файлы из этого архива в папку сборки'
    : 'Восстановление невозможно: архив без манифеста';
  restoreBtn.addEventListener('click', () => restoreBuildBackup(profile, entry));
  actions.appendChild(restoreBtn);
  const delBtn = uiEl('button', 'btn small ghost-danger', 'Удалить');
  delBtn.type = 'button';
  delBtn.addEventListener('click', () => deleteBuildBackup(profile, entry));
  actions.appendChild(delBtn);
  card.appendChild(actions);
  return card;
}

function buildBackupsTab(profile, st) {
  const frag = document.createDocumentFragment();
  const bar = document.createElement('div');
  bar.className = 'build-extra-bar backup-toolbar';

  const scope = document.createElement('select');
  scope.className = 'input select backup-scope-select';
  scope.title = 'Что включить в резервную копию';
  for (const [value, label] of [
    ['light', 'Лёгкий: миры, конфиги, настройки'],
    ['full', 'Полный: + моды, ресурспаки, шейдеры'],
  ]) {
    const opt = document.createElement('option');
    opt.value = value;
    opt.textContent = label;
    scope.appendChild(opt);
  }
  scope.value = backupScopeChoice;
  scope.addEventListener('change', () => {
    backupScopeChoice = scope.value;
  });
  bar.appendChild(scope);

  const createBtn = uiEl('button', 'btn small primary', '💾 Создать бэкап');
  createBtn.type = 'button';
  createBtn.title = 'Упаковать выбранные файлы сборки в zip-архив в папке данных лаунчера';
  createBtn.addEventListener('click', () => createBuildBackup(profile, scope.value, createBtn));
  bar.appendChild(createBtn);

  const folderBtn = uiEl('button', 'btn small tonal', '📂 Папка бэкапов');
  folderBtn.type = 'button';
  folderBtn.title = 'Открыть папку резервных копий этой сборки в проводнике';
  folderBtn.addEventListener('click', () => openBackupsFolder(profile));
  bar.appendChild(folderBtn);
  bar.appendChild(extraRefreshButton(profile, 'backups', st.loading));
  frag.appendChild(bar);

  // Automatic pre-launch backups (global settings, applied to every build).
  const autoRow = uiEl('div', 'backup-auto-row');
  const autoLabel = document.createElement('label');
  autoLabel.className = 'check-row backup-auto-check';
  const autoCheck = document.createElement('input');
  autoCheck.type = 'checkbox';
  autoCheck.className = 'backup-auto-checkbox';
  autoCheck.checked = !!settingsState.autoBackupBeforeLaunch;
  autoCheck.addEventListener('change', () => persistSettings({ autoBackupBeforeLaunch: autoCheck.checked }));
  const autoText = document.createElement('span');
  autoText.className = 'small';
  autoText.textContent = 'Автобэкап перед каждым запуском игры';
  autoLabel.appendChild(autoCheck);
  autoLabel.appendChild(autoText);
  autoRow.appendChild(autoLabel);

  const autoScope = document.createElement('select');
  autoScope.className = 'input select backup-scope-select auto-backup-scope';
  for (const [value, label] of [['light', 'Лёгкий (миры, конфиги, настройки)'], ['full', 'Полный (+ моды и ресурспаки)']]) {
    const opt = document.createElement('option');
    opt.value = value;
    opt.textContent = label;
    autoScope.appendChild(opt);
  }
  autoScope.value = settingsState.autoBackupScope || 'light';
  autoScope.addEventListener('change', () => persistSettings({ autoBackupScope: autoScope.value }));
  autoRow.appendChild(autoScope);

  const keepLabel = uiEl('label', 'backup-keep-label small', 'Хранить автобэкапов:');
  const keepInput = document.createElement('input');
  keepInput.type = 'number';
  keepInput.className = 'input backup-keep-input';
  keepInput.min = '1';
  keepInput.max = '20';
  keepInput.value = String(settingsState.backupKeep || 5);
  keepInput.addEventListener('change', () => {
    const n = Math.min(20, Math.max(1, parseInt(keepInput.value, 10) || 5));
    keepInput.value = String(n);
    persistSettings({ backupKeep: n });
  });
  keepLabel.appendChild(keepInput);
  autoRow.appendChild(keepLabel);
  frag.appendChild(autoRow);

  frag.appendChild(
    extraHint(
      'Резервные копии — zip-архивы в папке данных лаунчера (data/backups/<сборка>). «Лёгкий» сохраняет миры (saves), конфиги (config), options.txt, servers.dat и настройки шейдеров; «Полный» добавляет моды, ресурспаки и шейдерпаки. Временные файлы, логи и session.lock не попадают в архив. Бэкап привязан к этой сборке и восстанавливается поверх её файлов.'
    )
  );
  if (st.error) {
    frag.appendChild(extraErrorBox(profile, 'backups', st.error));
    return frag;
  }
  if (!st.loaded) {
    frag.appendChild(extraPlaceholder('Поиск резервных копий…'));
    return frag;
  }
  const backups = Array.isArray(st.data) ? st.data : [];
  if (backups.length === 0) {
    frag.appendChild(
      extraEmpty(
        'Резервных копий пока нет. Выберите тип и нажмите «Создать бэкап» — перед экспериментами с модами или мирами это хорошая страховка.'
      )
    );
    return frag;
  }
  const list = uiEl('div', 'backup-list');
  for (const entry of backups) list.appendChild(backupCard(profile, entry));
  frag.appendChild(list);
  return frag;
}

// --- Statistics view --------------------------------------------------------

const statsState = { loading: false, loaded: false, error: null, data: null, seq: 0 };

async function loadStatsView(force = false) {
  if (statsState.loading) return;
  if (statsState.loaded && !force) {
    renderStatsView();
    return;
  }
  const seq = ++statsState.seq;
  statsState.loading = true;
  statsState.error = null;
  if (currentView === 'stats') renderStatsView();
  try {
    const data = await invoke('get_play_stats');
    if (seq !== statsState.seq) return;
    statsState.data = data || null;
    statsState.loaded = true;
  } catch (err) {
    if (seq !== statsState.seq) return;
    statsState.error = errorText(err);
    statsState.loaded = true;
  } finally {
    if (seq === statsState.seq) {
      statsState.loading = false;
      if (currentView === 'stats') renderStatsView();
    }
  }
}

function invalidateStats() {
  statsState.loaded = false;
  statsState.data = null;
  statsState.error = null;
  if (currentView === 'stats') loadStatsView(true);
}

function statsSummaryCard(emoji, label, value, sub) {
  const card = uiEl('div', 'card stats-card');
  card.appendChild(uiEl('span', 'stats-card-icon', emoji));
  card.appendChild(uiEl('span', 'stats-card-label muted small', label));
  card.appendChild(uiEl('strong', 'stats-card-value', value));
  if (sub) card.appendChild(uiEl('span', 'stats-card-sub muted small', sub));
  return card;
}

function buildStatsChart(daily) {
  const card = uiEl('section', 'card stats-chart-card');
  const head = uiEl('div', 'stats-card-head');
  head.appendChild(uiEl('h2', null, 'Игровое время за 14 дней'));
  const periodTotal = daily.reduce((sum, d) => sum + (Number(d.playMs) || 0), 0);
  head.appendChild(uiEl('span', 'muted small', `за период: ${formatPlayTime(periodTotal)}`));
  card.appendChild(head);

  const chart = uiEl('div', 'stats-chart');
  const maxMs = Math.max(1, ...daily.map((d) => Number(d.playMs) || 0));
  const today = new Date().toISOString().slice(0, 10);
  const hasAny = daily.some((d) => (Number(d.playMs) || 0) > 0 || (Number(d.launches) || 0) > 0);
  for (const d of daily) {
    const value = Number(d.playMs) || 0;
    const launches = Number(d.launches) || 0;
    const col = uiEl('div', `stats-bar-col${d.day === today ? ' is-today' : ''}`);
    col.title = `${formatDayShort(d.day)}: ${formatPlayTime(value)}, запусков: ${launches}`;
    col.setAttribute('aria-label', col.title);
    col.appendChild(uiEl('span', 'stats-bar-value', value > 0 ? formatPlayTimeTiny(value) : ''));
    const track = uiEl('div', 'stats-bar-track');
    const fill = uiEl(
      'div',
      `stats-bar-fill${value > 0 ? '' : ' is-empty'}${launches > 0 ? ' has-launch' : ''}`
    );
    fill.style.height = value > 0 ? `${Math.max(4, Math.round((value / maxMs) * 100))}%` : '0%';
    track.appendChild(fill);
    col.appendChild(track);
    col.appendChild(uiEl('span', 'stats-bar-label', formatDayShort(d.day)));
    chart.appendChild(col);
  }
  card.appendChild(chart);
  if (!hasAny) {
    card.appendChild(
      uiEl('p', 'muted small stats-chart-empty', 'Пока нет данных: запустите игру, и здесь появится график по дням.')
    );
  }
  return card;
}

function buildStatsProfiles(byProfile) {
  const card = uiEl('section', 'card stats-profiles-card');
  card.appendChild(uiEl('h2', null, 'По сборкам'));
  if (!byProfile.length) {
    card.appendChild(uiEl('p', 'muted small', 'Пока нет данных по сборкам.'));
    return card;
  }
  const wrap = uiEl('div', 'stats-table-wrap');
  const table = uiEl('table', 'stats-table');
  const thead = document.createElement('thead');
  const hr = document.createElement('tr');
  for (const title of ['Сборка', 'В игре', 'Запусков', 'Аварий', 'Последний запуск']) {
    hr.appendChild(uiEl('th', null, title));
  }
  thead.appendChild(hr);
  table.appendChild(thead);
  const tbody = document.createElement('tbody');
  for (const p of byProfile) {
    const tr = document.createElement('tr');
    const nameTd = document.createElement('td');
    nameTd.appendChild(uiEl('strong', null, p.profileName || 'Без названия'));
    tr.appendChild(nameTd);
    tr.appendChild(uiEl('td', 'mono small', formatPlayTime(p.playMs)));
    tr.appendChild(uiEl('td', 'mono small', String(Number(p.launches) || 0)));
    const crashTd = uiEl('td', 'mono small', String(Number(p.crashes) || 0));
    if (Number(p.crashes) > 0) crashTd.classList.add('stats-crash-cell');
    tr.appendChild(crashTd);
    tr.appendChild(uiEl('td', 'small', formatDateTime(p.lastPlayedMs) || '—'));
    tbody.appendChild(tr);
  }
  table.appendChild(tbody);
  wrap.appendChild(table);
  card.appendChild(wrap);
  return card;
}

function launchRecordText(record) {
  const lines = [];
  lines.push(`Профиль: ${record.profileName || record.profileId || '—'}`);
  const versionBits = [record.gameVersion || '', record.loader && record.loader !== 'vanilla' ? loaderName(record.loader) : '']
    .filter(Boolean)
    .join(' · ');
  if (versionBits) lines.push(`Версия: ${versionBits}`);
  lines.push(`Начало: ${formatDateTime(record.startedMs) || '—'}`);
  if (record.endedMs) lines.push(`Конец: ${formatDateTime(record.endedMs) || '—'}`);
  if (!record.launchFailed) lines.push(`Длительность: ${formatPlayTime(record.durationMs)}`);
  if (record.exitCode != null) lines.push(`Код выхода: ${record.exitCode}`);
  lines.push(
    `Статус: ${
      record.launchFailed ? 'игра не запустилась' : record.crashed ? 'аварийное завершение' : 'обычное завершение'
    }`
  );
  if (record.error) lines.push(`Ошибка: ${record.error}`);
  const tail = Array.isArray(record.logTail) ? record.logTail : [];
  if (tail.length) lines.push('', '── Хвост лога ──', ...tail);
  return lines.join('\n');
}

async function deleteLaunchRecord(record) {
  const when = formatDateTime(record.startedMs);
  const ok = await uiConfirm(
    `Удалить запись о запуске «${record.profileName || 'сборка'}»${when ? ' от ' + when : ''}? Она также исчезнет из вкладки «Краши».`,
    { title: 'Удалить запись', confirmLabel: 'Удалить', danger: true }
  );
  if (!ok) return;
  try {
    const data = await invoke('remove_launch_session', { id: record.id });
    statsState.data = data || null;
    statsState.loaded = true;
    invalidateProfileExtras(record.profileId, null);
    toast('Запись удалена.');
    if (currentView === 'stats') renderStatsView();
  } catch (err) {
    toast(`Не удалось удалить запись: ${errorText(err)}`, 'error');
  }
}

async function clearPlayStats() {
  const ok = await uiConfirm(
    'Очистить всю статистику запусков и игрового времени? Записи о запусках исчезнут из статистики и из вкладки «Краши» (файлы краш-репортов на диске останутся).',
    { title: 'Очистить статистику', confirmLabel: 'Очистить', danger: true }
  );
  if (!ok) return;
  try {
    const data = await invoke('clear_play_stats');
    statsState.data = data || null;
    statsState.loaded = true;
    for (const key of Array.from(buildsState.extras.keys())) {
      if (key.endsWith('::crashes')) buildsState.extras.delete(key);
    }
    toast('Статистика очищена.');
    if (currentView === 'stats') renderStatsView();
  } catch (err) {
    toast(`Не удалось очистить статистику: ${errorText(err)}`, 'error');
  }
}

function launchRecordRow(record) {
  const row = uiEl('div', 'launch-row');
  const bad = !!record.crashed || !!record.launchFailed;
  row.appendChild(
    uiEl('span', `launch-row-icon${bad ? ' bad' : ''}`, record.launchFailed ? '⚠️' : record.crashed ? '💥' : '▶')
  );

  const main = uiEl('div', 'launch-row-main');
  const titleLine = uiEl('div', 'launch-row-title');
  titleLine.appendChild(uiEl('strong', null, record.profileName || 'Без названия'));
  titleLine.appendChild(
    uiEl(
      'span',
      `chip launch-chip${record.launchFailed ? ' launch-chip-fail' : record.crashed ? ' launch-chip-crash' : ''}`,
      record.launchFailed ? 'не запустилась' : record.crashed ? 'аварийно' : 'нормально'
    )
  );
  main.appendChild(titleLine);

  const metaParts = [];
  if (record.gameVersion) metaParts.push(`Minecraft ${record.gameVersion}`);
  if (record.loader && record.loader !== 'vanilla') metaParts.push(loaderName(record.loader));
  const started = formatDateTime(record.startedMs);
  if (started) metaParts.push(started);
  if (record.exitCode != null && record.crashed) metaParts.push(`код ${record.exitCode}`);
  if (!record.launchFailed) metaParts.push(formatPlayTime(record.durationMs));
  main.appendChild(uiEl('div', 'muted small', metaParts.join(' • ')));
  if (record.launchFailed && record.error) {
    main.appendChild(uiEl('div', 'small launch-row-error', record.error));
  }
  row.appendChild(main);

  const actions = uiEl('div', 'launch-row-actions');
  const logBtn = uiEl('button', 'btn small ghost', 'Лог');
  logBtn.type = 'button';
  logBtn.title = 'Показать сохранённый хвост лога этого запуска';
  logBtn.addEventListener('click', () =>
    openLogModal({
      title: record.launchFailed
        ? `Неудачный запуск: ${record.profileName || 'сборка'}`
        : `Запуск: ${record.profileName || 'сборка'}`,
      meta: [started, record.gameVersion ? `Minecraft ${record.gameVersion}` : ''].filter(Boolean).join(' • '),
      advice: record.launchFailed
        ? record.error || ''
        : record.crashed
          ? 'Игра завершилась аварийно — проверьте хвост лога и вкладку «Краши» этой сборки.'
          : '',
      text: launchRecordText(record),
    })
  );
  actions.appendChild(logBtn);
  const delBtn = uiEl('button', 'icon-btn launch-row-del', '🗑');
  delBtn.type = 'button';
  delBtn.title = 'Удалить запись о запуске';
  delBtn.setAttribute('aria-label', 'Удалить запись о запуске');
  delBtn.addEventListener('click', () => deleteLaunchRecord(record));
  actions.appendChild(delBtn);
  row.appendChild(actions);
  return row;
}

function renderStatsView() {
  const root = $('statsContent');
  if (!root) return;
  const refresh = $('statsRefreshBtn');
  if (refresh) refresh.disabled = !!statsState.loading;
  root.innerHTML = '';

  if (statsState.error) {
    const box = uiEl('div', 'notice error', `Не удалось загрузить статистику: ${statsState.error} `);
    const retry = uiEl('button', 'link-btn', 'Повторить');
    retry.type = 'button';
    retry.addEventListener('click', () => loadStatsView(true));
    box.appendChild(retry);
    root.appendChild(box);
    return;
  }
  if (!statsState.data) {
    root.appendChild(uiEl('p', 'muted small stats-loading', 'Загрузка статистики…'));
    return;
  }
  const s = statsState.data;
  const daily = Array.isArray(s.daily) ? s.daily : [];
  const byProfile = Array.isArray(s.byProfile) ? s.byProfile : [];
  const recent = Array.isArray(s.recent) ? s.recent : [];

  const grid = uiEl('div', 'stats-grid');
  grid.appendChild(
    statsSummaryCard(
      '⏱️',
      'Всего в игре',
      formatPlayTime(s.totalPlayMs),
      s.lastPlayedMs ? `Последний запуск: ${formatDateTime(s.lastPlayedMs) || '—'}` : 'Запусков ещё не было'
    )
  );
  grid.appendChild(
    statsSummaryCard(
      '🚀',
      'Запусков',
      String(Number(s.launches) || 0),
      `Неудачных запусков: ${Number(s.failedLaunches) || 0}`
    )
  );
  grid.appendChild(
    statsSummaryCard(
      '💥',
      'Аварийных завершений',
      String(Number(s.crashes) || 0),
      Number(s.crashes) > 0 ? 'Игра закрылась с ошибкой' : 'Ни одного краша'
    )
  );
  grid.appendChild(
    statsSummaryCard('📅', 'Последний запуск', formatDateTime(s.lastPlayedMs) || '—', `Сборок в статистике: ${byProfile.length}`)
  );
  root.appendChild(grid);

  root.appendChild(buildStatsChart(daily));
  root.appendChild(buildStatsProfiles(byProfile));

  const recentCard = uiEl('section', 'card stats-recent-card');
  const recentHead = uiEl('div', 'stats-card-head');
  recentHead.appendChild(uiEl('h2', null, 'Последние запуски'));
  const clearBtn = uiEl('button', 'btn ghost-danger small', 'Очистить статистику');
  clearBtn.type = 'button';
  clearBtn.title = 'Удалить все записи о запусках и игровом времени';
  clearBtn.disabled = !(Number(s.launches) || 0) && !(Number(s.failedLaunches) || 0) && recent.length === 0;
  clearBtn.addEventListener('click', clearPlayStats);
  recentHead.appendChild(clearBtn);
  recentCard.appendChild(recentHead);

  if (recent.length === 0) {
    recentCard.appendChild(
      uiEl('p', 'muted small', 'Запусков пока не было. Запустите игру — здесь появится история с длительностью, кодом выхода и хвостом лога.')
    );
  } else {
    const list = uiEl('div', 'launch-list');
    for (const record of recent) list.appendChild(launchRecordRow(record));
    recentCard.appendChild(list);
  }
  root.appendChild(recentCard);
}

if ($('statsRefreshBtn')) {
  $('statsRefreshBtn').addEventListener('click', () => loadStatsView(true));
}

// --- Storage sizes & game file check (Settings) ----------------------------

const storageState = { loading: false, loaded: false, error: null, data: null, seq: 0, profileId: null };
const filesState = {
  checking: false,
  repairing: false,
  error: null,
  report: null,
  progress: null,
  profileId: null,
};
let filesSeq = 0;

function fileKindLabel(kind) {
  if (kind === 'version') return 'Версия';
  if (kind === 'library') return 'Библиотека';
  if (kind === 'asset-index') return 'Asset-индекс';
  if (kind === 'asset') return 'Ресурс';
  if (kind === 'logging') return 'Лог-конфиг';
  return 'Файл';
}

function fileProblemReasonText(p) {
  const reason = p.reason || '';
  if (reason === 'missing') return 'файл отсутствует';
  if (reason === 'size') {
    const actual = p.size != null ? formatBytes(Number(p.size) || 0) : '?';
    const expected = p.expectedSize != null ? formatBytes(Number(p.expectedSize) || 0) : '?';
    return `размер ${actual} вместо ${expected}`;
  }
  if (reason === 'sha1') return 'не совпадает контрольная сумма SHA-1';
  if (reason === 'corrupt') return 'файл повреждён или не читается';
  return reason || 'неизвестная проблема';
}

function renderFilesProgress() {
  const wrap = $('filesProgressWrap');
  if (!wrap) return;
  const busy = filesState.repairing;
  wrap.hidden = !busy;
  if (!busy) return;
  const p = filesState.progress || { label: 'Подготовка…', progress: 0, total: 0, stage: '' };
  const fill = $('filesProgressFill');
  const label = $('filesProgressLabel');
  if (label) label.textContent = p.label || 'Восстановление файлов…';
  if (!fill) return;
  fill.classList.remove('indeterminate', 'done', 'error');
  if (p.stage === 'done' || p.stage === 'error') {
    fill.classList.add(p.stage === 'error' ? 'error' : 'done');
    fill.style.width = '100%';
  } else if (p.total > 0 && p.progress >= 0) {
    const pct = Math.min(100, Math.max(0, Math.round((p.progress / p.total) * 100)));
    fill.style.width = `${pct}%`;
    if (label) label.textContent = `${p.label || 'Восстановление файлов…'} — ${pct}%`;
  } else {
    fill.classList.add('indeterminate');
    fill.style.width = '100%';
  }
}

function renderFilesCheck() {
  const profile = activeProfile();
  const checkBtn = $('filesCheckBtn');
  const repairBtn = $('filesRepairBtn');
  const summary = $('filesCheckSummary');
  const reportRoot = $('filesReport');
  const hint = $('filesCheckHint');
  const busy = filesState.checking || filesState.repairing;
  if (hint) {
    const version = profile ? profile.versionId || profile.gameVersion || '' : '';
    hint.textContent =
      profile && version
        ? `Локальная сверка файлов версии «${version}» активной сборки «${profile.name || 'Без названия'}» (версия, библиотеки, ресурсы и asset-индекс) с контрольными суммами — без обращения к сети.`
        : 'Локальная сверка файлов версии активной сборки с контрольными суммами — без обращения к сети.';
  }
  if (checkBtn) {
    checkBtn.disabled = busy || !profile;
    checkBtn.textContent = filesState.checking ? 'Проверка…' : 'Проверить файлы';
  }
  if (repairBtn) {
    const hasProblems = !!(filesState.report && !filesState.report.ok);
    repairBtn.hidden = !hasProblems;
    repairBtn.disabled = busy || !profile;
    repairBtn.textContent = filesState.repairing ? 'Исправление…' : 'Исправить';
  }
  renderFilesProgress();
  if (summary) {
    summary.textContent = '';
    summary.className = 'small files-check-summary';
  }
  if (reportRoot) reportRoot.innerHTML = '';
  if (!summary || !reportRoot) return;

  if (!profile) {
    summary.classList.add('muted');
    summary.textContent = 'Создайте сборку, чтобы проверить файлы её версии.';
    return;
  }
  if (filesState.error) {
    summary.classList.add('files-check-bad');
    summary.textContent = `Не удалось выполнить операцию: ${filesState.error}`;
    return;
  }
  if (filesState.checking) {
    summary.classList.add('muted');
    summary.textContent = 'Проверка файлов версии…';
    return;
  }
  if (filesState.repairing) {
    summary.classList.add('muted');
    summary.textContent = 'Восстановление файлов версии…';
    return;
  }
  const report = filesState.report;
  if (!report) {
    summary.classList.add('muted');
    summary.textContent = 'Нажмите «Проверить файлы», чтобы сверить установленные файлы с контрольными суммами.';
    return;
  }
  const problems = Array.isArray(report.problems) ? report.problems : [];
  if (report.ok) {
    summary.classList.add('files-check-ok');
    summary.textContent = `✅ Все файлы на месте: проверено ${Number(report.checkedFiles) || 0} (${formatBytes(
      Number(report.checkedBytes) || 0
    )}).`;
    return;
  }
  const missing = Number(report.missing) || 0;
  const corrupted = Number(report.corrupted) || 0;
  summary.classList.add('files-check-bad');
  let line = `⚠️ Проблем найдено: ${missing + corrupted} — нет файлов: ${missing}, повреждено: ${corrupted}. Проверено файлов: ${Number(
    report.checkedFiles
  ) || 0}. Нажмите «Исправить», чтобы лаунчер заново скачал нужные файлы.`;
  if (report.truncated) line += ` Показаны первые ${problems.length} проблем.`;
  summary.textContent = line;

  const list = uiEl('div', 'files-problem-list');
  for (const p of problems) {
    const row = uiEl('div', 'files-problem');
    row.title = p.path || '';
    row.appendChild(
      uiEl('span', `chip files-problem-kind kind-${p.kind || 'other'}`, fileKindLabel(p.kind))
    );
    const main = uiEl('div', 'files-problem-main');
    main.appendChild(uiEl('code', 'files-problem-name', p.name || '—'));
    main.appendChild(uiEl('span', 'small muted', fileProblemReasonText(p)));
    row.appendChild(main);
    list.appendChild(row);
  }
  reportRoot.appendChild(list);
}

async function checkGameFiles() {
  const profile = activeProfile();
  if (!profile || filesState.checking || filesState.repairing) return;
  const seq = ++filesSeq;
  filesState.checking = true;
  filesState.error = null;
  filesState.report = null;
  filesState.progress = null;
  filesState.profileId = profile.id;
  renderFilesCheck();
  try {
    const report = await invoke('check_game_files', { profileId: profile.id });
    if (seq !== filesSeq) return;
    filesState.report = report || null;
    if (report && report.ok) toast('Все файлы версии на месте.', 'success');
  } catch (err) {
    if (seq !== filesSeq) return;
    filesState.error = errorText(err);
  } finally {
    if (seq === filesSeq) {
      filesState.checking = false;
      renderFilesCheck();
    }
  }
}

async function repairGameFiles() {
  const profile = activeProfile();
  if (!profile || filesState.checking || filesState.repairing) return;
  const seq = ++filesSeq;
  filesState.repairing = true;
  filesState.error = null;
  filesState.progress = { stage: '', label: 'Подготовка к восстановлению…', progress: 0, total: 0 };
  filesState.profileId = profile.id;
  renderFilesCheck();
  try {
    const report = await invoke('repair_game_files', { profileId: profile.id });
    if (seq !== filesSeq) return;
    filesState.report = report || null;
    if (report && report.ok) toast('Файлы игры восстановлены.', 'success');
    else if (report) toast('Восстановление завершено, но часть проблем осталась.', 'error');
  } catch (err) {
    if (seq !== filesSeq) return;
    filesState.error = errorText(err);
  } finally {
    if (seq === filesSeq) {
      filesState.repairing = false;
      filesState.progress = null;
      renderFilesCheck();
    }
  }
  if (seq === filesSeq) {
    loadStorageReport(true);
    loadVersions(false);
  }
}

function storageGroup(title, rootKey, rootDir, total, items) {
  const group = uiEl('div', 'storage-group');
  const head = uiEl('div', 'storage-group-head');
  const titleWrap = uiEl('div', 'storage-group-title');
  titleWrap.appendChild(uiEl('strong', null, title));
  if (rootDir) {
    const pathEl = uiEl('span', 'muted small mono storage-group-path', rootDir);
    pathEl.title = rootDir;
    titleWrap.appendChild(pathEl);
  }
  head.appendChild(titleWrap);
  const openBtn = uiEl('button', 'btn tonal small', '📂 Открыть');
  openBtn.type = 'button';
  openBtn.title = `Открыть папку: ${rootDir || title}`;
  openBtn.addEventListener('click', () => openStorageFolder(rootKey));
  head.appendChild(openBtn);
  group.appendChild(head);

  const list = Array.isArray(items) ? items : [];
  const totalFiles = list.reduce((sum, i) => sum + (Number(i.files) || 0), 0);
  const totalRow = uiEl('div', 'storage-group-total');
  totalRow.appendChild(uiEl('span', 'storage-total-value', formatBytes(Number(total) || 0)));
  totalRow.appendChild(uiEl('span', 'muted small', `файлов: ${totalFiles}`));
  group.appendChild(totalRow);

  const maxBytes = Math.max(1, ...list.map((i) => Number(i.bytes) || 0));
  for (const item of list) {
    const bytes = Number(item.bytes) || 0;
    const isOther = String(item.key || '').endsWith(':other');
    const row = uiEl('button', `storage-row${bytes === 0 ? ' is-empty' : ''}`);
    row.type = 'button';
    row.title = `${item.path || ''}\nНажмите, чтобы открыть папку`;
    const line = uiEl('span', 'storage-row-line');
    line.appendChild(uiEl('span', 'storage-row-label', item.label || item.key || '—'));
    line.appendChild(uiEl('span', 'storage-row-files muted small', `${Number(item.files) || 0} ф.`));
    line.appendChild(uiEl('span', 'storage-row-size mono', formatBytes(bytes)));
    row.appendChild(line);
    const bar = uiEl('span', 'storage-row-bar');
    const fill = uiEl('span', 'storage-row-fill');
    fill.style.width = `${bytes > 0 ? Math.max(3, Math.round((bytes / maxBytes) * 100)) : 0}%`;
    bar.appendChild(fill);
    row.appendChild(bar);
    row.addEventListener('click', () => openStorageFolder(isOther ? rootKey : item.key || rootKey));
    group.appendChild(row);
  }
  return group;
}

async function openStorageFolder(target) {
  const profile = activeProfile();
  if (!profile) return;
  try {
    await invoke('open_storage_folder', { profileId: profile.id, target });
  } catch (err) {
    toast(`Не удалось открыть папку: ${errorText(err)}`, 'error');
  }
}

function renderStorageReport() {
  const root = $('storageReport');
  if (!root) return;
  const summary = $('storageSummary');
  const refreshBtn = $('storageRefreshBtn');
  const profile = activeProfile();
  const pid = profile ? profile.id : null;
  const loading = storageState.loading && storageState.profileId === pid;
  if (refreshBtn) refreshBtn.disabled = loading || !profile;
  root.innerHTML = '';
  if (summary) summary.textContent = loading ? 'Подсчёт размеров…' : '—';

  if (!profile) {
    root.appendChild(
      uiEl('p', 'muted small storage-placeholder', 'Создайте сборку, чтобы увидеть размеры папок игры, сборки и данных лаунчера.')
    );
    return;
  }
  if (loading && !storageState.data) {
    root.appendChild(uiEl('p', 'muted small storage-placeholder', 'Сканирование папок…'));
    return;
  }
  if (storageState.error && !storageState.data) {
    const box = uiEl('div', 'notice error', `Не удалось посчитать размеры: ${storageState.error} `);
    const retry = uiEl('button', 'link-btn', 'Повторить');
    retry.type = 'button';
    retry.addEventListener('click', () => loadStorageReport(true));
    box.appendChild(retry);
    root.appendChild(box);
    return;
  }
  const data = storageState.data;
  if (!data) return;
  if (storageState.error) {
    root.appendChild(uiEl('div', 'notice error storage-error', `Не удалось обновить размеры: ${storageState.error}`));
  }
  const sameDir = !!(data.instanceDir && data.gameDir && data.instanceDir === data.gameDir);
  if (summary) {
    const total =
      (Number(data.gameTotal) || 0) +
      (Number(data.dataTotal) || 0) +
      (sameDir ? 0 : Number(data.instanceTotal) || 0);
    summary.textContent = `Всего: ${formatBytes(total)}${sameDir ? ' (у сборки общая папка с игрой)' : ''}${
      loading ? ' • обновление…' : ''
    }`;
  }
  root.appendChild(storageGroup('Папка игры', 'game', data.gameDir, data.gameTotal, data.gameItems));
  root.appendChild(
    storageGroup(
      sameDir ? 'Папка сборки (общая с игрой)' : 'Папка сборки',
      'instance',
      data.instanceDir,
      data.instanceTotal,
      data.instanceItems
    )
  );
  root.appendChild(storageGroup('Данные лаунчера', 'data', data.dataDir, data.dataTotal, data.dataItems));
}

async function loadStorageReport(force = false) {
  const profile = activeProfile();
  const profileId = profile ? profile.id : null;
  if (storageState.profileId !== profileId) {
    storageState.profileId = profileId;
    storageState.loaded = false;
    storageState.data = null;
    storageState.error = null;
    storageState.seq += 1;
    storageState.loading = false;
  }
  if (!profileId) {
    storageState.loading = false;
    storageState.loaded = true;
    renderStorageReport();
    return;
  }
  if (storageState.loading) return;
  if (storageState.loaded && !force) {
    renderStorageReport();
    return;
  }
  const seq = ++storageState.seq;
  storageState.loading = true;
  storageState.error = null;
  storageState.loaded = false;
  renderStorageReport();
  try {
    const data = await invoke('get_storage_report', { profileId });
    if (seq !== storageState.seq) return;
    storageState.data = data || null;
  } catch (err) {
    if (seq !== storageState.seq) return;
    storageState.error = errorText(err);
    storageState.data = null;
  } finally {
    if (seq === storageState.seq) {
      storageState.loading = false;
      storageState.loaded = true;
      if (currentView === 'settings') renderStorageReport();
    }
  }
}

function refreshStorageCard() {
  const profile = activeProfile();
  const pid = profile ? profile.id : null;
  if (filesState.profileId !== pid) {
    filesSeq += 1;
    filesState.profileId = pid;
    filesState.checking = false;
    filesState.repairing = false;
    filesState.report = null;
    filesState.error = null;
    filesState.progress = null;
  }
  renderFilesCheck();
  loadStorageReport(false);
}

if ($('storageRefreshBtn')) {
  $('storageRefreshBtn').addEventListener('click', () => loadStorageReport(true));
}
if ($('filesCheckBtn')) {
  $('filesCheckBtn').addEventListener('click', checkGameFiles);
}
if ($('filesRepairBtn')) {
  $('filesRepairBtn').addEventListener('click', repairGameFiles);
}
if ($('clearContentCacheBtn')) {
  $('clearContentCacheBtn').addEventListener('click', async () => {
    const ok = await uiConfirm(
      'Очистить кэш метаданных Modrinth? При следующем поиске данные будут загружены заново.',
      { title: 'Очистить кэш контента?', confirmLabel: 'Очистить' }
    );
    if (!ok) return;
    try {
      const freed = await invoke('clear_content_cache');
      buildsState.extras.clear();
      loadStorageReport(true);
      toast(freed > 0 ? `Кэш контента очищен (освобождено ${formatBytes(freed) || '0 Б'}).` : 'Кэш контента уже пуст.');
    } catch (err) {
      toast(`Не удалось очистить кэш: ${errorText(err)}`, 'error');
    }
  });
}

// ---------------------------------------------------------------------------
// Tauri events
// ---------------------------------------------------------------------------
listen('tray:play', () => {
  playGame();
});

listen('files:progress', (event) => {
  if (!filesState.repairing) return;
  const p = event.payload;
  if (!p) return;
  filesState.progress = {
    stage: String(p.stage || ''),
    label: String(p.label || ''),
    progress: Number(p.progress) || 0,
    total: Number(p.total) || 0,
  };
  renderFilesProgress();
});

listen('game:launch-start', () => {
  // Ignore a late/duplicate start event while the game is already running;
  // otherwise it would briefly reset the running state and re-show the bar.
  if (gameRunning) return;
  playBusy = true;
  gameRunning = false;
  runningProfileId = null;
  detailsCache.clear();
  $('status').textContent = 'Подготовка запуска…';
  $('status').className = 'status-line';
  $('progressWrap').hidden = false;
  $('progressFill').className = 'progress-fill indeterminate';
  $('progressFill').style.width = '100%';
  $('progressLabel').textContent = 'Подготовка…';
  updatePlayState();
  renderBuildsView();
});

listen('game:progress', (event) => {
  const payload = event.payload;
  if (!payload) return;
  // Late/foreign progress events (e.g. Java auto-download from the editor, or
  // events arriving after the game has already started) must not resurrect
  // the launch bar.
  if (!playBusy || gameRunning) return;
  if (payload.stage === 'error') {
    hideLaunchProgress();
    $('status').textContent = payload.label || 'Ошибка.';
    $('status').className = 'status-line error';
    playBusy = false;
    gameRunning = false;
    runningProfileId = null;
    updatePlayState();
    renderBuildsView();
    detailsCache.clear();
    loadVersions(false);
    return;
  }
  setProgress(payload);
});

listen('game:notice', (event) => {
  const message = typeof event.payload === 'string' ? event.payload : errorText(event.payload);
  if (message) toast(message, 'error');
});

listen('game:launch-failed', (event) => {
  const msg = String(event.payload || 'неизвестная ошибка');
  const pid = runningProfileId || profilesState.activeId || null;
  playBusy = false;
  gameRunning = false;
  runningProfileId = null;
  stopLanPortPolling();
  hideLaunchProgress();
  $('status').textContent = `Не удалось запустить: ${msg}`;
  $('status').className = 'status-line error';
  updatePlayState();
  renderBuildsView();
  detailsCache.clear();
  loadVersions(false);
  onLaunchOutcome(pid);
});

listen('game:exit', (event) => {
  const payload = event.payload || {};
  const pid = runningProfileId || profilesState.activeId || null;
  const code = typeof payload.code === 'number' ? payload.code : null;
  const signal = payload.signal || null;
  const crashed = code !== 0;
  playBusy = false;
  gameRunning = false;
  runningProfileId = null;
  stopLanPortPolling();
  hideLaunchProgress();
  if (crashed) {
    const detail = code != null ? `код ${code}` : signal ? `сигнал ${signal}` : 'неизвестная причина';
    $('status').textContent = `Игра аварийно завершилась (${detail}). Логи открыты.`;
    $('status').className = 'status-line error';
  } else {
    $('status').textContent = 'Игра закрыта.';
    $('status').className = 'status-line ok';
  }
  for (const key of Array.from(buildsState.extras.keys())) {
    if (key.endsWith('::network')) buildsState.extras.delete(key);
  }
  updatePlayState();
  renderBuildsView();
  detailsCache.clear();
  loadVersions(false);
  onLaunchOutcome(pid);
});

function onLaunchOutcome(profileId) {
  // Crash/failed launches add a launcher entry to the «Краши» tab and always
  // change play statistics, so drop the cached views.
  if (profileId) {
    buildsState.extras.delete(`${profileId}::crashes`);
    buildsState.extras.delete(`${profileId}::network`);
  }
  invalidateStats();
}

listen('java:progress', (event) => {
  const payload = event.payload;
  if (!payload || !payload.label) return;
  const label = payload.label;
  if (autoJavaDownloading || playBusy) {
    $('javaDot').className = 'dot';
    setJavaStatusText(label);
  }
  if (!$('profileModal').hidden) {
    setProfileInfo(label);
  }
});

listen('content:progress', (event) => {
  const payload = event.payload;
  if (!payload) return;
  if (
    wizardState.open &&
    wizardState.busy &&
    wizardState.activeInstall &&
    wizardState.activeInstall.ready
  ) {
    wizardState.readyProgress = payload;
    updateReadyProgressDom();
  }
  setVersionsProgress(payload);
});

listen('content:installed', (event) => {
  const pid = event && event.payload && event.payload.profileId;
  if (pid) {
    invalidateProfileExtras(pid);
    buildsState.updates.delete(pid);
  }
  if (currentView === 'builds') {
    refreshBuildsView();
  }
});

// ---------------------------------------------------------------------------
// Stage 9: hardware auto-optimized build wizard
// ---------------------------------------------------------------------------

const WIZARD_STEPS = ['Цель', 'Железо', 'Параметры', 'Моды', 'Установка'];
const WIZARD_GOALS = [
  {
    key: 'solo',
    emoji: '🌱',
    title: 'Одиночная игра',
    desc: 'Комфортная повседневная сборка: производительность и полезные мелочи.',
  },
  {
    key: 'server',
    emoji: '🌐',
    title: 'Игра на сервере',
    desc: 'Только клиентские моды, которые безопасны для мультиплеера.',
  },
  {
    key: 'build',
    emoji: '🧱',
    title: 'Строительство',
    desc: 'Оптимизация и инструменты для больших проектов и творчества.',
  },
  {
    key: 'adventure',
    emoji: '🧭',
    title: 'Приключения',
    desc: 'Исследование мира, атмосфера и удобные подсказки.',
  },
  {
    key: 'pvp',
    emoji: '⚔️',
    title: 'PvP',
    desc: 'Максимальный FPS и минимум лишнего — только нужные утилиты.',
  },
  {
    key: 'universal',
    emoji: '🧩',
    title: 'Универсальная',
    desc: 'Клиентские моды, безопасные и в одиночной игре, и на серверах, с учётом железа.',
  },
];

const READY_PACK_TOPICS = [
  { label: '⚡ Оптимизация', query: 'optimization' },
  { label: '🧭 Приключения', query: 'adventure' },
  { label: '🏗️ Строительство', query: 'building' },
  { label: '⚙️ Технологии', query: 'technology' },
  { label: '🔮 Магия', query: 'magic' },
  { label: '🌾 Фермерство', query: 'farming' },
  { label: '🗺️ Квесты', query: 'quests' },
  { label: '🏰 Хардкор', query: 'hardcore' },
];

const WIZARD_TIERS = {
  low: {
    title: 'Низкий',
    desc: 'До 8 ГБ ОЗУ — только оптимизаторы.',
    mods: 'Sodium/Embeddium, Lithium, FerriteCore и др.',
  },
  mid: {
    title: 'Средний',
    desc: '8–16 ГБ ОЗУ — оптимизаторы и базовые утилиты.',
    mods: 'Sodium Extra, AppleSkin, Jade, Mod Menu и др.',
  },
  high: {
    title: 'Высокий',
    desc: 'Больше 16 ГБ и дискретная видеокарта — оптимизация, утилиты и графика.',
    mods: 'Всё из среднего + Iris/Oculus и дополнительные визуальные моды (по желанию).',
  },
};

const WIZARD_CATEGORIES = {
  performance: { title: 'Оптимизация', emoji: '⚡', cls: 'mods' },
  utility: { title: 'Удобства', emoji: '🧰', cls: 'packs' },
  visual: { title: 'Графика и шейдеры (необязательно)', emoji: '🌅', cls: 'shaders' },
};

const WIZARD_PURPOSE_LABELS = {
  solo: 'Одиночная',
  server: 'Сервер',
  build: 'Сборка',
  adventure: 'Приключения',
  pvp: 'PvP',
  universal: 'Универсальная',
};

function wizardHardwareArgs(specs) {
  const s = specs || {};
  const args = {};
  if (Number.isFinite(Number(s.totalRamMb))) args.totalRamMb = Number(s.totalRamMb);
  if (Number.isFinite(Number(s.cpuCores))) args.cpuCores = Number(s.cpuCores);
  if (typeof s.gpuDiscrete === 'boolean') args.gpuDiscrete = s.gpuDiscrete;
  return args;
}

let wizardSpecsCache = null;
let wizardState = createWizardState();

function createWizardState() {
  return {
    open: false,
    step: 0,
    goal: 'solo',
    specs: null,
    specsLoading: false,
    specsError: null,
    specsPromise: null,
    tier: 'mid',
    tierTouched: false,
    versionsLoading: false,
    loader: 'fabric',
    gameVersion: '',
    name: '',
    nameTouched: false,
    maxMemory: 4096,
    maxMemoryTouched: false,
    separateDir: true,
    formError: null,
    plan: [],
    planKey: '',
    planLoadingKey: '',
    planSeq: 0,
    planError: null,
    planErrorKey: null,
    selected: new Set(),
    installItems: [],
    progress: new Map(),
    activeInstall: null,
    installStage: '',
    summary: null,
    installError: null,
    javaWarning: '',
    busy: false,
    createdProfileId: null,
    quick: false,
    readyPack: null,
    readyQuery: '',
    readyInput: '',
    readyLoader: '',
    readyVersionFilter: '',
    readyResults: [],
    readyTotal: 0,
    readyLoading: false,
    readyError: null,
    readySeq: 0,
    readyVersionsLoading: false,
    readyPickSeq: 0,
    readyAudit: null,
    readyAuditLoading: false,
    readyAuditError: null,
    readyInstallingMissing: false,
    readyInstallMissingError: null,
    readyProgress: null,
  };
}

function wizEsc(value) {
  return String(value == null ? '' : value).replace(/[&<>"']/g, (ch) => {
    if (ch === '&') return '&amp;';
    if (ch === '<') return '&lt;';
    if (ch === '>') return '&gt;';
    if (ch === '"') return '&quot;';
    return '&#39;';
  });
}

function wizardDefaultName(goal) {
  if (goal === 'server') return 'Сборка для сервера';
  if (goal === 'build') return 'Сборка для строительства';
  if (goal === 'adventure') return 'Сборка для приключений';
  if (goal === 'pvp') return 'PvP сборка';
  if (goal === 'universal') return 'Универсальная сборка';
  return 'Оптимизированная сборка';
}

function wizardRamLabel(mb) {
  const n = Number(mb) || 0;
  if (n >= 1024) {
    const gb = n / 1024;
    return `${Number.isInteger(gb) ? gb : gb.toFixed(1).replace('.', ',')} ГБ`;
  }
  return `${n} МБ`;
}

function wizardTierTitle(tier) {
  return (WIZARD_TIERS[tier] && WIZARD_TIERS[tier].title) || tier;
}

function wizardPlanKey() {
  return `${wizardState.goal}|${wizardState.tier}|${wizardState.loader}`;
}

function uniqueWizardName(base) {
  const clean = String(base || '').trim().slice(0, 60) || 'Оптимизированная сборка';
  const used = new Set(
    (profilesState.profiles || []).map((p) => String(p.name || '').trim().toLowerCase())
  );
  if (!used.has(clean.toLowerCase())) return clean;
  for (let i = 2; i < 100; i += 1) {
    const candidate = `${clean} (${i})`;
    if (!used.has(candidate.toLowerCase())) return candidate;
  }
  return `${clean} (${Date.now() % 1000})`;
}

function wizardApplySpecs(specs) {
  if (!specs) return;
  if (!wizardState.tierTouched && specs.tier) {
    wizardState.tier = specs.tier;
  }
  if (!wizardState.maxMemoryTouched && specs.recommendedRamMb) {
    wizardState.maxMemory = specs.recommendedRamMb;
  }
}

async function wizardLoadSpecs(force = false) {
  if (!force && wizardState.specs) return wizardState.specs;
  if (!force && wizardSpecsCache) {
    wizardState.specs = wizardSpecsCache;
    wizardApplySpecs(wizardSpecsCache);
    if (wizardState.open) renderWizard();
    return wizardSpecsCache;
  }
  if (!force && wizardState.specsPromise) return wizardState.specsPromise;
  wizardState.specsLoading = true;
  wizardState.specsError = null;
  if (wizardState.open) renderWizard();
  const promise = (async () => {
    try {
      const specs = await invoke('get_system_specs');
      wizardSpecsCache = specs;
      wizardState.specs = specs;
      wizardApplySpecs(specs);
      return specs;
    } catch (err) {
      wizardState.specsError = errorText(err);
      throw err;
    } finally {
      wizardState.specsLoading = false;
      wizardState.specsPromise = null;
      if (wizardState.open) renderWizard();
    }
  })();
  wizardState.specsPromise = promise;
  return promise;
}

async function wizardLoadVersions() {
  if ((versionsState.versions || []).length || wizardState.versionsLoading) return;
  wizardState.versionsLoading = true;
  if (wizardState.open) renderWizard();
  try {
    await loadVersions(false);
    const visible = visibleUiVersions();
    if (!wizardState.gameVersion || !visible.some((v) => v.id === wizardState.gameVersion)) {
      const latest = visible.find((v) => v.id === versionsState.latestRelease) || visible[0];
      wizardState.gameVersion = latest ? latest.id : versionsState.latestRelease || '';
    }
  } finally {
    wizardState.versionsLoading = false;
    if (wizardState.open) renderWizard();
  }
}

function openModpackWizard() {
  const modal = $('modpackWizard');
  if (!modal) return;
  wizardState = createWizardState();
  wizardState.open = true;
  wizardState.goal = 'solo';
  wizardState.name = wizardDefaultName('solo');
  const visible = visibleUiVersions();
  const initial = visible.find((v) => v.id === versionsState.latestRelease) || visible[0];
  wizardState.gameVersion = initial ? initial.id : versionsState.latestRelease || '';
  modal.hidden = false;
  navRegisterModal('modpackWizard', () => openModpackWizard());
  renderWizard();
  wizardLoadSpecs().catch(() => {});
  wizardLoadVersions().catch(() => {});
  searchReadyPacks(true);
}

function closeModpackWizard(force = false) {
  if (wizardState.busy && !force) {
    toast('Дождитесь завершения установки сборки.', 'error');
    return;
  }
  const modal = $('modpackWizard');
  if (modal) modal.hidden = true;
  navNotifyModalClosed('modpackWizard');
  wizardState.open = false;
  clearContentProgress();
}

function wizardInvalidatePlan() {
  wizardState.planSeq += 1;
  wizardState.planKey = '';
  wizardState.planLoadingKey = '';
  wizardState.plan = [];
  wizardState.planError = null;
  wizardState.planErrorKey = null;
  wizardState.selected = new Set();
}

function ensureWizardPlan() {
  if (wizardState.step !== 3 || wizardState.busy) return;
  const key = wizardPlanKey();
  if (wizardState.planKey === key || wizardState.planLoadingKey === key) return;
  if (wizardState.planErrorKey === key) return;
  wizardState.planLoadingKey = key;
  wizardState.planError = null;
  wizardState.planErrorKey = null;
  wizardState.plan = [];
  const seq = ++wizardState.planSeq;
  if (wizardState.open && wizardState.step === 3) renderWizard();
  invoke('plan_modpack', {
    goal: wizardState.goal,
    tier: wizardState.tier,
    loader: wizardState.loader,
    ...wizardHardwareArgs(wizardState.specs),
  })
    .then((mods) => {
      if (seq !== wizardState.planSeq) return;
      wizardState.plan = Array.isArray(mods) ? mods : [];
      wizardState.planKey = key;
      wizardState.selected = new Set(
        wizardState.plan.filter((m) => m.recommended).map((m) => m.slug)
      );
      wizardState.planLoadingKey = '';
      if (wizardState.open && wizardState.step === 3) renderWizard();
    })
    .catch((err) => {
      if (seq !== wizardState.planSeq) return;
      wizardState.planLoadingKey = '';
      wizardState.planError = errorText(err);
      wizardState.planErrorKey = key;
      wizardState.planKey = '';
      if (wizardState.open && wizardState.step === 3) renderWizard();
    });
}

function wizardGoalHtml() {
  return `
    <p class="muted small wizard-lead">Для чего собираете сборку? От цели зависит набор модов и то, какие из них безопасны для серверов.</p>
    <div class="wizard-goal-grid">
      ${WIZARD_GOALS.map(
        (g) => `
        <button type="button" class="wizard-goal-card${wizardState.goal === g.key ? ' active' : ''}" data-wizard-goal="${g.key}">
          <span class="wizard-goal-emoji" aria-hidden="true">${g.emoji}</span>
          <strong>${wizEsc(g.title)}</strong>
          <span class="muted small">${wizEsc(g.desc)}</span>
        </button>`
      ).join('')}
    </div>
    <div class="wizard-note">Сборка создаётся автоматически: лаунчер установит загрузчик и скачает выбранные моды с Modrinth. Всё можно будет изменить позже в редакторе сборки.</div>
  `;
}

async function searchReadyPacks(reset = true) {
  if (wizardState.readyLoading && !reset) return;
  const seq = ++wizardState.readySeq;
  wizardState.readyLoading = true;
  wizardState.readyError = null;
  if (reset) {
    wizardState.readyResults = [];
    wizardState.readyTotal = 0;
    wizardState.readyOffset = 0;
  }
  if (wizardState.open && wizardState.step === 0) renderWizard();
  const offset = reset ? 0 : wizardState.readyResults.length;
  try {
    const res = await invoke('search_content', {
      query: {
        kind: 'modpack',
        query: String(wizardState.readyQuery || '').trim() || undefined,
        gameVersion: wizardState.readyVersionFilter || undefined,
        loader: wizardState.readyLoader || undefined,
        offset,
        limit: 6,
      },
    });
    if (seq !== wizardState.readySeq) return;
    const hits = (res && res.projects) || [];
    wizardState.readyResults = reset ? hits : wizardState.readyResults.concat(hits);
    wizardState.readyTotal = Number(res && res.total) || wizardState.readyResults.length;
    wizardState.readyOffset = wizardState.readyResults.length;
  } catch (err) {
    if (seq !== wizardState.readySeq) return;
    wizardState.readyError = errorText(err);
  } finally {
    if (seq === wizardState.readySeq) {
      wizardState.readyLoading = false;
      if (wizardState.open && wizardState.step === 0) renderWizard();
    }
  }
}

function readyPackGameVersion(version) {
  const list = Array.isArray(version && version.gameVersions) ? version.gameVersions : [];
  const visibleIds = visibleUiVersions().map((v) => v.id);
  return visibleIds.find((id) => list.includes(id)) || list[0] || '';
}

async function selectReadyProject(projectId) {
  if (wizardState.busy || wizardState.readyVersionsLoading) return;
  const project = (wizardState.readyResults || []).find((p) => p.id === projectId);
  if (!project) return;
  const seq = ++wizardState.readyPickSeq;
  wizardState.readyVersionsLoading = true;
  wizardState.readyError = null;
  renderWizard();
  try {
    const versions = await invoke('list_content_versions', {
      kind: 'modpack',
      projectId: project.id,
      gameVersion: wizardState.readyVersionFilter || undefined,
      loader: wizardState.readyLoader || undefined,
    });
    if (seq !== wizardState.readyPickSeq) return;
    const all = Array.isArray(versions) ? versions : [];
    const supported = ['fabric', 'forge'];
    const usable = all.filter((v) => {
      const loaders = Array.isArray(v.loaders) ? v.loaders.map((l) => String(l).toLowerCase()) : [];
      return loaders.some((l) => supported.includes(l));
    });
    if (!usable.length) {
      throw new Error(
        all.length
          ? 'У этой сборки нет версии для Fabric или Forge — автоматическая установка пока поддерживает только эти загрузчики.'
          : 'Нет подходящих версий для выбранных фильтров. Снимите фильтр версии или загрузчика.'
      );
    }
    const version = usable.find((v) => String(v.releaseType || '').toLowerCase() === 'release') || usable[0];
    const lowerLoaders = (version.loaders || []).map((l) => String(l).toLowerCase());
    const wantedLoader = String(wizardState.readyLoader || '').toLowerCase();
    const loader =
      (supported.includes(wantedLoader) && lowerLoaders.includes(wantedLoader) && wantedLoader) ||
      supported.find((l) => lowerLoaders.includes(l)) ||
      'fabric';
    const gameVersion =
      (wizardState.readyVersionFilter && (version.gameVersions || []).includes(wizardState.readyVersionFilter)
        ? wizardState.readyVersionFilter
        : '') ||
      readyPackGameVersion(version);
    if (!gameVersion) throw new Error('В выбранной версии сборки не указана версия Minecraft.');

    wizardState.readyPack = { project, version, loader, gameVersion };
    wizardState.goal = 'modrinth';
    wizardState.loader = loader;
    wizardState.gameVersion = gameVersion;
    if (!wizardState.nameTouched) {
      wizardState.name = String(project.title || 'Сборка').trim().slice(0, 60) || 'Сборка';
    }
    if (!wizardState.maxMemoryTouched) {
      wizardState.maxMemory = (wizardState.specs && wizardState.specs.recommendedRamMb) || 4096;
    }
    wizardState.formError = null;
    wizardState.createdProfileId = null;
    wizardState.summary = null;
    wizardState.installError = null;
    wizardState.readyAudit = null;
    wizardState.readyAuditError = null;
    wizardState.readyAuditLoading = false;
    wizardState.readyInstallingMissing = false;
    wizardState.readyInstallMissingError = null;
    wizardState.step = 2;
  } catch (err) {
    if (seq !== wizardState.readyPickSeq) return;
    wizardState.readyError = errorText(err);
  } finally {
    if (seq === wizardState.readyPickSeq) {
      wizardState.readyVersionsLoading = false;
      if (wizardState.open) renderWizard();
    }
  }
}

function wizardReadySectionHtml() {
  const activeQuery = String(wizardState.readyQuery || '').trim();
  const hasInput = String(wizardState.readyInput || '').trim().length > 0;
  const visible = visibleUiVersions();
  const loaders = [
    ['', 'Любой загрузчик'],
    ['fabric', 'Fabric'],
    ['forge', 'Forge'],
    ['neoforge', 'NeoForge'],
    ['quilt', 'Quilt'],
  ];
  const versionsOptions = [
    `<option value="">Любая версия</option>`,
    ...visible.map(
      (v) =>
        `<option value="${wizEsc(v.id)}"${v.id === wizardState.readyVersionFilter ? ' selected' : ''}>${wizEsc(versionTitle(v))}</option>`
    ),
  ].join('');
  let resultsHtml = '';
  if (wizardState.readyError) {
    resultsHtml += `<div class="notice error small ready-pack-error"><strong>Не удалось выбрать сборку.</strong> ${wizEsc(wizardState.readyError)}</div>`;
  }
  if (wizardState.readyLoading && !wizardState.readyResults.length) {
    resultsHtml += `<div class="loading-state">Поиск готовых сборок…</div>`;
  } else if (wizardState.readyResults.length) {
    resultsHtml += `<div class="ready-pack-results">${wizardState.readyResults
      .map((p) => {
        const icon = p.iconUrl
          ? `<img class="ready-pack-icon" src="${wizEsc(p.iconUrl)}" alt="" loading="lazy" />`
          : `<span class="ready-pack-icon ready-pack-icon-fallback" aria-hidden="true">📦</span>`;
        const downloads = Number(p.downloads) || 0;
        const cats = (p.categories || [])
          .filter((c) => !['fabric', 'forge', 'neoforge', 'quilt', 'modpack'].includes(String(c).toLowerCase()))
          .slice(0, 3)
          .map((c) => `<span class="chip">${wizEsc(c)}</span>`)
          .join('');
        return `
          <article class="ready-pack-card">
            ${icon}
            <div class="ready-pack-main">
              <div class="ready-pack-title"><strong>${wizEsc(p.title || p.slug || 'Сборка')}</strong><span class="chip">${wizEsc(String(p.projectType || 'modpack'))}</span></div>
              <p class="muted small ready-pack-desc">${wizEsc(p.description || '')}</p>
              <div class="ready-pack-meta">
                <span class="muted small">⬇ ${downloads.toLocaleString('ru-RU')}</span>
                ${p.author ? `<span class="muted small">· ${wizEsc(p.author)}</span>` : ''}
                ${cats}
              </div>
            </div>
            <button type="button" class="btn tonal small ready-pack-pick" data-ready-pick="${wizEsc(p.id)}"${wizardState.readyVersionsLoading ? ' disabled' : ''}>${wizardState.readyVersionsLoading ? 'Подготовка…' : 'Выбрать'}</button>
          </article>`;
      })
      .join('')}</div>`;
    const total = Number(wizardState.readyTotal) || wizardState.readyResults.length;
    resultsHtml += `<div class="ready-pack-more-row"><span class="muted small">Показано ${wizardState.readyResults.length} из ${total.toLocaleString('ru-RU')}</span>${
      wizardState.readyResults.length < total
        ? `<button type="button" class="btn ghost small" id="readyMoreBtn"${wizardState.readyLoading ? ' disabled' : ''}>${wizardState.readyLoading ? 'Загрузка…' : 'Показать ещё'}</button>`
        : ''
    }</div>`;
  } else if (!wizardState.readyLoading) {
    resultsHtml += `<div class="ready-pack-empty muted small">Готовые сборки не найдены. Попробуйте другую тему, запрос или фильтры.</div>`;
  }
  return `
    <section class="wizard-ready-section">
      <div class="wizard-section-title">
        <strong>📦 Готовые сборки с Modrinth</strong>
        <span class="muted small">Выберите готовую сборку — лаунчер установит её как есть, не меняя файлы и настройки автора.</span>
      </div>
      <div class="ready-pack-topics">
        ${READY_PACK_TOPICS.map(
          (t) =>
            `<button type="button" class="chip ready-pack-topic${!hasInput && activeQuery === t.query ? ' active' : ''}" data-ready-topic="${wizEsc(t.query)}">${wizEsc(t.label)}</button>`
        ).join('')}
      </div>
      <div class="ready-pack-search-row">
        <input class="input" type="search" id="readySearchInput" placeholder="Свой поиск по готовым сборкам Modrinth…" value="${wizEsc(wizardState.readyInput || '')}" autocomplete="off" />
        <button type="button" class="btn tonal small" id="readySearchBtn">🔎 Найти</button>
      </div>
      <div class="ready-pack-filter-row">
        <label class="ready-pack-filter"><span class="muted small">Версия Minecraft</span>
          <select class="input select" id="readyVersionFilter">${versionsOptions}</select>
        </label>
        <label class="ready-pack-filter"><span class="muted small">Загрузчик</span>
          <select class="input select" id="readyLoaderFilter">
            ${loaders
              .map(
                ([value, label]) =>
                  `<option value="${value}"${value === wizardState.readyLoader ? ' selected' : ''}>${label}</option>`
              )
              .join('')}
          </select>
        </label>
      </div>
      ${wizardState.readyVersionsLoading ? `<div class="notice info small">Получаем список версий выбранной сборки…</div>` : ''}
      ${resultsHtml}
      <p class="hint">Установка создаёт отдельный профиль: название и лимит ОЗУ задаёте вы, остальные файлы и конфиги сборки остаются нетронутыми.</p>
    </section>
  `;
}

function wizardReadyParamsHtml() {
  const rp = wizardState.readyPack;
  const p = rp.project || {};
  const v = rp.version || {};
  const s = wizardState.specs;
  const recommended = s ? s.recommendedRamMb : 4096;
  const icon = p.iconUrl
    ? `<img class="ready-pack-icon" src="${wizEsc(p.iconUrl)}" alt="" />`
    : `<span class="ready-pack-icon ready-pack-icon-fallback" aria-hidden="true">📦</span>`;
  return `
    <p class="muted small wizard-lead">Осталось выбрать название новой сборки. Файлы, настройки, ресурспаки, шейдеры и списки серверов автора не изменяются — лаунчер только создаёт отдельный профиль с вашим именем и лимитом ОЗУ.</p>
    <div class="ready-pack-picked">
      ${icon}
      <div class="ready-pack-main">
        <strong>${wizEsc(p.title || 'Готовая сборка')}</strong>
        <span class="muted small">${wizEsc(v.name || v.versionNumber || 'Версия сборки')}${p.author ? ' · ' + wizEsc(p.author) : ''}</span>
        <div class="ready-pack-meta">
          <span class="chip">${wizEsc(loaderName(rp.loader))}</span>
          <span class="chip">Minecraft ${wizEsc(rp.gameVersion)}</span>
        </div>
      </div>
    </div>
    <div class="wizard-form">
      <label class="wizard-field">
        <span>Название сборки</span>
        <input class="input" type="text" id="wizardNameInput" maxlength="60" value="${wizEsc(wizardState.name)}" placeholder="Например, Готовая сборка" autocomplete="off" />
      </label>
      <div class="wizard-field">
        <span>Максимум ОЗУ для игры</span>
        <div class="wizard-ram-row">
          <input class="input" type="number" id="wizardRamInput" min="512" max="32768" step="256" value="${Number.isFinite(Number(wizardState.maxMemory)) ? Number(wizardState.maxMemory) : 4096}" />
          <span class="muted small">МБ</span>
          <button type="button" class="btn tonal small" id="wizardRecRamBtn">Рекомендуется: ${Number(recommended) || 4096} МБ</button>
        </div>
        <small class="muted">${s ? `Всего ОЗУ: ${wizEsc(wizardRamLabel(s.totalRamMb))}. Рекомендация: ${Number(recommended) || 4096} МБ.` : 'Рекомендация появится после определения характеристик.'}</small>
      </div>
      <p class="hint error" id="wizardFormError"${wizardState.formError ? '' : ' hidden'}>${wizEsc(wizardState.formError || '')}</p>
    </div>
  `;
}

function wizardHardwareHtml() {
  const s = wizardState.specs;
  if (!s) {
    if (wizardState.specsError) {
      return `
        <div class="notice error wizard-error-box">
          <strong>Не удалось определить характеристики компьютера.</strong>
          <p class="small">${wizEsc(wizardState.specsError)}</p>
          <button type="button" class="btn tonal small" id="wizardSpecsRetryBtn">Повторить</button>
        </div>`;
    }
    return `<div class="wizard-loading"><span class="wizard-spinner" aria-hidden="true"></span><strong>Определяем характеристики компьютера…</strong><span class="muted small">Смотрим объём ОЗУ, процессор и видеокарту.</span></div>`;
  }
  const tier = wizardState.tier;
  const gpuKnown = s.gpuName && s.gpuName !== 'Не определена';
  const gpuExtra = [s.gpuVendor, gpuKnown ? (s.gpuDiscrete ? 'дискретная' : 'встроенная') : '']
    .filter(Boolean)
    .join(' · ');
  return `
    <p class="muted small wizard-lead">Характеристики определены автоматически. Уровень сборки можно изменить вручную — например, если хотите более лёгкий вариант.</p>
    <div class="wizard-specs-grid">
      <div class="wizard-spec-card">
        <span class="wizard-spec-icon" aria-hidden="true">🧠</span>
        <div><span class="muted small">Оперативная память</span><strong>${wizEsc(wizardRamLabel(s.totalRamMb))}</strong></div>
      </div>
      <div class="wizard-spec-card">
        <span class="wizard-spec-icon" aria-hidden="true">⚙️</span>
        <div><span class="muted small">Процессор</span><strong>${wizEsc(s.cpuCores)} ядер</strong><small class="muted wizard-spec-sub">${wizEsc(s.cpuModel || '')}</small></div>
      </div>
      <div class="wizard-spec-card">
        <span class="wizard-spec-icon" aria-hidden="true">🎮</span>
        <div><span class="muted small">Видеокарта</span><strong>${wizEsc(gpuKnown ? s.gpuName : 'Не определена')}</strong><small class="muted wizard-spec-sub">${wizEsc(gpuExtra)}</small></div>
      </div>
    </div>
    <div class="wizard-tier-section">
      <div class="wizard-section-title"><strong>Уровень сборки</strong><span class="muted small">Автоматически: ${wizEsc(wizardTierTitle(s.tier))}${s.tier === tier ? ' · выбран' : ''}</span></div>
      <div class="wizard-tier-grid">
        ${['low', 'mid', 'high']
          .map((key) => {
            const info = WIZARD_TIERS[key];
            return `
              <button type="button" class="wizard-tier-card${tier === key ? ' active' : ''}" data-wizard-tier="${key}">
                <span class="wizard-tier-head"><strong>${wizEsc(info.title)}</strong>${s.tier === key ? '<span class="chip wizard-badge recommended">рекомендуется</span>' : ''}</span>
                <span class="muted small">${wizEsc(info.desc)}</span>
                <span class="wizard-tier-mods">${wizEsc(info.mods)}</span>
              </button>`;
          })
          .join('')}
      </div>
    </div>
    <p class="hint">Максимум ОЗУ для сборки: ${wizEsc(s.recommendedRamMb)} МБ. Его можно изменить на следующем шаге.</p>
  `;
}

function wizardParamsHtml() {
  const visible = visibleUiVersions();
  const version = wizardState.gameVersion;
  const versionOptions = visible.length
    ? visible
        .map(
          (v) =>
            `<option value="${wizEsc(v.id)}"${v.id === version ? ' selected' : ''}>${wizEsc(versionTitle(v))}</option>`
        )
        .join('')
    : `<option value="">${wizardState.versionsLoading ? 'Загрузка версий…' : 'Нет доступных версий'}</option>`;
  const loaders = [
    ['fabric', 'Fabric (рекомендуется)'],
    ['quilt', 'Quilt'],
    ['forge', 'Forge'],
    ['neoforge', 'NeoForge'],
  ];
  const s = wizardState.specs;
  const recommended = s ? s.recommendedRamMb : 4096;
  return `
    <p class="muted small wizard-lead">Имя сборки, версия игры и загрузчик. Для сборки будет создан отдельный инстанс, чтобы её файлы не смешивались с другими.</p>
    <div class="wizard-form">
      <label class="wizard-field">
        <span>Название сборки</span>
        <input class="input" type="text" id="wizardNameInput" maxlength="60" value="${wizEsc(wizardState.name)}" placeholder="Например, Уютная сборка" autocomplete="off" />
      </label>
      <div class="wizard-form-row">
        <label class="wizard-field">
          <span>Версия Minecraft</span>
          <select class="input select" id="wizardVersionSelect"${visible.length ? '' : ' disabled'}>${versionOptions}</select>
        </label>
        <label class="wizard-field">
          <span>Загрузчик</span>
          <select class="input select" id="wizardLoaderSelect">
            ${loaders
              .map(
                ([value, label]) =>
                  `<option value="${value}"${value === wizardState.loader ? ' selected' : ''}>${label}</option>`
              )
              .join('')}
          </select>
        </label>
      </div>
      <div class="wizard-field">
        <span>Максимум ОЗУ для игры</span>
        <div class="wizard-ram-row">
          <input class="input" type="number" id="wizardRamInput" min="512" max="32768" step="256" value="${Number.isFinite(Number(wizardState.maxMemory)) ? Number(wizardState.maxMemory) : 4096}" />
          <span class="muted small">МБ</span>
          <button type="button" class="btn tonal small" id="wizardRecRamBtn">Рекомендуется: ${Number(recommended) || 4096} МБ</button>
        </div>
        <small class="muted">${s ? `Всего ОЗУ: ${wizEsc(wizardRamLabel(s.totalRamMb))}. Половина уходит игре, но не больше 8 ГБ.` : 'Рекомендация появится после определения характеристик.'}</small>
      </div>
      <label class="check-row wizard-separate-row">
        <input type="checkbox" id="wizardSeparateDir"${wizardState.separateDir ? ' checked' : ''} />
        <span class="small"><strong>Отдельный инстанс</strong><br /><span class="muted">Моды, миры и настройки сборки хранятся отдельно от остальных сборок.</span></span>
      </label>
      <p class="hint error" id="wizardFormError"${wizardState.formError ? '' : ' hidden'}>${wizEsc(wizardState.formError || '')}</p>
    </div>
  `;
}

function wizardModRowHtml(m) {
  const checked = wizardState.selected.has(m.slug);
  const badges = [];
  if (m.recommended) badges.push('<span class="chip wizard-badge recommended">рекомендуется</span>');
  if (m.clientOnly) badges.push('<span class="chip wizard-badge">клиентский</span>');
  const purposes = Array.isArray(m.purposes) ? m.purposes : [];
  const purposeBadges = purposes
    .filter((p) => WIZARD_PURPOSE_LABELS[p])
    .map((p) => `<span class="chip wizard-badge wizard-purpose-badge">${wizEsc(WIZARD_PURPOSE_LABELS[p])}</span>`)
    .join('');
  const reason = m.reason ? `<p class="wizard-mod-reason small">💡 ${wizEsc(m.reason)}</p>` : '';
  return `
    <label class="wizard-mod-row${checked ? ' selected' : ''}">
      <input type="checkbox" data-wizard-mod="${wizEsc(m.slug)}"${checked ? ' checked' : ''} />
      <div class="wizard-mod-main">
        <div class="wizard-mod-title"><strong>${wizEsc(m.title)}</strong>${badges.join('')}${purposeBadges}</div>
        <p class="muted small">${wizEsc(m.description)}</p>
        ${reason}
      </div>
    </label>`;
}

function wizardModsHtml() {
  const key = wizardPlanKey();
  if (wizardState.planErrorKey === key && wizardState.planError) {
    return `
      <div class="notice error wizard-error-box">
        <strong>Не удалось подобрать моды.</strong>
        <p class="small">${wizEsc(wizardState.planError)}</p>
        <button type="button" class="btn tonal small" id="wizardPlanRetryBtn">Повторить</button>
      </div>`;
  }
  if (wizardState.planKey !== key || wizardState.planLoadingKey === key) {
    return `<div class="wizard-loading"><span class="wizard-spinner" aria-hidden="true"></span><strong>Подбираем моды под цель и железо…</strong><span class="muted small">${wizEsc(wizardState.goal)} · ${wizEsc(wizardTierTitle(wizardState.tier))} · ${wizEsc(loaderName(wizardState.loader))}</span></div>`;
  }
  const plan = wizardState.plan || [];
  if (!plan.length) {
    return `
      <div class="wizard-empty">
        <strong>Для этой цели и загрузчика нет модов в каталоге.</strong>
        <p class="muted small">Можно всё равно создать сборку с выбранным загрузчиком и добавить моды вручную во вкладке «Контент» или в редакторе.</p>
      </div>
      <div class="wizard-note">Нажмите «Создать сборку», чтобы продолжить без модов.</div>`;
  }
  const order = ['performance', 'utility', 'visual'];
  let groupsHtml = '';
  for (const cat of order) {
    const mods = plan.filter((m) => m.category === cat);
    if (!mods.length) continue;
    const info = WIZARD_CATEGORIES[cat] || { title: cat, emoji: '📦', cls: 'mods' };
    groupsHtml += `
      <section class="wizard-mod-group">
        <div class="wizard-mod-group-head">
          <span class="tab-icon build-tab-icon tab-icon-${info.cls}" aria-hidden="true">${info.emoji}</span>
          <strong>${wizEsc(info.title)}</strong>
          <span class="muted small">${mods.length}</span>
        </div>
        <div class="wizard-mod-list">${mods.map(wizardModRowHtml).join('')}</div>
      </section>`;
  }
  return `
    <p class="muted small wizard-lead">Моды подобраны под цель, уровень сборки и характеристики компьютера — конфликтующие альтернативы исключены. Недоступные для Minecraft ${wizEsc(wizardState.gameVersion)} или загрузчика ${wizEsc(loaderName(wizardState.loader))} будут автоматически пропущены, а обязательные зависимости установятся сами.</p>
    <div class="wizard-mods-toolbar">
      <span class="small">Выбрано: <strong id="wizardSelectedCount">${wizardState.selected.size}</strong> из ${plan.length}</span>
      <div class="row gap wrap">
        <button type="button" class="btn ghost small" id="wizardSelectRecommendedBtn">Рекомендуемые</button>
        <button type="button" class="btn ghost small" id="wizardSelectAllBtn">Все</button>
        <button type="button" class="btn ghost small" id="wizardClearModsBtn">Снять все</button>
      </div>
    </div>
    <div class="wizard-mod-groups">${groupsHtml}</div>
  `;
}

function wizardInstallItemsView() {
  return (wizardState.installItems || []).map((m) => {
    const p = wizardState.progress.get(m.slug);
    return {
      slug: m.slug,
      title: (p && p.title) || m.title || m.slug,
      status: (p && p.status) || 'pending',
      message: (p && p.message) || 'Ожидает установки',
      versionId: p && p.versionId,
      fileName: p && p.fileName,
    };
  });
}

function wizardInstallRowHtml(item) {
  const icons = {
    pending: '⏳',
    resolving: '🔍',
    installing: '⬇️',
    installed: '✅',
    skipped: '⚠️',
    error: '❌',
  };
  const labels = {
    pending: 'В очереди',
    resolving: 'Поиск версии',
    installing: 'Установка',
    installed: 'Установлено',
    skipped: 'Пропущено',
    error: 'Ошибка',
  };
  const status = item.status || 'pending';
  const icon = icons[status] || '⏳';
  const label = labels[status] || status;
  return `
    <div class="wizard-install-row status-${wizEsc(status)}" data-install-slug="${wizEsc(item.slug)}">
      <span class="wizard-install-icon" aria-hidden="true">${icon}</span>
      <div class="wizard-install-main">
        <strong>${wizEsc(item.title)}</strong>
        <span class="muted small">${wizEsc(item.message || '')}</span>
      </div>
      <span class="wizard-install-state">${wizEsc(label)}</span>
    </div>`;
}

function wizardInstallRowsHtml(items) {
  if (!items.length) {
    return `<div class="wizard-install-empty muted small">Моды не выбраны — сборка будет создана без дополнительных модов.</div>`;
  }
  return items.map(wizardInstallRowHtml).join('');
}

function wizardInstallStatusText() {
  const readyActive = wizardState.activeInstall && wizardState.activeInstall.ready;
  if (readyActive) {
    if (wizardState.summary) return 'Готово';
    if (wizardState.busy) {
      return (
        (wizardState.readyProgress && wizardState.readyProgress.label) ||
        wizardState.installStage ||
        'Установка сборки…'
      );
    }
    if (wizardState.installError) return 'Ошибка';
    return 'Ожидание запуска';
  }
  if (wizardState.summary) return 'Готово';
  if (wizardState.busy) {
    if (wizardState.installStage) return wizardState.installStage;
    const items = wizardInstallItemsView();
    const done = items.filter((i) => ['installed', 'skipped', 'error'].includes(i.status)).length;
    const active = items.find((i) => ['resolving', 'installing'].includes(i.status));
    if (active) return `${active.title}: ${active.message || 'установка…'} (${done} из ${items.length})`;
    return items.length ? `Установка модов: ${done} из ${items.length}` : 'Подготовка сборки…';
  }
  if (wizardState.installError) return 'Ошибка';
  return 'Ожидание запуска';
}

function wizardInstallProgressPercent(items) {
  if (wizardState.activeInstall && wizardState.activeInstall.ready) {
    if (wizardState.summary) return 100;
    const rp = wizardState.readyProgress;
    if (
      wizardState.busy &&
      rp &&
      Number(rp.total) > 0 &&
      Number(rp.current) >= 0
    ) {
      return Math.min(100, Math.max(0, Math.floor((Number(rp.current) / Number(rp.total)) * 100)));
    }
    return wizardState.busy ? 35 : 0;
  }
  if (wizardState.summary) return 100;
  if (!items.length) return wizardState.busy ? 10 : 0;
  const done = items.filter((i) => ['installed', 'skipped', 'error'].includes(i.status)).length;
  return Math.round((done / items.length) * 100);
}

function wizardInstallHtml() {
  const items = wizardInstallItemsView();
  const active = wizardState.activeInstall;
  const pct = wizardInstallProgressPercent(items);
  const s = wizardState.summary;
  let html = `
    <div class="wizard-install-head">
      <div>
        <strong>${wizEsc((active && active.name) || wizardState.name || 'Сборка')}</strong>
        <p class="muted small" id="wizardInstallStatus">${wizEsc(wizardInstallStatusText())}</p>
      </div>
      <span class="chip">${wizEsc(loaderName((active && active.loader) || wizardState.loader))}${active && active.gameVersion ? ' · ' + wizEsc(active.gameVersion) : ''}</span>
    </div>
    <div class="progress-bar compact wizard-install-bar"><div class="progress-fill" id="wizardInstallProgressFill" style="width:${pct}%"></div></div>`;
  if (wizardState.javaWarning) {
    html += `<div class="notice info wizard-install-warning">Java не подготовлена заранее: ${wizEsc(wizardState.javaWarning)}. Она скачается при первом запуске.</div>`;
  }
  if (wizardState.installError) {
    html += `<div class="notice error wizard-install-error"><strong>Не удалось завершить установку.</strong><p class="small">${wizEsc(wizardState.installError)}</p></div>`;
  }
  if (active && active.ready) {
    if (wizardState.busy) {
      html += `<div class="notice info small">Скачиваем и распаковываем .mrpack в новый отдельный профиль. Файлы и настройки автора сборки не изменяются.</div>`;
    }
    if (s) {
      html += `<div class="notice ok wizard-install-done">Сборка «${wizEsc((active && active.name) || wizardState.name)}» установлена и выбрана активной.${s.message ? ` ${wizEsc(s.message)}` : ''}</div>`;
      html += wizardReadyAuditHtml();
    }
    return html;
  }
  if (s) {
    html += `
      <div class="wizard-summary-grid">
        <div class="wizard-summary-card installed"><span class="muted small">Установлено</span><strong>${Number(s.installed) || 0}</strong></div>
        <div class="wizard-summary-card skipped"><span class="muted small">Пропущено</span><strong>${Number(s.skipped) || 0}</strong></div>
        <div class="wizard-summary-card failed"><span class="muted small">Ошибки</span><strong>${Number(s.failed) || 0}</strong></div>
      </div>`;
  }
  html += `<div class="wizard-install-list" id="wizardInstallList">${wizardInstallRowsHtml(items)}</div>`;
  if (s) {
    html += `<div class="notice ok wizard-install-done">Сборка «${wizEsc((active && active.name) || wizardState.name)}» создана и выбрана активной.${s.skipped ? ' Пропущенные моды можно найти и установить вручную во вкладке «Контент».' : ''}</div>`;
  }
  return html;
}

function wizardReadyAuditHtml() {
  if (!wizardState.createdProfileId) return '';
  let html = `<section class="wizard-ready-audit ready-audit-box">
    <div class="wizard-section-title">
      <strong>🚀 Аудит оптимизации</strong>
      <span class="muted small">Только чтение — файлы и настройки сборки не изменяются</span>
    </div>`;
  if (wizardState.readyAuditError) {
    html += `<div class="notice error small"><strong>Не удалось проверить сборку.</strong> ${wizEsc(wizardState.readyAuditError)}
      <div class="row gap wrap" style="margin-top:8px"><button type="button" class="btn tonal small" id="readyAuditRetryBtn">Повторить аудит</button></div>
    </div>`;
    return html + '</section>';
  }
  if (wizardState.readyAuditLoading && !wizardState.readyAudit) {
    html += `<div class="loading-state">Проверяем сборку на нехватку оптимизаторов…</div>`;
    return html + '</section>';
  }
  const audit = wizardState.readyAudit;
  if (!audit) {
    html += `<div class="loading-state">${wizardState.readyAuditLoading ? 'Проверяем сборку…' : 'Аудит ещё не выполнялся.'}</div>`;
    return html + '</section>';
  }
  const installed = Array.isArray(audit.installedOptimizers) ? audit.installedOptimizers : [];
  const missing = Array.isArray(audit.missing) ? audit.missing : [];
  html += `<p class="muted small">Модов в сборке: ${Number(audit.totalMods) || 0}. Проверено по цели «Универсальная» для ${wizEsc(loaderName(audit.loader || ''))} и вашего железа.</p>`;
  if (installed.length) {
    html += `<div class="ready-audit-installed"><span class="muted small">Уже установлены:</span> ${installed
      .map((name) => `<span class="chip ready-audit-chip">${wizEsc(name)}</span>`)
      .join('')}</div>`;
  }
  if (wizardState.readyInstallMissingError) {
    html += `<div class="notice error small"><strong>Не удалось установить часть оптимизаторов.</strong> ${wizEsc(wizardState.readyInstallMissingError)}</div>`;
  }
  if (missing.length) {
    html += `<div class="ready-audit-list">${missing
      .map(
        (m) => `<div class="ready-audit-row">
          <div><strong>${wizEsc(m.title || m.slug)}</strong><span class="muted small ready-audit-desc">${wizEsc(m.description || '')}</span></div>
        </div>`
      )
      .join('')}</div>`;
    html += `<div class="row gap wrap ready-audit-actions">
      <button type="button" class="btn primary small" id="readyInstallMissingBtn"${wizardState.readyInstallingMissing ? ' disabled' : ''}>${
        wizardState.readyInstallingMissing
          ? 'Установка оптимизаторов…'
          : `Установить недостающие оптимизаторы (${missing.length})`
      }</button>
    </div>`;
    html += `<p class="hint">Устанавливаются только отсутствующие совместимые моды. Авторские файлы и настройки (options.txt, конфиги, ресурспаки, шейдеры, списки серверов, аргументы запуска) не изменяются.</p>`;
  } else {
    html += `<div class="notice ok small">Недостающих оптимизаторов не найдено — сборка уже оптимизирована для вашего железа.</div>`;
  }
  return html + '</section>';
}

async function loadReadyAudit() {
  const pid = wizardState.createdProfileId;
  if (!pid) return;
  const seq = ++wizardState.readyPickSeq;
  wizardState.readyAuditLoading = true;
  wizardState.readyAuditError = null;
  if (wizardState.open && wizardState.step === 4) renderWizard();
  try {
    const audit = await invoke('audit_modpack_optimizations', { profileId: pid });
    if (seq !== wizardState.readyPickSeq || wizardState.createdProfileId !== pid) return;
    wizardState.readyAudit = audit || null;
  } catch (err) {
    if (seq !== wizardState.readyPickSeq || wizardState.createdProfileId !== pid) return;
    wizardState.readyAuditError = errorText(err);
  } finally {
    if (seq === wizardState.readyPickSeq && wizardState.createdProfileId === pid) {
      wizardState.readyAuditLoading = false;
      if (wizardState.open && wizardState.step === 4) renderWizard();
    }
  }
}

async function installReadyMissingOptimizers() {
  const pid = wizardState.createdProfileId;
  const missing = (wizardState.readyAudit && wizardState.readyAudit.missing) || [];
  if (!pid || !missing.length || wizardState.readyInstallingMissing) return;
  wizardState.readyInstallingMissing = true;
  wizardState.readyInstallMissingError = null;
  if (wizardState.open && wizardState.step === 4) renderWizard();
  try {
    const summary = await invoke('install_modpack_mods', {
      profileId: pid,
      slugs: missing.map((m) => m.slug),
    });
    const failed =
      summary && Array.isArray(summary.items)
        ? summary.items.filter((it) => it && it.status === 'error')
        : [];
    if (failed.length) {
      wizardState.readyInstallMissingError = failed
        .map((it) => `${it.title || it.slug}${it.message ? `: ${it.message}` : ''}`)
        .join('; ');
    } else {
      toast('Недостающие оптимизаторы установлены. Настройки сборки не изменялись.', 'success');
      invalidateProfileExtras(pid);
      try {
        await refreshInstalledIndex(pid);
      } catch (_) {}
    }
  } catch (err) {
    wizardState.readyInstallMissingError = errorText(err);
  } finally {
    wizardState.readyInstallingMissing = false;
  }
  await loadReadyAudit();
}

function validateReadyParams() {
  const name = String(wizardState.name || '').trim();
  if (!name) {
    wizardState.formError = 'Укажите название сборки.';
    return false;
  }
  if (name.length > 60) {
    wizardState.formError = 'Название сборки слишком длинное (максимум 60 символов).';
    return false;
  }
  const mem = Number(wizardState.maxMemory);
  if (!Number.isFinite(mem) || mem < 512 || mem > 32768) {
    wizardState.formError = 'Максимум ОЗУ должен быть от 512 до 32768 МБ.';
    return false;
  }
  wizardState.formError = null;
  return true;
}

async function startReadyPackInstall() {
  if (wizardState.busy) return;
  const rp = wizardState.readyPack;
  if (!rp || !rp.version || !rp.project) return;
  if (!validateReadyParams()) {
    renderWizard();
    return;
  }
  const baseName = String(wizardState.name || '').trim().slice(0, 60) || 'Готовая сборка';
  const existing = (profilesState.profiles || []).find(
    (p) => String(p.name || '').trim().toLowerCase() === baseName.toLowerCase()
  );
  if (existing) {
    const createCopy = await uiConfirm(
      `Сборка «${existing.name || baseName}» уже существует. Создать новую сборку с другим именем («${uniqueWizardName(baseName)}») или открыть существующую?`,
      {
        title: 'Сборка уже существует',
        confirmLabel: 'Создать с суффиксом',
        cancelLabel: 'Открыть существующую',
        danger: false,
      }
    );
    if (!createCopy) {
      closeModpackWizard(true);
      openBuildDetail(existing.id);
      return;
    }
  }
  const name = uniqueWizardName(baseName);
  wizardState.name = name;
  const active = {
    goal: 'modrinth',
    ready: true,
    projectTitle: rp.project.title || 'Готовая сборка',
    versionId: rp.version.id,
    versionLabel: rp.version.name || rp.version.versionNumber || '',
    loader: rp.loader,
    gameVersion: rp.gameVersion,
    name,
    maxMemory: Number(wizardState.maxMemory) || 4096,
    separateDir: true,
    slugs: [],
    mods: [],
  };
  wizardState.activeInstall = active;
  wizardState.installItems = [];
  wizardState.progress = new Map();
  wizardState.createdProfileId = null;
  wizardState.summary = null;
  wizardState.installError = null;
  wizardState.javaWarning = '';
  wizardState.quick = false;
  wizardState.readyAudit = null;
  wizardState.readyAuditError = null;
  wizardState.readyAuditLoading = false;
  wizardState.readyInstallingMissing = false;
  wizardState.readyInstallMissingError = null;
  wizardState.readyProgress = null;
  wizardState.busy = true;
  wizardState.installStage = 'Загрузка и установка сборки…';
  wizardState.step = 4;
  renderWizard();
  try {
    const res = await invoke('install_ready_modpack', {
      versionId: active.versionId,
      projectTitle: active.projectTitle,
      profileName: active.name,
      maxMemoryMb: Math.min(32768, Math.max(512, Number(active.maxMemory) || 4096)),
    });
    const pid = res && res.profileId ? res.profileId : null;
    wizardState.createdProfileId = pid;
    if (res && res.profileName) {
      active.name = res.profileName;
      wizardState.name = res.profileName;
    }
    wizardState.summary = {
      profileId: pid,
      installed: 1,
      skipped: 0,
      failed: 0,
      items: [],
      message: (res && res.message) || '',
    };
    wizardState.installStage = 'Готово';
    wizardState.installError = null;
    wizardState.busy = false;
    clearContentProgress();
    try {
      await loadProfiles();
      onActiveProfileChanged();
    } catch (_) {}
    if (pid) invalidateProfileExtras(pid);
    renderWizard();
    if (pid) await loadReadyAudit();
  } catch (err) {
    wizardState.busy = false;
    wizardState.installError = errorText(err);
    wizardState.installStage = 'Ошибка';
    clearContentProgress();
    renderWizard();
  }
}

function updateReadyProgressDom() {
  if (!wizardState.open || wizardState.step !== 4) return;
  if (!wizardState.activeInstall || !wizardState.activeInstall.ready) return;
  const status = document.getElementById('wizardInstallStatus');
  if (status) status.textContent = wizardInstallStatusText();
  const fill = document.getElementById('wizardInstallProgressFill');
  if (fill) fill.style.width = `${wizardInstallProgressPercent([])}%`;
}

function updateWizardInstallDom() {
  if (!wizardState.open || wizardState.step !== 4) return;
  const items = wizardInstallItemsView();
  const list = document.getElementById('wizardInstallList');
  if (list) list.innerHTML = wizardInstallRowsHtml(items);
  const fill = document.getElementById('wizardInstallProgressFill');
  if (fill) fill.style.width = `${wizardInstallProgressPercent(items)}%`;
  const status = document.getElementById('wizardInstallStatus');
  if (status) status.textContent = wizardInstallStatusText();
}

function wizardSetStage(text) {
  wizardState.installStage = text || '';
  if (!wizardState.open || wizardState.step !== 4) return;
  const status = document.getElementById('wizardInstallStatus');
  if (status) status.textContent = wizardInstallStatusText();
}

function updateWizardFooter() {
  const back = $('wizardBackBtn');
  const next = $('wizardNextBtn');
  const quick = $('wizardQuickBtn');
  if (!back || !next || !quick) return;
  const step = wizardState.step;
  const busy = wizardState.busy;
  const summaryReady = step === 4 && !!wizardState.summary;
  const canBack = !busy && step > 0 && !(step === 4 && (summaryReady || !!wizardState.createdProfileId));
  back.hidden = !canBack;
  back.disabled = busy;
  quick.hidden = step === 4;
  quick.disabled = busy;
  next.hidden = false;
  if (busy) {
    next.disabled = true;
    next.textContent = 'Установка…';
  } else if (step === 0) {
    next.disabled = false;
    next.textContent = 'Далее';
  } else if (step === 1) {
    next.disabled = !wizardState.specs;
    next.textContent = 'Далее';
  } else if (step === 2) {
    next.disabled = false;
    next.textContent = wizardState.readyPack ? 'Установить сборку' : 'Далее';
  } else if (step === 3) {
    const loading = wizardState.planLoadingKey === wizardPlanKey() || wizardState.planKey !== wizardPlanKey();
    next.disabled = loading && !wizardState.planError;
    next.textContent = `Создать сборку (${wizardState.selected.size})`;
  } else if (summaryReady) {
    next.disabled = !!wizardState.readyInstallingMissing;
    next.textContent = wizardState.readyInstallingMissing ? 'Установка…' : 'Открыть сборку';
  } else if (wizardState.installError) {
    next.disabled = false;
    next.textContent = 'Повторить';
  } else {
    next.disabled = true;
    next.textContent = 'Установка…';
  }
}

function syncWizardModSelectionDom() {
  if (!wizardState.open) return;
  document.querySelectorAll('#wizardBody input[data-wizard-mod]').forEach((el) => {
    const on = wizardState.selected.has(el.dataset.wizardMod);
    el.checked = on;
    const row = el.closest('.wizard-mod-row');
    if (row) row.classList.toggle('selected', on);
  });
  const count = document.getElementById('wizardSelectedCount');
  if (count) count.textContent = String(wizardState.selected.size);
  updateWizardFooter();
}

function renderWizard() {
  if (!wizardState.open) return;
  const step = wizardState.step;
  if (step === 3) ensureWizardPlan();
  const stepLabel = $('wizardStepLabel');
  if (stepLabel) {
    stepLabel.textContent = `Шаг ${step + 1} из ${WIZARD_STEPS.length} · ${WIZARD_STEPS[step]}`;
  }
  const stepsEl = $('wizardSteps');
  if (stepsEl) {
    stepsEl.innerHTML = WIZARD_STEPS.map(
      (label, i) => `
        <span class="wizard-step-dot${i === step ? ' active' : ''}${i < step ? ' done' : ''}">
          <span class="wizard-step-num">${i < step ? '✓' : i + 1}</span>
          <span class="wizard-step-name">${wizEsc(label)}</span>
        </span>`
    ).join('');
  }
  const body = $('wizardBody');
  if (!body) return;
  body.className = `modal-body wizard-body wizard-step-${step}`;
  if (step === 0) {
    body.innerHTML = wizardGoalHtml() + wizardReadySectionHtml();
    body.querySelectorAll('[data-wizard-goal]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const goal = btn.dataset.wizardGoal;
        if (!goal || wizardState.busy) return;
        wizardState.readyPack = null;
        wizardState.goal = goal;
        if (!wizardState.nameTouched) wizardState.name = wizardDefaultName(goal);
        wizardInvalidatePlan();
        renderWizard();
      });
    });
    const saveReadyInput = () => {
      const input = document.getElementById('readySearchInput');
      if (input) wizardState.readyInput = input.value;
    };
    body.querySelectorAll('[data-ready-topic]').forEach((btn) => {
      btn.addEventListener('click', () => {
        if (wizardState.busy) return;
        wizardState.readyQuery = btn.dataset.readyTopic || '';
        wizardState.readyInput = '';
        searchReadyPacks(true);
      });
    });
    const readyInput = document.getElementById('readySearchInput');
    if (readyInput) {
      readyInput.addEventListener('input', () => {
        wizardState.readyInput = readyInput.value;
      });
      readyInput.addEventListener('keydown', (e) => {
        if (e.key !== 'Enter') return;
        e.preventDefault();
        saveReadyInput();
        wizardState.readyQuery = String(wizardState.readyInput || '').trim();
        searchReadyPacks(true);
      });
    }
    const readySearchBtn = document.getElementById('readySearchBtn');
    if (readySearchBtn) {
      readySearchBtn.addEventListener('click', () => {
        if (wizardState.busy) return;
        saveReadyInput();
        wizardState.readyQuery = String(wizardState.readyInput || '').trim();
        searchReadyPacks(true);
      });
    }
    const readyLoader = document.getElementById('readyLoaderFilter');
    if (readyLoader) {
      readyLoader.addEventListener('change', () => {
        saveReadyInput();
        wizardState.readyLoader = readyLoader.value;
        searchReadyPacks(true);
      });
    }
    const readyVersion = document.getElementById('readyVersionFilter');
    if (readyVersion) {
      readyVersion.addEventListener('change', () => {
        saveReadyInput();
        wizardState.readyVersionFilter = readyVersion.value;
        searchReadyPacks(true);
      });
    }
    body.querySelectorAll('[data-ready-pick]').forEach((btn) => {
      btn.addEventListener('click', () => {
        saveReadyInput();
        selectReadyProject(btn.dataset.readyPick);
      });
    });
    const readyMore = document.getElementById('readyMoreBtn');
    if (readyMore) {
      readyMore.addEventListener('click', () => {
        saveReadyInput();
        searchReadyPacks(false);
      });
    }
  } else if (step === 1) {
    body.innerHTML = wizardHardwareHtml();
    const retry = document.getElementById('wizardSpecsRetryBtn');
    if (retry) {
      retry.addEventListener('click', () => {
        wizardLoadSpecs(true).catch(() => {});
      });
    }
    body.querySelectorAll('[data-wizard-tier]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const tier = btn.dataset.wizardTier;
        if (!tier || wizardState.busy) return;
        wizardState.tier = tier;
        wizardState.tierTouched = !(wizardState.specs && wizardState.specs.tier === tier);
        wizardInvalidatePlan();
        renderWizard();
      });
    });
  } else if (step === 2) {
    body.innerHTML = wizardState.readyPack ? wizardReadyParamsHtml() : wizardParamsHtml();
    const nameInput = document.getElementById('wizardNameInput');
    if (nameInput) {
      nameInput.addEventListener('input', () => {
        wizardState.name = nameInput.value;
        wizardState.nameTouched = nameInput.value.trim().length > 0;
        if (wizardState.formError) {
          wizardState.formError = null;
          const err = document.getElementById('wizardFormError');
          if (err) err.hidden = true;
        }
      });
    }
    const versionSelect = document.getElementById('wizardVersionSelect');
    if (versionSelect) {
      versionSelect.addEventListener('change', () => {
        wizardState.gameVersion = versionSelect.value;
        wizardInvalidatePlan();
      });
    }
    const loaderSelect = document.getElementById('wizardLoaderSelect');
    if (loaderSelect) {
      loaderSelect.addEventListener('change', () => {
        wizardState.loader = loaderSelect.value;
        wizardInvalidatePlan();
      });
    }
    const ramInput = document.getElementById('wizardRamInput');
    if (ramInput) {
      ramInput.addEventListener('input', () => {
        const n = parseInt(ramInput.value, 10);
        wizardState.maxMemory = Number.isFinite(n) ? n : NaN;
        wizardState.maxMemoryTouched = true;
        if (wizardState.formError) {
          wizardState.formError = null;
          const err = document.getElementById('wizardFormError');
          if (err) err.hidden = true;
        }
      });
    }
    const recBtn = document.getElementById('wizardRecRamBtn');
    if (recBtn) {
      recBtn.addEventListener('click', () => {
        const rec = wizardState.specs && wizardState.specs.recommendedRamMb;
        wizardState.maxMemory = Number(rec) || 4096;
        wizardState.maxMemoryTouched = false;
        if (wizardState.formError) wizardState.formError = null;
        renderWizard();
      });
    }
    const sep = document.getElementById('wizardSeparateDir');
    if (sep) {
      sep.addEventListener('change', () => {
        wizardState.separateDir = sep.checked;
      });
    }
  } else if (step === 3) {
    body.innerHTML = wizardModsHtml();
    body.querySelectorAll('input[data-wizard-mod]').forEach((el) => {
      el.addEventListener('change', () => {
        const slug = el.dataset.wizardMod;
        if (!slug) return;
        if (el.checked) wizardState.selected.add(slug);
        else wizardState.selected.delete(slug);
        const row = el.closest('.wizard-mod-row');
        if (row) row.classList.toggle('selected', el.checked);
        const count = document.getElementById('wizardSelectedCount');
        if (count) count.textContent = String(wizardState.selected.size);
        updateWizardFooter();
      });
    });
    const selectRecommended = document.getElementById('wizardSelectRecommendedBtn');
    if (selectRecommended) {
      selectRecommended.addEventListener('click', () => {
        wizardState.selected = new Set(
          (wizardState.plan || []).filter((m) => m.recommended).map((m) => m.slug)
        );
        syncWizardModSelectionDom();
      });
    }
    const selectAll = document.getElementById('wizardSelectAllBtn');
    if (selectAll) {
      selectAll.addEventListener('click', () => {
        wizardState.selected = new Set((wizardState.plan || []).map((m) => m.slug));
        syncWizardModSelectionDom();
      });
    }
    const clearAll = document.getElementById('wizardClearModsBtn');
    if (clearAll) {
      clearAll.addEventListener('click', () => {
        wizardState.selected = new Set();
        syncWizardModSelectionDom();
      });
    }
    const retryPlan = document.getElementById('wizardPlanRetryBtn');
    if (retryPlan) {
      retryPlan.addEventListener('click', () => {
        wizardState.planError = null;
        wizardState.planErrorKey = null;
        wizardState.planSeq += 1;
        ensureWizardPlan();
      });
    }
  } else if (step === 4) {
    body.innerHTML = wizardInstallHtml();
    if (wizardState.activeInstall && wizardState.activeInstall.ready) {
      const retryAudit = document.getElementById('readyAuditRetryBtn');
      if (retryAudit) {
        retryAudit.addEventListener('click', () => {
          loadReadyAudit();
        });
      }
      const installMissing = document.getElementById('readyInstallMissingBtn');
      if (installMissing) {
        installMissing.addEventListener('click', () => {
          installReadyMissingOptimizers();
        });
      }
    }
  }
  updateWizardFooter();
}

function validateWizardParams() {
  const name = String(wizardState.name || '').trim();
  if (!name) {
    wizardState.formError = 'Укажите название сборки.';
    return false;
  }
  if (name.length > 60) {
    wizardState.formError = 'Название сборки слишком длинное (максимум 60 символов).';
    return false;
  }
  if (!wizardState.gameVersion) {
    wizardState.formError = 'Выберите версию Minecraft. Если список пуст, дождитесь загрузки версий.';
    return false;
  }
  if (!['fabric', 'quilt', 'forge', 'neoforge'].includes(wizardState.loader)) {
    wizardState.formError = 'Выберите поддерживаемый загрузчик.';
    return false;
  }
  const mem = Number(wizardState.maxMemory);
  if (!Number.isFinite(mem) || mem < 512 || mem > 32768) {
    wizardState.formError = 'Максимум ОЗУ должен быть от 512 до 32768 МБ.';
    return false;
  }
  wizardState.formError = null;
  return true;
}

function handleModpackProgress(payload) {
  if (!payload || !payload.slug) return;
  const slug = payload.slug;
  const prev = wizardState.progress.get(slug) || {};
  if (!wizardState.installItems.some((it) => it.slug === slug)) {
    // Required dependencies arrive as progress items beyond the initial selection.
    wizardState.installItems.push({
      slug,
      title: payload.title || prev.title || slug,
    });
  }
  wizardState.progress.set(slug, {
    slug,
    title: payload.title || prev.title || slug,
    status: payload.status || prev.status || 'pending',
    message: payload.message || prev.message || '',
    versionId: payload.versionId || prev.versionId,
    fileName: payload.fileName || prev.fileName,
  });
  if (wizardState.open && wizardState.step === 4) updateWizardInstallDom();
}

async function wizardRunInstall(active, options = {}) {
  if (!active || wizardState.busy) return;
  wizardState.busy = true;
  wizardState.quick = !!options.fromQuick;
  wizardState.step = 4;
  wizardState.summary = null;
  wizardState.installError = null;
  wizardState.installStage = '';
  if (!wizardState.installItems.length && Array.isArray(active.mods) && active.mods.length) {
    wizardState.installItems = active.mods.map((m) => ({ slug: m.slug, title: m.title }));
  }
  renderWizard();

  try {
    let profileId = wizardState.createdProfileId;
    if (!profileId) {
      wizardState.javaWarning = '';
      wizardSetStage('Подготовка Java…');
      let javaWarning = '';
      try {
        await ensureEditorJava(active.gameVersion, { silent: false });
      } catch (javaErr) {
        if (active.loader === 'forge' || active.loader === 'neoforge') {
          throw new Error(
            `Не удалось подготовить Java для ${loaderName(active.loader)}: ${errorText(javaErr)}`
          );
        }
        javaWarning = errorText(javaErr);
      }
      wizardState.javaWarning = javaWarning;

      const previousIds = new Set((profilesState.profiles || []).map((p) => p.id));
      let loaderVersion = '';
      let versionId = active.gameVersion;
      if (active.loader !== 'vanilla') {
        wizardSetStage(`Получение версий ${loaderName(active.loader)}…`);
        let list = [];
        try {
          list = await invoke('list_loaders', {
            loader: active.loader,
            gameVersion: active.gameVersion,
          });
        } catch (err) {
          throw new Error(`Не удалось получить версии ${loaderName(active.loader)}: ${errorText(err)}`);
        }
        loaderCache.set(`${active.loader}:${active.gameVersion}`, list);
        if (!Array.isArray(list) || !list.length) {
          throw new Error(`${loaderName(active.loader)} недоступен для Minecraft ${active.gameVersion}.`);
        }
        const pick =
          list.find((l) => l.recommended && l.stable) ||
          list.find((l) => l.recommended) ||
          list.find((l) => l.stable) ||
          list[0];
        loaderVersion = pick.version;
        wizardSetStage(`Установка ${loaderName(active.loader)} ${loaderVersion}…`);
        const res = await invoke('install_loader', {
          loader: active.loader,
          gameVersion: active.gameVersion,
          loaderVersion,
        });
        versionId = res.versionId;
        loaderVersion = res.loaderVersion || loaderVersion;
        detailsCache.delete(versionId);
        loaderCache.clear();
        await loadVersions(false);
      }

      wizardSetStage('Создание сборки…');
      const finalName = uniqueWizardName(active.name);
      active.name = finalName;
      const profile = {
        id: '',
        name: finalName,
        loader: active.loader,
        gameVersion: active.gameVersion,
        versionId,
        loaderVersion,
        separateDir: !!active.separateDir,
        instanceName: finalName,
        minMemoryMb: 1024,
        maxMemoryMb: Math.min(32768, Math.max(512, Number(active.maxMemory) || 4096)),
        width: 0,
        height: 0,
        jvmArgs: '',
        gameArgs: '',
      };
      let file = await invoke('save_profile', { profile });
      const saved = (file.profiles || []).find((p) => !previousIds.has(p.id));
      if (saved) {
        file = await invoke('set_active_profile', { id: saved.id });
        profileId = saved.id;
        active.name = saved.name || active.name;
      } else {
        const byName = (file.profiles || []).find((p) => p.name === finalName);
        if (byName) profileId = byName.id;
      }
      profilesState = file;
      wizardState.createdProfileId = profileId || null;
      wizardState.name = active.name;
      try {
        onActiveProfileChanged();
      } catch (_) {}
      if (!profileId) throw new Error('Не удалось определить id созданной сборки.');
    }

    wizardSetStage('');
    const summary = await invoke('install_modpack_mods', {
      profileId: wizardState.createdProfileId,
      slugs: active.slugs || [],
    });
    if (summary && Array.isArray(summary.items)) {
      for (const it of summary.items) {
        const prev = wizardState.progress.get(it.slug) || {};
        if (!wizardState.installItems.some((row) => row.slug === it.slug)) {
          wizardState.installItems.push({
            slug: it.slug,
            title: it.title || prev.title || it.slug,
          });
        }
        wizardState.progress.set(it.slug, {
          slug: it.slug,
          title: it.title || prev.title || it.slug,
          status: it.status || 'skipped',
          message: it.message || '',
          versionId: it.versionId || prev.versionId,
          fileName: it.fileName || prev.fileName,
        });
      }
    }
    wizardState.summary = summary || {
      profileId: wizardState.createdProfileId,
      installed: 0,
      skipped: 0,
      failed: 0,
      items: [],
    };
    wizardState.installStage = 'Готово';
    wizardState.installError = null;
    wizardState.busy = false;
    clearContentProgress();
    renderWizard();
  } catch (err) {
    wizardState.busy = false;
    wizardState.installError = errorText(err);
    wizardState.installStage = 'Ошибка';
    clearContentProgress();
    renderWizard();
  }
}

async function startWizardInstall() {
  if (wizardState.busy) return;
  if (!validateWizardParams()) {
    wizardState.step = 2;
    renderWizard();
    return;
  }
  const plan = Array.isArray(wizardState.plan) ? wizardState.plan : [];
  const chosen = plan.filter((m) => wizardState.selected.has(m.slug));
  const baseName = String(wizardState.name || '').trim().slice(0, 60) || 'Оптимизированная сборка';
  const existing = (profilesState.profiles || []).find(
    (p) => String(p.name || '').trim().toLowerCase() === baseName.toLowerCase()
  );
  if (existing) {
    const createCopy = await uiConfirm(
      `Сборка «${existing.name || baseName}» уже существует. Создать новую сборку с другим именем («${uniqueWizardName(baseName)}») или открыть существующую?`,
      {
        title: 'Сборка уже существует',
        confirmLabel: 'Создать с суффиксом',
        cancelLabel: 'Открыть существующую',
        danger: false,
      }
    );
    if (!createCopy) {
      closeModpackWizard(true);
      openBuildDetail(existing.id);
      return;
    }
  }
  const name = uniqueWizardName(baseName);
  wizardState.name = name;
  const active = {
    goal: wizardState.goal,
    tier: wizardState.tier,
    loader: wizardState.loader,
    gameVersion: wizardState.gameVersion,
    name,
    maxMemory: Number(wizardState.maxMemory) || 4096,
    separateDir: !!wizardState.separateDir,
    slugs: chosen.map((m) => m.slug),
    mods: chosen,
  };
  wizardState.activeInstall = active;
  wizardState.installItems = chosen.map((m) => ({ slug: m.slug, title: m.title }));
  wizardState.progress = new Map();
  for (const m of chosen) {
    wizardState.progress.set(m.slug, {
      slug: m.slug,
      title: m.title,
      status: 'pending',
      message: 'Ожидает установки',
    });
  }
  wizardState.createdProfileId = null;
  wizardState.summary = null;
  wizardState.installError = null;
  wizardState.javaWarning = '';
  wizardState.quick = false;
  wizardState.step = 4;
  await wizardRunInstall(active);
}

async function retryWizardInstall() {
  if (wizardState.busy || !wizardState.activeInstall) return;
  await wizardRunInstall(wizardState.activeInstall, { fromQuick: wizardState.quick });
}

async function startWizardQuick() {
  if (wizardState.busy) return;
  wizardState.quick = true;
  wizardState.busy = true;
  wizardState.step = 4;
  wizardState.summary = null;
  wizardState.installError = null;
  wizardState.createdProfileId = null;
  wizardState.installItems = [];
  wizardState.progress = new Map();
  wizardState.activeInstall = null;
  wizardState.javaWarning = '';
  wizardState.installStage = 'Определение характеристик компьютера…';
  renderWizard();
  try {
    let specs = wizardState.specs || wizardSpecsCache;
    if (!specs) specs = await wizardLoadSpecs();
    wizardState.specs = specs;
    const tier = specs.tier || wizardState.tier || 'mid';
    if (!wizardState.tierTouched) wizardState.tier = tier;
    if (!wizardState.maxMemoryTouched) wizardState.maxMemory = specs.recommendedRamMb || 4096;
    if (!(versionsState.versions || []).length) await loadVersions(false);
    const visible = visibleUiVersions();
    const latest = visible.find((v) => v.id === versionsState.latestRelease) || visible[0];
    if (!latest) throw new Error('Не удалось определить последнюю версию Minecraft.');
    wizardSetStage('Подбор оптимизаторов…');
    const mods = await invoke('plan_modpack', {
      goal: 'solo',
      tier,
      loader: 'fabric',
      ...wizardHardwareArgs(specs),
    });
    const plan = Array.isArray(mods) ? mods : [];
    const recommended = plan.filter((m) => m.recommended);
    // Quick auto-optimization uses the same expanded, hardware-aware plan as
    // the wizard: recommended performance + utilities (and visuals on strong
    // discrete GPUs), excluding conflicting alternatives.
    const chosen = recommended.length ? recommended : plan;
    const name = uniqueWizardName(`Автооптимизация · ${wizardTierTitle(tier)}`);
    const active = {
      goal: 'solo',
      tier,
      loader: 'fabric',
      gameVersion: latest.id,
      name,
      maxMemory: Math.min(32768, Math.max(512, Number(specs.recommendedRamMb) || 4096)),
      separateDir: true,
      slugs: chosen.map((m) => m.slug),
      mods: chosen,
    };
    wizardState.goal = 'solo';
    wizardState.tier = tier;
    wizardState.loader = 'fabric';
    wizardState.gameVersion = latest.id;
    wizardState.name = name;
    wizardState.maxMemory = active.maxMemory;
    wizardState.separateDir = true;
    wizardState.activeInstall = active;
    wizardState.installItems = chosen.map((m) => ({ slug: m.slug, title: m.title }));
    wizardState.progress = new Map();
    for (const m of chosen) {
      wizardState.progress.set(m.slug, {
        slug: m.slug,
        title: m.title,
        status: 'pending',
        message: 'Ожидает установки',
      });
    }
    wizardState.busy = false;
    await wizardRunInstall(active, { fromQuick: true });
  } catch (err) {
    wizardState.busy = false;
    wizardState.installError = errorText(err);
    wizardState.installStage = 'Ошибка';
    clearContentProgress();
    renderWizard();
  }
}

function finishWizardAndOpen() {
  const id =
    wizardState.createdProfileId ||
    (wizardState.summary && wizardState.summary.profileId) ||
    null;
  closeModpackWizard(true);
  if (id && profilesState.profiles.some((p) => p.id === id)) {
    try {
      onActiveProfileChanged();
    } catch (_) {}
    openBuildDetail(id);
  }
}

if ($('buildsWizardBtn')) {
  $('buildsWizardBtn').addEventListener('click', openModpackWizard);
}
if ($('wizardCloseBtn')) {
  $('wizardCloseBtn').addEventListener('click', () => closeModpackWizard());
}
if ($('wizardBackBtn')) {
  $('wizardBackBtn').addEventListener('click', () => {
    if (wizardState.busy || wizardState.step <= 0) return;
    if (wizardState.step === 4) {
      wizardState.installError = null;
      wizardState.summary = null;
      wizardState.installStage = '';
      const readyInstall = !!(wizardState.activeInstall && wizardState.activeInstall.ready);
      wizardState.step = wizardState.createdProfileId
        ? 3
        : wizardState.quick
          ? 0
          : readyInstall
            ? 2
            : 3;
      if (wizardState.step === 3) ensureWizardPlan();
    } else if (wizardState.step === 2 && wizardState.readyPack) {
      wizardState.step = 0;
    } else {
      wizardState.step -= 1;
    }
    renderWizard();
  });
}
if ($('wizardNextBtn')) {
  $('wizardNextBtn').addEventListener('click', async () => {
    if (wizardState.busy) return;
    const step = wizardState.step;
    if (step === 0) {
      wizardState.step = 1;
      renderWizard();
      if (!wizardState.specs) wizardLoadSpecs().catch(() => {});
      return;
    }
    if (step === 1) {
      if (!wizardState.specs) {
        if (wizardState.specsError) {
          wizardLoadSpecs(true).catch(() => {});
        } else {
          toast('Подождите, идёт определение характеристик компьютера…');
        }
        return;
      }
      wizardState.step = 2;
      renderWizard();
      return;
    }
    if (step === 2) {
      if (wizardState.readyPack) {
        await startReadyPackInstall();
        return;
      }
      if (!validateWizardParams()) {
        renderWizard();
        return;
      }
      wizardState.step = 3;
      renderWizard();
      return;
    }
    if (step === 3) {
      await startWizardInstall();
      return;
    }
    if (step === 4) {
      if (wizardState.summary) {
        finishWizardAndOpen();
      } else if (wizardState.installError) {
        if (wizardState.activeInstall && wizardState.activeInstall.ready) {
          await startReadyPackInstall();
        } else {
          await retryWizardInstall();
        }
      }
    }
  });
}
if ($('wizardQuickBtn')) {
  $('wizardQuickBtn').addEventListener('click', () => {
    startWizardQuick();
  });
}
if ($('modpackWizard')) {
  $('modpackWizard').addEventListener('click', (e) => {
    if (e.target === $('modpackWizard')) closeModpackWizard();
  });
}

listen('modpack:progress', (event) => {
  if (wizardState.activeInstall && wizardState.activeInstall.ready) return;
  handleModpackProgress(event && event.payload);
});

// ---------------------------------------------------------------------------
// Stage 5: wallpapers, Ctrl+K command palette, first-run onboarding
// ---------------------------------------------------------------------------
const WALLPAPER_LABELS = {
  none: 'Нет',
  aurora: 'Аврора',
  sunset: 'Закат',
  ocean: 'Океан',
  forest: 'Лес',
  midnight: 'Полночь',
  custom: 'Своё фото',
};

function effectiveWallpaperPreset() {
  const preset = (settingsState && settingsState.backgroundPreset) || 'none';
  if (preset === 'custom' && !(Theme && Theme.backgroundImage && Theme.backgroundImage())) return 'none';
  return preset;
}

function renderWallpaperControls() {
  const wrap = $('wallpaperSwatches');
  if (!wrap) return;
  const presets = (Theme && Theme.BACKGROUND_PRESETS) || [
    'none', 'aurora', 'sunset', 'ocean', 'forest', 'midnight', 'custom',
  ];
  const active = effectiveWallpaperPreset();
  const hasImage = !!(Theme && Theme.backgroundImage && Theme.backgroundImage());
  wrap.innerHTML = '';
  for (const key of presets) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `wallpaper-swatch ws-${key}${key === active ? ' active' : ''}`;
    btn.dataset.wallpaperPreset = key;
    btn.title = key === 'custom' && !hasImage
      ? 'Выбрать своё изображение для обоев окна'
      : `Обои: ${WALLPAPER_LABELS[key] || key}`;
    btn.setAttribute('aria-label', `Обои: ${WALLPAPER_LABELS[key] || key}`);
    btn.setAttribute('aria-pressed', key === active ? 'true' : 'false');
    const label = document.createElement('span');
    label.className = 'wallpaper-swatch-label';
    label.textContent = WALLPAPER_LABELS[key] || key;
    btn.appendChild(label);
    btn.addEventListener('click', () => {
      if (key === 'custom' && !hasImage) {
        pickWallpaperFile();
        return;
      }
      persistSettings({ backgroundPreset: key });
    });
    wrap.appendChild(btn);
  }
  const hasCustom = settingsState.backgroundPreset === 'custom' && hasImage;
  if ($('wallpaperClearBtn')) $('wallpaperClearBtn').hidden = !hasCustom;
  if ($('wallpaperHint')) {
    $('wallpaperHint').textContent = active === 'none'
      ? 'Обои отключены — используется фон окна'
      : active === 'custom'
        ? 'Ваше изображение хранится локально'
        : `Пресет «${WALLPAPER_LABELS[active] || active}»`;
  }
  if ($('setWallpaperDim')) $('setWallpaperDim').value = String(settingsState.backgroundDim);
  if ($('setWallpaperDimValue')) $('setWallpaperDimValue').textContent = String(settingsState.backgroundDim);
  if ($('setWallpaperBlur')) $('setWallpaperBlur').value = String(settingsState.backgroundBlur);
  if ($('setWallpaperBlurValue')) $('setWallpaperBlurValue').textContent = String(settingsState.backgroundBlur);
}

function pickWallpaperFile() {
  const input = $('wallpaperFileInput');
  if (!input) return;
  input.value = '';
  input.click();
}

function readImageFileAsDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ''));
    reader.onerror = () => reject(new Error('не удалось прочитать файл'));
    reader.readAsDataURL(file);
  });
}

function loadImageElement(src) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error('файл не является изображением или повреждён'));
    img.src = src;
  });
}

async function handleWallpaperFile(file) {
  if (!file) return;
  if (!/^image\//i.test(file.type || '')) {
    toast('Выберите файл изображения (PNG, JPG, WebP…).', 'error');
    return;
  }
  if (file.size > 25 * 1024 * 1024) {
    toast('Изображение слишком большое (максимум 25 МБ).', 'error');
    return;
  }
  try {
    const dataUrl = await readImageFileAsDataUrl(file);
    const img = await loadImageElement(dataUrl);
    const w0 = img.naturalWidth || img.width;
    const h0 = img.naturalHeight || img.height;
    if (!w0 || !h0) throw new Error('не удалось определить размер изображения');
    const scale = Math.min(1, 1920 / w0, 1080 / h0);
    const w = Math.max(1, Math.round(w0 * scale));
    const h = Math.max(1, Math.round(h0 * scale));
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('браузер не поддерживает обработку изображений');
    ctx.drawImage(img, 0, 0, w, h);
    let out = canvas.toDataURL('image/jpeg', 0.82);
    if (!out || out.length > 5.5 * 1024 * 1024) out = canvas.toDataURL('image/jpeg', 0.65);
    if (!Theme || !Theme.setBackgroundImage) throw new Error('механизм обоев недоступен');
    if (!Theme.setBackgroundImage(out)) {
      throw new Error('не хватает места в локальном хранилище или формат не поддержан');
    }
    const ok = await persistSettings({ backgroundPreset: 'custom' });
    if (!ok) {
      Theme.clearBackgroundImage();
      renderSettings();
      return;
    }
    renderWallpaperControls();
    toast('Обои установлены.', 'success');
  } catch (err) {
    toast(`Не удалось установить обои: ${errorText(err)}`, 'error');
  }
}

if ($('wallpaperPickBtn')) {
  $('wallpaperPickBtn').addEventListener('click', pickWallpaperFile);
}
if ($('wallpaperFileInput')) {
  $('wallpaperFileInput').addEventListener('change', () => {
    const file = $('wallpaperFileInput').files && $('wallpaperFileInput').files[0];
    handleWallpaperFile(file);
  });
}
if ($('wallpaperClearBtn')) {
  $('wallpaperClearBtn').addEventListener('click', async () => {
    if (Theme && Theme.clearBackgroundImage) Theme.clearBackgroundImage();
    await persistSettings({ backgroundPreset: 'none' });
    toast('Своё изображение удалено.');
  });
}
if ($('setWallpaperDim')) {
  $('setWallpaperDim').addEventListener('input', () => {
    const value = Number($('setWallpaperDim').value);
    if ($('setWallpaperDimValue')) $('setWallpaperDimValue').textContent = String(value);
    previewSettings({ backgroundDim: value });
  });
  $('setWallpaperDim').addEventListener('change', () => {
    persistSettings({ backgroundDim: Number($('setWallpaperDim').value) });
  });
}
if ($('setWallpaperBlur')) {
  $('setWallpaperBlur').addEventListener('input', () => {
    const value = Number($('setWallpaperBlur').value);
    if ($('setWallpaperBlurValue')) $('setWallpaperBlurValue').textContent = String(value);
    previewSettings({ backgroundBlur: value });
  });
  $('setWallpaperBlur').addEventListener('change', () => {
    persistSettings({ backgroundBlur: Number($('setWallpaperBlur').value) });
  });
}

async function cycleWallpaperPreset() {
  const all = (Theme && Theme.BACKGROUND_PRESETS) || [
    'none', 'aurora', 'sunset', 'ocean', 'forest', 'midnight', 'custom',
  ];
  const list = all.filter((key) => key !== 'custom');
  const cur = effectiveWallpaperPreset();
  const next = list[(list.indexOf(cur) + 1 + list.length) % list.length] || 'none';
  const ok = await persistSettings({ backgroundPreset: next });
  if (ok) toast(`Обои: ${WALLPAPER_LABELS[next] || next}.`);
}

// --- Build extra tab helper ------------------------------------------------

function openBuildExtraTab(profile, kind) {
  if (!profile) {
    toast('Сначала создайте сборку.', 'error');
    return;
  }
  selectedBuildId = profile.id;
  const ui = getBuildUi(profile.id);
  ui.tab = kind;
  buildsState.extras.delete(`${profile.id}::${kind}`);
  setView('builds');
  renderBuildsView();
}

async function refreshCurrentViewData() {
  if (currentView === 'builds') {
    await refreshBuildsView();
    toast('Список сборок обновлён.');
  } else if (currentView === 'content') {
    await searchContent(true);
    toast('Контент обновлён.');
  } else if (currentView === 'stats') {
    await loadStatsView(true);
    toast('Статистика обновлена.');
  } else if (currentView === 'network') {
    await loadNetworkView(true);
    toast('Сетевая информация обновлена.');
  } else {
    refreshStorageCard();
    toast('Данные настроек обновлены.');
  }
}

function openBuildContentTab(profile, tabKey) {
  if (!profile) return;
  const def = CONTENT_GROUPS.find((g) => g.key === tabKey);
  const hasLoader = !!(profile.loader && profile.loader !== 'vanilla');
  if (def && def.needsLoader && !hasLoader) {
    toast('В этой сборке нет загрузчика — моды не используются.', 'error');
    return;
  }
  selectedBuildId = profile.id;
  const ui = getBuildUi(profile.id);
  ui.tab = tabKey;
  setView('builds');
  renderBuildsView();
}

function openProfileFromPalette(id) {
  const profile = (profilesState.profiles || []).find((p) => p.id === id);
  if (!profile) return;
  selectedBuildId = profile.id;
  const ui = getBuildUi(profile.id);
  const hasLoader = !!(profile.loader && profile.loader !== 'vanilla');
  if (!hasLoader && ui.tab === 'mods') ui.tab = 'resourcePacks';
  setView('builds');
  renderBuildsView();
}

async function activateProfileFromPalette(id) {
  try {
    profilesState = await invoke('set_active_profile', { id });
    onActiveProfileChanged();
    if (currentView !== 'builds') setView('builds');
    const p = activeProfile();
    toast(p ? `Активная сборка: «${p.name || 'Без названия'}».` : 'Активная сборка изменена.');
  } catch (err) {
    toast(`Не удалось выбрать сборку: ${errorText(err)}`, 'error');
  }
}

// --- Ctrl+K command palette -------------------------------------------------

let paletteItems = [];
let paletteIndex = 0;
let paletteReturnFocus = null;

function paletteCommands() {
  const profile = activeProfile();
  const list = [
    {
      group: 'Навигация', icon: '🧩', title: 'Сборки',
      keywords: 'builds profiles сборки',
      hint: 'Открыть раздел «Сборки»',
      run: () => setView('builds'),
    },
    {
      group: 'Навигация', icon: '🛒', title: 'Контент',
      keywords: 'content mods modpacks контент моды',
      hint: 'Моды, ресурспаки, шейдеры и модпаки',
      run: () => openGlobalContent(),
    },
    {
      group: 'Навигация', icon: '📊', title: 'Статистика',
      keywords: 'stats statistics статистика',
      hint: 'Игровое время, запуски и краши',
      run: () => setView('stats'),
    },
    {
      group: 'Навигация', icon: '⚙️', title: 'Настройки',
      keywords: 'settings настройки',
      hint: 'Поведение, оформление, система',
      run: () => setView('settings'),
    },
    {
      group: 'Игра', icon: '▶️', title: 'Запустить игру',
      keywords: 'play launch start игра запуск играть',
      hint: profile ? `Активная сборка: ${profile.name || profileTitle(profile)}` : 'Нет активной сборки',
      run: () => {
        if (!profile) {
          toast('Сначала создайте сборку.', 'error');
          return;
        }
        playGame();
      },
    },
  ];

  if (profile) {
    list.push({
      group: 'Игра', icon: '💥', title: 'Краши активной сборки',
      keywords: 'crashes crash краши краш',
      hint: 'Открыть вкладку «Краши»',
      run: () => openBuildExtraTab(profile, 'crashes'),
    });
    list.push({
      group: 'Игра', icon: '💾', title: 'Бэкапы активной сборки',
      keywords: 'backups backup бэкапы бэкап',
      hint: 'Открыть вкладку «Бэкапы»',
      run: () => openBuildExtraTab(profile, 'backups'),
    });
    list.push({
      group: 'Игра', icon: '🌐', title: 'Серверы активной сборки',
      keywords: 'servers server серверы сервер',
      hint: 'Открыть вкладку «Серверы»',
      run: () => openBuildExtraTab(profile, 'servers'),
    });
    list.push({
      group: 'Игра', icon: '🌍', title: 'Миры активной сборки',
      keywords: 'worlds saves миры',
      hint: 'Открыть вкладку «Миры»',
      run: () => openBuildExtraTab(profile, 'worlds'),
    });
    list.push({
      group: 'Игра', icon: '📸', title: 'Скриншоты активной сборки',
      keywords: 'screenshots screenshots скриншоты',
      hint: 'Открыть вкладку «Скриншоты»',
      run: () => openBuildExtraTab(profile, 'screenshots'),
    });
    list.push({
      group: 'Игра', icon: '🧩', title: 'Моды активной сборки',
      keywords: 'mods content моды',
      hint: 'Открыть вкладку «Моды»',
      run: () => openBuildContentTab(profile, 'mods'),
    });
    list.push({
      group: 'Игра', icon: '🎨', title: 'Ресурспаки активной сборки',
      keywords: 'resourcepacks textures ресурспаки',
      hint: 'Открыть вкладку «Ресурспаки»',
      run: () => openBuildContentTab(profile, 'resourcePacks'),
    });
    list.push({
      group: 'Игра', icon: '✨', title: 'Шейдеры активной сборки',
      keywords: 'shaders шейдеры',
      hint: 'Открыть вкладку «Шейдеры»',
      run: () => openBuildContentTab(profile, 'shaders'),
    });
  }

  for (const p of profilesState.profiles || []) {
    list.push({
      group: 'Сборки', icon: '🎮',
      title: `Открыть сборку «${p.name || profileTitle(p) || p.id}»`,
      keywords: `${p.name || ''} ${profileTitle(p) || ''} ${p.id}`,
      hint: `${p.id === profilesState.activeId ? 'Активная сборка' : profileTitle(p)} · открыть экран сборки`,
      run: () => openProfileFromPalette(p.id),
    });
  }

  list.push({
    group: 'Сборки', icon: '➕', title: 'Создать новую сборку',
    keywords: 'new create profile добавить сборка',
    hint: 'Открыть окно создания сборки',
    run: () => $('newProfileBtn').click(),
  });
  list.push({
    group: 'Инструменты', icon: '👤', title: 'Аккаунт и вход',
    keywords: 'account login ely microsoft аккаунт вход',
    hint: 'Открыть окно аккаунта',
    run: () => openAccountModal(),
  });
  list.push({
    group: 'Инструменты', icon: '📜', title: 'Окно логов',
    keywords: 'logs log логи',
    hint: 'Открыть окно логов лаунчера',
    run: () => openLogsWindow(),
  });
  list.push({
    group: 'Инструменты', icon: '🔄', title: 'Обновить текущий раздел',
    keywords: 'refresh reload обновить',
    hint: 'Перечитать данные открытого раздела',
    run: () => refreshCurrentViewData(),
  });
  list.push({
    group: 'Инструменты', icon: '⬆️', title: 'Проверить обновления',
    keywords: 'update updates обновление обновления',
    hint: 'Проверить новые версии Vibauncher на GitHub Releases',
    run: () => checkForUpdates(true),
  });
  list.push({
    group: 'Оформление', icon: '🌗', title: 'Переключить тему',
    keywords: 'theme light dark тема светлая тёмная',
    hint: `Сейчас: ${THEME_LABELS[settingsState.theme] || settingsState.theme}`,
    run: async () => {
      const isDark = Theme ? Theme.resolveMode(settingsState.theme) === 'dark' : settingsState.theme === 'dark';
      const next = isDark ? 'light' : 'dark';
      if (await persistSettings({ theme: next })) {
        toast(next === 'dark' ? 'Тёмная тема включена.' : 'Светлая тема включена.');
      }
    },
  });
  list.push({
    group: 'Оформление', icon: '🖼️', title: 'Сменить обои',
    keywords: 'wallpaper background обои фон',
    hint: `Сейчас: ${WALLPAPER_LABELS[effectiveWallpaperPreset()] || 'Нет'}`,
    run: () => cycleWallpaperPreset(),
  });
  list.push({
    group: 'Оформление', icon: '📐', title: 'Компактная боковая панель',
    keywords: 'sidebar compact панель',
    hint: settingsState.compactSidebar ? 'Включена — выключить' : 'Выключена — включить',
    run: () => persistSettings({ compactSidebar: !settingsState.compactSidebar }),
  });
  list.push({
    group: 'Оформление', icon: '🪟', title: 'Сворачивание в трей при закрытии',
    keywords: 'tray close трей сворачивать',
    hint: settingsState.closeToTray ? 'Включено — выключить' : 'Выключено — включить',
    run: async () => {
      const next = !settingsState.closeToTray;
      if (await persistSettings({ closeToTray: next })) {
        toast(next ? 'Окно будет сворачиваться в трей.' : 'Окно будет закрывать лаунчер как обычно.');
      }
    },
  });
  list.push({
    group: 'Оформление', icon: '♻️', title: 'Сбросить оформление',
    keywords: 'reset appearance сброс',
    hint: 'Вернуть стандартные тему, акцент, шрифт, углы и фон',
    run: () => $('setResetAppearance').click(),
  });
  return list;
}

function updatePaletteActive() {
  const results = $('paletteResults');
  if (!results) return;
  results.querySelectorAll('.palette-item').forEach((el) => {
    const idx = Number(el.dataset.paletteIndex);
    const active = idx === paletteIndex;
    el.classList.toggle('active', active);
    el.setAttribute('aria-selected', active ? 'true' : 'false');
    if (active && el.scrollIntoView) el.scrollIntoView({ block: 'nearest' });
  });
}

function renderPalette() {
  const results = $('paletteResults');
  if (!results) return;
  const query = ($('paletteInput').value || '').trim().toLowerCase();
  const tokens = query.split(/\s+/).filter(Boolean);
  const all = paletteCommands();
  const filtered = !tokens.length
    ? all
    : all.filter((cmd) => {
        const hay = `${cmd.title} ${cmd.group} ${cmd.hint || ''} ${cmd.keywords || ''}`.toLowerCase();
        return tokens.every((tok) => hay.includes(tok));
      });
  paletteItems = filtered;
  if (!paletteItems.length) paletteIndex = 0;
  else if (paletteIndex >= paletteItems.length) paletteIndex = 0;
  if (paletteIndex < 0) paletteIndex = paletteItems.length - 1;

  results.innerHTML = '';
  if (!paletteItems.length) {
    const empty = document.createElement('div');
    empty.className = 'palette-empty muted small';
    empty.textContent = 'Ничего не найдено. Попробуйте «тема», «сборка», «обои» или «играть».';
    results.appendChild(empty);
  } else {
    let group = '';
    paletteItems.forEach((cmd, idx) => {
      if (cmd.group !== group) {
        group = cmd.group;
        const head = document.createElement('div');
        head.className = 'palette-group';
        head.textContent = group;
        results.appendChild(head);
      }
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = `palette-item${idx === paletteIndex ? ' active' : ''}`;
      btn.dataset.paletteIndex = String(idx);
      btn.setAttribute('role', 'option');
      btn.setAttribute('aria-selected', idx === paletteIndex ? 'true' : 'false');
      const icon = document.createElement('span');
      icon.className = 'palette-item-icon';
      icon.textContent = cmd.icon || '•';
      btn.appendChild(icon);
      const textWrap = document.createElement('span');
      textWrap.className = 'palette-item-text';
      const title = document.createElement('strong');
      title.textContent = cmd.title;
      textWrap.appendChild(title);
      if (cmd.hint) {
        const hint = document.createElement('span');
        hint.className = 'palette-item-hint muted small';
        hint.textContent = cmd.hint;
        textWrap.appendChild(hint);
      }
      btn.appendChild(textWrap);
      btn.addEventListener('mousemove', () => {
        if (paletteIndex !== idx) {
          paletteIndex = idx;
          updatePaletteActive();
        }
      });
      btn.addEventListener('click', () => runPaletteItem(idx));
      results.appendChild(btn);
    });
  }
  if ($('paletteHint')) {
    $('paletteHint').textContent = `Команд: ${paletteItems.length} • ↑↓ выбор · Enter выполнить · Esc закрыть · Ctrl+1–4 разделы · Ctrl+N сборка`;
  }
  updatePaletteActive();
}

function openCommandPalette() {
  const modal = $('commandPalette');
  if (!modal) return;
  paletteReturnFocus = document.activeElement;
  paletteIndex = 0;
  if ($('paletteInput')) $('paletteInput').value = '';
  modal.hidden = false;
  navRegisterModal('commandPalette', () => openCommandPalette());
  renderPalette();
  if ($('paletteInput')) {
    $('paletteInput').focus();
    $('paletteInput').select();
  }
}

function closeCommandPalette() {
  const modal = $('commandPalette');
  if (!modal) return;
  modal.hidden = true;
  navNotifyModalClosed('commandPalette');
  paletteItems = [];
  paletteIndex = 0;
  if (paletteReturnFocus && typeof paletteReturnFocus.focus === 'function') {
    try { paletteReturnFocus.focus(); } catch (_) {}
  }
  paletteReturnFocus = null;
}

function runPaletteItem(idx) {
  const cmd = paletteItems[idx];
  if (!cmd) return;
  closeCommandPalette();
  Promise.resolve()
    .then(() => cmd.run())
    .catch((err) => toast(`Не удалось выполнить команду: ${errorText(err)}`, 'error'));
}

if ($('paletteInput')) {
  $('paletteInput').addEventListener('input', () => {
    paletteIndex = 0;
    renderPalette();
  });
  $('paletteInput').addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (paletteItems.length) {
        paletteIndex = (paletteIndex + 1) % paletteItems.length;
        updatePaletteActive();
      }
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (paletteItems.length) {
        paletteIndex = (paletteIndex - 1 + paletteItems.length) % paletteItems.length;
        updatePaletteActive();
      }
    } else if (e.key === 'Enter') {
      e.preventDefault();
      runPaletteItem(paletteIndex);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      closeCommandPalette();
    }
  });
}
if ($('commandPalette')) {
  $('commandPalette').addEventListener('mousedown', (e) => {
    if (e.target === $('commandPalette')) closeCommandPalette();
  });
}

function isEditableTarget(target) {
  if (!target || !(target instanceof Element)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName;
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';
}

document.addEventListener('keydown', (e) => {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
  const key = String(e.key || '').toLowerCase();

  // Ctrl+K — command palette (works even while typing).
  if (e.code === 'KeyK' || key === 'k') {
    e.preventDefault();
    const palette = $('commandPalette');
    if (palette && !palette.hidden) {
      closeCommandPalette();
      return;
    }
    const blockedPalette = [
      'dialogModal', 'profileModal', 'accountModal', 'versionsModal',
      'buildChooserModal', 'tileCustomizeModal', 'logModal', 'onboardingModal',
      'modpackWizard',
    ];
    if (blockedPalette.some((id) => $(id) && !$(id).hidden)) return;
    openCommandPalette();
    return;
  }

  // Remaining hotkeys: ignore when a modal/palette is open or the user types.
  const paletteOpen = $('commandPalette') && !$('commandPalette').hidden;
  const anyModalOpen = [
    'dialogModal', 'profileModal', 'accountModal', 'versionsModal',
    'buildChooserModal', 'tileCustomizeModal', 'logModal', 'onboardingModal',
    'modpackWizard',
  ].some((id) => $(id) && !$(id).hidden);
  if (paletteOpen || anyModalOpen || isEditableTarget(e.target)) return;

  if (e.code === 'Digit1' || e.code === 'Numpad1') {
    e.preventDefault();
    setView('builds');
  } else if (e.code === 'Digit2' || e.code === 'Numpad2') {
    e.preventDefault();
    openGlobalContent();
  } else if (e.code === 'Digit3' || e.code === 'Numpad3') {
    e.preventDefault();
    setView('stats');
  } else if (e.code === 'Digit4' || e.code === 'Numpad4') {
    e.preventDefault();
    setView('settings');
  } else if (e.code === 'KeyN' || key === 'n') {
    e.preventDefault();
    setView('builds');
    openEditor(null, {});
  } else if (e.code === 'Comma' || key === ',') {
    e.preventDefault();
    setView('settings');
  }
});

// --- First-run onboarding wizard -------------------------------------------

const ONBOARDING_STEPS = 4;
const onboardingState = { step: 0, open: false };

function onboardingP(text, className) {
  const p = document.createElement('p');
  p.className = className || 'muted small';
  p.textContent = text;
  return p;
}

function onboardingStepContent(step) {
  const box = $('onboardingContent');
  if (!box) return;
  box.innerHTML = '';

  if (step === 0) {
    const list = document.createElement('div');
    list.className = 'onboarding-feature-list';
    const rows = [
      ['🧩', 'Сборки', 'Fabric, Forge, NeoForge, Quilt, OptiFine и ванилла — у каждой сборки своя папка и настройки'],
      ['🛒', 'Контент', 'Моды, ресурспаки, шейдеры и модпаки с Modrinth и CurseForge'],
      ['🛡️', 'Порядок', 'Краши, резервные копии, проверка файлов, статистика и системный трей'],
      ['🎨', 'Оформление', 'Material You, темы, шрифты, акценты и обои окна'],
    ];
    for (const [icon, title, text] of rows) {
      const row = document.createElement('div');
      row.className = 'onboarding-feature';
      const ic = document.createElement('span');
      ic.className = 'onboarding-feature-icon';
      ic.textContent = icon;
      row.appendChild(ic);
      const wrap = document.createElement('span');
      wrap.className = 'onboarding-feature-text';
      const strong = document.createElement('strong');
      strong.textContent = title;
      const small = document.createElement('span');
      small.className = 'muted small';
      small.textContent = text;
      wrap.appendChild(strong);
      wrap.appendChild(small);
      row.appendChild(wrap);
      list.appendChild(row);
    }
    box.appendChild(list);
    box.appendChild(onboardingP('Нажмите «Далее» для быстрой настройки или «Пропустить», чтобы сразу перейти к сборкам.'));
    return;
  }

  if (step === 1) {
    const themeBlock = document.createElement('div');
    themeBlock.className = 'onboarding-block';
    const label = document.createElement('span');
    label.className = 'field-label';
    label.textContent = 'Тема';
    themeBlock.appendChild(label);
    const themeRow = document.createElement('div');
    themeRow.className = 'onboarding-choice-row';
    for (const [value, text] of [
      ['light', 'Светлая'],
      ['dark', 'Тёмная'],
      ['system', 'Как в системе'],
      ['nothing', '● Nothing'],
    ]) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = `btn small ${settingsState.theme === value ? 'primary' : 'tonal'}`;
      btn.textContent = text;
      btn.addEventListener('click', async () => {
        await persistSettings({ theme: value });
        renderOnboarding();
      });
      themeRow.appendChild(btn);
    }
    themeBlock.appendChild(themeRow);
    box.appendChild(themeBlock);

    const accentBlock = document.createElement('div');
    accentBlock.className = 'onboarding-block';
    const accentLabel = document.createElement('span');
    accentLabel.className = 'field-label';
    accentLabel.textContent = 'Акцентный цвет';
    accentBlock.appendChild(accentLabel);
    const accentRow = document.createElement('div');
    accentRow.className = 'onboarding-choice-row';
    const presets = (Theme && Theme.ACCENT_PRESETS) || [settingsDefaults.accent];
    for (const color of presets) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = `onboarding-accent${settingsState.accent === color ? ' active' : ''}`;
      btn.style.background = color;
      btn.title = color;
      btn.setAttribute('aria-label', `Акцент ${color}`);
      btn.setAttribute('aria-pressed', settingsState.accent === color ? 'true' : 'false');
      btn.addEventListener('click', async () => {
        await persistSettings({ accent: color });
        renderOnboarding();
      });
      accentRow.appendChild(btn);
    }
    accentBlock.appendChild(accentRow);
    box.appendChild(accentBlock);

    const wallBlock = document.createElement('div');
    wallBlock.className = 'onboarding-block';
    const wallLabel = document.createElement('span');
    wallLabel.className = 'field-label';
    wallLabel.textContent = 'Обои окна';
    wallBlock.appendChild(wallLabel);
    const wallRow = document.createElement('div');
    wallRow.className = 'onboarding-choice-row';
    const activeWall = effectiveWallpaperPreset();
    for (const key of ['none', 'aurora', 'sunset', 'ocean', 'forest', 'midnight']) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = `btn small ${activeWall === key ? 'primary' : 'tonal'}`;
      btn.textContent = WALLPAPER_LABELS[key] || key;
      btn.addEventListener('click', async () => {
        await persistSettings({ backgroundPreset: key });
        renderOnboarding();
      });
      wallRow.appendChild(btn);
    }
    wallBlock.appendChild(wallRow);
    box.appendChild(wallBlock);

    box.appendChild(onboardingP('Всё это можно изменить позже в «Настройках».'));
    return;
  }

  if (step === 2) {
    const accText = $('settingsAccount') ? $('settingsAccount').textContent : '';
    box.appendChild(onboardingP(
      'Для игры по сети войдите через Ely.by или Microsoft. Для одиночной игры достаточно офлайн-ника — его можно указать в окне аккаунта.',
      'small onboarding-account-text'
    ));
    const row = document.createElement('div');
    row.className = 'onboarding-choice-row';
    const openBtn = document.createElement('button');
    openBtn.type = 'button';
    openBtn.className = 'btn tonal small';
    openBtn.textContent = '👤 Открыть окно аккаунта';
    openBtn.addEventListener('click', () => openAccountModal());
    row.appendChild(openBtn);
    const refreshBtn = document.createElement('button');
    refreshBtn.type = 'button';
    refreshBtn.className = 'btn ghost small';
    refreshBtn.textContent = '🔄 Обновить статус';
    refreshBtn.addEventListener('click', () => renderOnboarding());
    row.appendChild(refreshBtn);
    box.appendChild(row);
    box.appendChild(onboardingP(`Текущий аккаунт: ${accText || '—'}`, 'muted small onboarding-account-state'));
    return;
  }

  const active = activeProfile();
  if (active) {
    box.appendChild(onboardingP(
      `Активная сборка: «${active.name || 'Без названия'}» (${profileTitle(active)}). Нажмите «Начать», чтобы открыть раздел «Сборки» и запустить игру.`,
      'small onboarding-ready-text'
    ));
  } else {
    box.appendChild(onboardingP(
      'Сборок пока нет. Создайте первую — выберите версию Minecraft и загрузчик, остальное лаунчер скачает сам.',
      'small onboarding-ready-text'
    ));
    const row = document.createElement('div');
    row.className = 'onboarding-choice-row';
    const createBtn = document.createElement('button');
    createBtn.type = 'button';
    createBtn.className = 'btn primary small';
    createBtn.textContent = '➕ Создать первую сборку';
    createBtn.addEventListener('click', async () => {
      await finishOnboarding();
      $('newProfileBtn').click();
    });
    row.appendChild(createBtn);
    box.appendChild(row);
  }
}

function renderOnboarding() {
  const modal = $('onboardingModal');
  if (!modal || modal.hidden) return;
  const step = Math.max(0, Math.min(ONBOARDING_STEPS - 1, onboardingState.step));
  onboardingState.step = step;
  const titles = [
    'Добро пожаловать в Vibauncher',
    'Настроим оформление',
    'Аккаунт и вход',
    'Всё готово',
  ];
  const texts = [
    `Лаунчер Minecraft Java Edition на Rust и Tauri. Версия ${($('versionTag') && $('versionTag').textContent) || 'Vibauncher'}: сборки, контент, порядок и Material You.`,
    'Выберите тему, акцент и обои — интерфейс сразу покажет результат.',
    'Один аккаунт для запуска игры. Можно сменить или добавить другой в любой момент.',
    activeProfile() ? 'Проверьте активную сборку и начинайте играть.' : 'Остался последний шаг — создать первую сборку.',
  ];
  if ($('onboardingTitle')) $('onboardingTitle').textContent = titles[step];
  if ($('onboardingText')) $('onboardingText').textContent = texts[step];

  const dots = $('onboardingDots');
  if (dots) {
    dots.innerHTML = '';
    for (let i = 0; i < ONBOARDING_STEPS; i += 1) {
      const dot = document.createElement('span');
      dot.className = `onboarding-dot${i === step ? ' active' : ''}${i < step ? ' done' : ''}`;
      dots.appendChild(dot);
    }
  }
  if ($('onboardingBackBtn')) {
    $('onboardingBackBtn').hidden = step === 0;
    $('onboardingBackBtn').textContent = 'Назад';
  }
  if ($('onboardingSkipBtn')) {
    $('onboardingSkipBtn').textContent = step === ONBOARDING_STEPS - 1 ? 'Закрыть' : 'Пропустить';
  }
  if ($('onboardingNextBtn')) {
    $('onboardingNextBtn').textContent = step === ONBOARDING_STEPS - 1 ? 'Начать' : 'Далее';
  }
  const mark = $('onboardingMark');
  if (mark) mark.className = `onboarding-mark onboarding-mark-step-${step}`;
  onboardingStepContent(step);
}

function openOnboarding() {
  const modal = $('onboardingModal');
  if (!modal) return;
  onboardingState.step = 0;
  onboardingState.open = true;
  modal.hidden = false;
  navRegisterModal('onboardingModal', () => openOnboarding());
  renderOnboarding();
  if ($('onboardingNextBtn')) {
    try { $('onboardingNextBtn').focus(); } catch (_) {}
  }
}

async function finishOnboarding() {
  const wasOpen = onboardingState.open;
  onboardingState.open = false;
  const modal = $('onboardingModal');
  if (modal && !modal.hidden) navNotifyModalClosed('onboardingModal');
  if (modal) modal.hidden = true;
  if (wasOpen && !settingsState.onboarded) {
    await persistSettings({ onboarded: true });
  }
}

if ($('onboardingNextBtn')) {
  $('onboardingNextBtn').addEventListener('click', () => {
    if (onboardingState.step < ONBOARDING_STEPS - 1) {
      onboardingState.step += 1;
      renderOnboarding();
    } else {
      finishOnboarding();
      if (currentView !== 'builds') setView('builds');
    }
  });
}
if ($('onboardingBackBtn')) {
  $('onboardingBackBtn').addEventListener('click', () => {
    if (onboardingState.step > 0) {
      onboardingState.step -= 1;
      renderOnboarding();
    }
  });
}
if ($('onboardingSkipBtn')) {
  $('onboardingSkipBtn').addEventListener('click', () => finishOnboarding());
}
if ($('onboardingModal')) {
  $('onboardingModal').addEventListener('mousedown', (e) => {
    if (e.target === $('onboardingModal')) finishOnboarding();
  });
}
if ($('showOnboardingBtn')) {
  $('showOnboardingBtn').addEventListener('click', () => openOnboarding());
}

// ---------------------------------------------------------------------------
// Stage 6: auto-update (GitHub Releases via tauri-plugin-updater)
// ---------------------------------------------------------------------------
const updateState = {
  busy: false,
  installing: false,
  available: null,
  lastCheckedAt: 0,
  dismissedVersion: null,
};
let updateProgressUnlisten = null;

function updateCurrentVersionText() {
  const tag = $('versionTag') && $('versionTag').textContent;
  if (tag) return String(tag).trim().replace(/^v/i, '');
  return '0.12.0';
}

function setUpdateStatus(kind, text) {
  if ($('updateStatusDot')) $('updateStatusDot').className = `update-status-dot${kind ? ` ${kind}` : ''}`;
  if ($('updateStatusText')) $('updateStatusText').textContent = text || '';
}

function renderUpdateBanner() {
  const banner = $('updateBanner');
  if (!banner) return;
  const info = updateState.available;
  const show = !!(info && (updateState.installing || updateState.dismissedVersion !== info.version));
  banner.hidden = !show;
  if (!show) return;
  if ($('updateBannerTitle')) {
    $('updateBannerTitle').textContent = updateState.installing
      ? 'Обновление Vibauncher…'
      : `Доступно обновление ${info.version}`;
  }
  if ($('updateBannerText')) {
    $('updateBannerText').textContent = updateState.installing
      ? 'Скачиваем и устанавливаем — лаунчер перезапустится автоматически'
      : `У вас ${info.currentVersion || updateCurrentVersionText()} · версия ${info.version} уже опубликована`;
  }
  if ($('updateBannerInstallBtn')) {
    $('updateBannerInstallBtn').hidden = updateState.installing;
    $('updateBannerInstallBtn').disabled = updateState.installing;
  }
  if ($('updateBannerDismissBtn')) $('updateBannerDismissBtn').hidden = updateState.installing;
}

function renderUpdateCard() {
  if ($('updateCurrentVersion')) $('updateCurrentVersion').textContent = updateCurrentVersionText();
  const info = updateState.available;
  if ($('updateLatestVersion')) $('updateLatestVersion').textContent = info ? info.version : '—';
  if ($('checkUpdatesBtn')) $('checkUpdatesBtn').disabled = updateState.busy || updateState.installing;
  if ($('installUpdateBtn')) {
    $('installUpdateBtn').hidden = !info || updateState.installing;
    $('installUpdateBtn').disabled = updateState.installing;
  }
  const notes = info && String(info.notes || '').trim();
  if ($('updateNotes')) {
    $('updateNotes').hidden = !notes;
    if (notes && $('updateNotesText')) $('updateNotesText').textContent = notes;
  }
  renderUpdateBanner();
}

async function checkForUpdates(manual = false) {
  if (updateState.busy || updateState.installing) return;
  updateState.busy = true;
  if (manual) {
    setUpdateStatus('checking', 'Проверяем обновления на GitHub…');
    renderUpdateCard();
  }
  try {
    const info = (await invoke('check_for_update')) || null;
    updateState.lastCheckedAt = Date.now();
    updateState.available = info;
    if (info) {
      if (updateState.dismissedVersion && updateState.dismissedVersion !== info.version) {
        updateState.dismissedVersion = null;
      }
      setUpdateStatus('available', `Доступно обновление ${info.version}`);
      if (manual) toast(`Доступно обновление ${info.version}.`, 'success');
    } else {
      setUpdateStatus('ok', 'Установлена последняя версия');
      if (manual) toast('Установлена последняя версия.');
    }
  } catch (err) {
    setUpdateStatus('error', manual ? 'Не удалось проверить обновления' : 'Проверка обновлений не удалась');
    if (manual) toast(`Не удалось проверить обновления: ${errorText(err)}`, 'error');
  } finally {
    updateState.busy = false;
    renderUpdateCard();
  }
}

async function installUpdate() {
  if (updateState.installing) return;
  updateState.installing = true;
  updateState.busy = false;
  if ($('updateProgressWrap')) {
    $('updateProgressWrap').hidden = false;
    $('updateProgressWrap').classList.add('indeterminate');
    $('updateProgressWrap').classList.remove('installing');
  }
  if ($('updateProgressFill')) $('updateProgressFill').style.width = '0%';
  if ($('updateProgressLabel')) $('updateProgressLabel').textContent = 'Подготовка загрузки…';
  setUpdateStatus('available', 'Загрузка обновления…');
  renderUpdateCard();
  try {
    await invoke('install_update');
    if (updateState.installing) {
      setUpdateStatus('available', 'Обновление установлено — перезапускаем…');
      renderUpdateCard();
    }
  } catch (err) {
    updateState.installing = false;
    if ($('updateProgressWrap')) {
      $('updateProgressWrap').hidden = true;
      $('updateProgressWrap').classList.remove('indeterminate', 'installing');
    }
    setUpdateStatus('error', 'Не удалось установить обновление');
    renderUpdateCard();
    toast(`Не удалось установить обновление: ${errorText(err)}`, 'error');
  }
}

if (typeof listen === 'function') {
  listen('update:progress', (event) => {
    if (!updateState.installing) return;
    const wrap = $('updateProgressWrap');
    if (!wrap) return;
    const p = (event && event.payload) || {};
    wrap.hidden = false;
    if (p.stage === 'installing') {
      wrap.classList.remove('indeterminate');
      wrap.classList.add('installing');
      if ($('updateProgressFill')) $('updateProgressFill').style.width = '100%';
      if ($('updateProgressLabel')) $('updateProgressLabel').textContent = 'Устанавливаем обновление…';
      setUpdateStatus('available', 'Установка обновления…');
      renderUpdateBanner();
      return;
    }
    const downloaded = Math.max(0, Number(p.downloaded) || 0);
    const total = p.total == null ? null : Math.max(0, Number(p.total) || 0);
    const percent = p.percent == null
      ? null
      : Math.max(0, Math.min(100, Math.round(Number(p.percent) || 0)));
    if (percent == null) {
      wrap.classList.add('indeterminate');
    } else {
      wrap.classList.remove('indeterminate');
      if ($('updateProgressFill')) $('updateProgressFill').style.width = `${percent}%`;
    }
    if ($('updateProgressLabel')) {
      const parts = [];
      if (total > 0) {
        parts.push(`Скачано ${formatBytes(downloaded) || '0 Б'} из ${formatBytes(total)}`);
      } else {
        parts.push(`Скачано ${formatBytes(downloaded) || '0 Б'}`);
      }
      if (percent != null) parts.push(`${percent}%`);
      $('updateProgressLabel').textContent = parts.join(' · ');
    }
  }).then((unlisten) => {
    updateProgressUnlisten = typeof unlisten === 'function' ? unlisten : null;
  }).catch(() => {});
}

if ($('checkUpdatesBtn')) {
  $('checkUpdatesBtn').addEventListener('click', () => checkForUpdates(true));
}
if ($('installUpdateBtn')) {
  $('installUpdateBtn').addEventListener('click', () => installUpdate());
}
if ($('updateBannerInstallBtn')) {
  $('updateBannerInstallBtn').addEventListener('click', () => installUpdate());
}
if ($('updateBannerDismissBtn')) {
  $('updateBannerDismissBtn').addEventListener('click', () => {
    if (updateState.available) updateState.dismissedVersion = updateState.available.version;
    renderUpdateBanner();
  });
}

renderUpdateCard();
setTimeout(() => {
  if (!updateState.installing) checkForUpdates(false);
}, 3500);

// ---------------------------------------------------------------------------
// Global modal behaviour
// ---------------------------------------------------------------------------
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  if ($('commandPalette') && !$('commandPalette').hidden) {
    closeCommandPalette();
  } else if (!$('dialogModal').hidden) {
    closeDialog($('dialogInput').hidden ? false : null);
  } else if ($('logModal') && !$('logModal').hidden) {
    closeLogModal();
  } else if ($('tileCustomizeModal') && !$('tileCustomizeModal').hidden) {
    closeTileCustomize();
  } else if (!$('buildChooserModal').hidden) {
    closeBuildChooser();
  } else if ($('accountModal') && !$('accountModal').hidden) {
    closeAccountModal();
  } else if (!$('buildContextMenu').hidden) {
    closeBuildContextMenu();
  } else if (!$('versionsModal').hidden) {
    closeVersionsModal();
  } else if (!$('profileModal').hidden) {
    closeEditor();
  } else if ($('modpackWizard') && !$('modpackWizard').hidden) {
    closeModpackWizard();
  } else if ($('onboardingModal') && !$('onboardingModal').hidden) {
    finishOnboarding();
  }
});

document.addEventListener('mousedown', (e) => {
  const menu = $('buildContextMenu');
  if (menu && !menu.hidden && !menu.contains(e.target)) closeBuildContextMenu();
});
window.addEventListener('blur', closeBuildContextMenu);
window.addEventListener('resize', closeBuildContextMenu);
document.addEventListener('scroll', closeBuildContextMenu, true);

$('profileModal').addEventListener('mousedown', (e) => {
  if (e.target === $('profileModal')) closeEditor();
});

$('versionsModal').addEventListener('mousedown', (e) => {
  if (e.target === $('versionsModal')) closeVersionsModal();
});

// ---------------------------------------------------------------------------
// Init
// ---------------------------------------------------------------------------
// Launcher version is taken from the bundled app (tauri.conf.json / Cargo.toml),
// so it changes together with the app version instead of being hardcoded in UI.
async function applyAppVersion() {
  let version = '';
  try {
    const appApi = window.__TAURI__ && window.__TAURI__.app;
    if (appApi && typeof appApi.getVersion === 'function') {
      version = await appApi.getVersion();
    }
  } catch (_) {}
  version = String(version || '0.12.0').trim().replace(/^v/i, '');
  if (!version) version = '0.12.0';
  const tag = $('versionTag');
  if (tag) tag.textContent = `v${version}`;
}

(async function init() {
  await Promise.allSettled([loadVersions(false), loadSettings(), applyAppVersion()]);
  await loadProfiles();
  renderContentChrome();
  // «Играть» removed as a tab: every launch starts in «Сборки», even if an old
  // vibauncher.view value (e.g. "home") is still persisted in localStorage.
  setView('builds');
  setupBuildDragDrop();
  refreshSession();
  refreshJavaForProfile(true);
  if (!settingsState.onboarded) openOnboarding();
  invoke('get_game_status')
    .then((status) => {
      gameRunning = !!(status && status.running);
      runningProfileId = gameRunning
        ? runningProfileId || profilesState.activeId || null
        : null;
      renderBuildsView();
      if (gameRunning) startLanPortPolling(runningProfileId);
    })
    .catch(() => {});
})();
