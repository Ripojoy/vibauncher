/* Vibauncher — Material You appearance engine (shared by the main and logs windows). */
(function () {
  'use strict';

  const DEFAULTS = Object.freeze({
    showLogsOnLaunch: false,
    theme: 'light',
    accent: '#6750a4',
    highContrast: false,
    cornerRadius: 20,
    fontScale: 1,
    compactDensity: false,
    animations: true,
    backgroundStyle: 'tonal',
    compactSidebar: false,
    fontFamily: 'system',
    showSnapshots: false,
    elybySkins: true,
    closeToTray: true,
    onboarded: false,
    backgroundPreset: 'none',
    backgroundDim: 18,
    backgroundBlur: 0,
    autoBackupBeforeLaunch: false,
    autoBackupScope: 'light',
    backupKeep: 5,
    compatCheckBeforeLaunch: false,
    gameDir: '',
  });

  const BACKGROUND_PRESETS = Object.freeze([
    'none', 'aurora', 'sunset', 'ocean', 'forest', 'midnight', 'custom',
  ]);
  const BG_IMAGE_KEY = 'vibauncher.bgImage';

  const FONT_STACKS = Object.freeze({
    system: '"Segoe UI", "SF Pro Text", Roboto, "Helvetica Neue", Arial, sans-serif',
    nothing: '"Ndot55", "Ndot 55", "Viba Handjet", "Viba Press Start", "Segoe UI", sans-serif',
    nothing57: '"Ndot57", "Ndot 57", "Viba Handjet", "Viba Press Start", "Segoe UI", sans-serif',
    rubik: '"Viba Rubik", "Segoe UI", sans-serif',
    jetbrains: '"Viba JetBrains Mono", "Cascadia Mono", Consolas, monospace',
    pixel: '"Viba Press Start", "Segoe UI", monospace',
    doto: '"Viba Doto", "Ndot55", "Segoe UI", sans-serif',
    serif: 'Georgia, "Times New Roman", serif',
    mono: '"Cascadia Mono", Consolas, "Courier New", monospace',
  });

  const STORAGE_KEY = 'vibauncher.settings';
  const LEGACY_THEME_KEY = 'vibauncher.theme';
  const ACCENT_PRESETS = [
    '#6750a4',
    '#0b57d0',
    '#006a6a',
    '#3f6832',
    '#8b5000',
    '#c62828',
    '#7d5260',
    '#455a64',
  ];

  const clamp = (v, min, max) => Math.min(max, Math.max(min, v));
  const round = (v, digits = 0) => {
    const k = 10 ** digits;
    return Math.round(v * k) / k;
  };

  function isHexColor(value) {
    return typeof value === 'string' && /^#[0-9a-fA-F]{6}$/.test(value.trim());
  }

  function normalize(input) {
    const s = { ...DEFAULTS, ...(input && typeof input === 'object' ? input : {}) };
    const theme = String(s.theme || 'light').trim().toLowerCase();
    s.theme = ['light', 'dark', 'system', 'nothing'].includes(theme) ? theme : 'light';
    const font = String(s.fontFamily || 'system').trim().toLowerCase();
    s.fontFamily = Object.prototype.hasOwnProperty.call(FONT_STACKS, font) ? font : 'system';
    s.accent = isHexColor(s.accent) ? s.accent.trim().toLowerCase() : DEFAULTS.accent;
    // Migrate the old preset red (which used to drift toward coral in dark mode).
    if (s.accent === '#b3261e') s.accent = '#c62828';
    s.highContrast = !!s.highContrast;
    s.compactDensity = !!s.compactDensity;
    s.animations = s.animations !== false;
    s.compactSidebar = !!s.compactSidebar;
    s.showLogsOnLaunch = !!s.showLogsOnLaunch;
    s.showSnapshots = !!s.showSnapshots;
    s.elybySkins = s.elybySkins !== false;
    s.closeToTray = s.closeToTray !== false;
    s.onboarded = !!s.onboarded;
    const preset = String(s.backgroundPreset || 'none').trim().toLowerCase();
    s.backgroundPreset = BACKGROUND_PRESETS.includes(preset) ? preset : 'none';
    s.backgroundDim = clamp(Math.round(Number(s.backgroundDim) || 0), 0, 80);
    s.backgroundBlur = clamp(Math.round(Number(s.backgroundBlur) || 0), 0, 24);
    s.autoBackupBeforeLaunch = !!s.autoBackupBeforeLaunch;
    s.compatCheckBeforeLaunch = !!s.compatCheckBeforeLaunch;
    const autoScope = String(s.autoBackupScope || 'light').trim().toLowerCase();
    s.autoBackupScope = autoScope === 'full' ? 'full' : 'light';
    let keep = Number(s.backupKeep);
    if (!Number.isFinite(keep)) keep = DEFAULTS.backupKeep;
    s.backupKeep = clamp(Math.round(keep), 1, 20);
    s.gameDir = typeof s.gameDir === 'string' ? s.gameDir.trim() : '';
    let radius = Number(s.cornerRadius);
    if (!Number.isFinite(radius)) radius = DEFAULTS.cornerRadius;
    s.cornerRadius = clamp(Math.round(radius), 0, 28);
    let scale = Number(s.fontScale);
    if (!Number.isFinite(scale)) scale = DEFAULTS.fontScale;
    s.fontScale = round(clamp(scale, 0.85, 1.25), 2);
    const bg = String(s.backgroundStyle || 'tonal').trim().toLowerCase();
    s.backgroundStyle = ['tonal', 'gradient', 'plain'].includes(bg) ? bg : 'tonal';
    return s;
  }

  // -------------------------------------------------------------------------
  // Color helpers
  // -------------------------------------------------------------------------
  function hexToRgb(hex) {
    const h = hex.replace('#', '');
    return [
      parseInt(h.slice(0, 2), 16),
      parseInt(h.slice(2, 4), 16),
      parseInt(h.slice(4, 6), 16),
    ];
  }

  function rgbToHsl([r, g, b]) {
    r /= 255;
    g /= 255;
    b /= 255;
    const max = Math.max(r, g, b);
    const min = Math.min(r, g, b);
    const l = (max + min) / 2;
    if (max === min) return [0, 0, l * 100];
    const d = max - min;
    const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
    let h;
    if (max === r) h = (g - b) / d + (g < b ? 6 : 0);
    else if (max === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    return [h * 60, s * 100, l * 100];
  }

  function hsl(h, s, l) {
    h = ((h % 360) + 360) % 360;
    s = clamp(s, 0, 100);
    l = clamp(l, 0, 100);
    return `hsl(${round(h, 1)} ${round(s, 1)}% ${round(l, 1)}%)`;
  }

  function luminance([r, g, b]) {
    const lin = (c) => {
      const x = c / 255;
      return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  }

  function onColor(bgRgb) {
    return luminance(bgRgb) > 0.42 ? '#14110c' : '#ffffff';
  }

  function contrastRatio(a, b) {
    const la = luminance(a);
    const lb = luminance(b);
    const hi = Math.max(la, lb);
    const lo = Math.min(la, lb);
    return (hi + 0.05) / (lo + 0.05);
  }

  // We need actual rgb for contrast decisions: convert an HSL triple to rgb.
  function hslToRgb(h, s, l) {
    h = ((h % 360) + 360) % 360;
    s = clamp(s, 0, 100) / 100;
    l = clamp(l, 0, 100) / 100;
    const c = (1 - Math.abs(2 * l - 1)) * s;
    const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
    const m = l - c / 2;
    let r = 0;
    let g = 0;
    let b = 0;
    if (h < 60) [r, g, b] = [c, x, 0];
    else if (h < 120) [r, g, b] = [x, c, 0];
    else if (h < 180) [r, g, b] = [0, c, x];
    else if (h < 240) [r, g, b] = [0, x, c];
    else if (h < 300) [r, g, b] = [x, 0, c];
    else [r, g, b] = [c, 0, x];
    return [Math.round((r + m) * 255), Math.round((g + m) * 255), Math.round((b + m) * 255)];
  }

  function buildPalette(accent, mode, highContrast) {
    const rgb = hexToRgb(accent);
    let [h, s, l] = rgbToHsl(rgb);
    if (s < 12) s = 12; // keep tinted surfaces even for grey accents
    const dark = mode === 'dark';
    const hc = highContrast;

    // Primary tone tuned for readability in the active mode. Saturated accents
    // (especially red) must keep their hue: in dark mode we only lift lightness
    // as far as contrast requires instead of blindly pastelizing them.
    const pS = clamp(s, 42, 92);
    const surfS = dark ? clamp(s * 0.22, 10, 20) : clamp(s * 0.3, 12, 34);
    let pL;
    if (dark) {
      const surfL = hc ? 8 : 7;
      const surfRgb = hslToRgb(h, surfS, surfL);
      pL = clamp(l, 48, 62);
      const minRatio = hc ? 7 : 4.5;
      let guard = 0;
      while (guard < 16 && pL < 72 && contrastRatio(hslToRgb(h, pS, pL), surfRgb) < minRatio) {
        pL = Math.min(72, pL + 2);
        guard += 1;
      }
    } else {
      pL = clamp(l, 26, 44);
    }
    const primaryRgb = hslToRgb(h, pS, pL);

    const contHue = (h + 55) % 360;
    const secHue = (h + 12) % 360;

    const c = {};
    c.primary = hsl(h, pS, pL);
    c.onPrimary = onColor(primaryRgb);
    c.primaryContainer = dark ? hsl(h, clamp(s * 0.62, 35, 70), hc ? 34 : 30) : hsl(h, clamp(s * 0.66, 35, 80), hc ? 86 : 90);
    c.onPrimaryContainer = dark ? hsl(h, clamp(s * 0.7, 30, 80), hc ? 96 : 92) : hsl(h, clamp(s * 0.7, 35, 85), 12);
    c.secondary = hsl(secHue, clamp(s * 0.5, 22, 60), dark ? 76 : 38);
    c.onSecondary = onColor(hslToRgb(secHue, clamp(s * 0.5, 22, 60), dark ? 76 : 38));
    c.secondaryContainer = dark ? hsl(secHue, clamp(s * 0.42, 18, 50), 28) : hsl(secHue, clamp(s * 0.46, 18, 55), 90);
    c.onSecondaryContainer = dark ? hsl(secHue, clamp(s * 0.45, 18, 55), 93) : hsl(secHue, clamp(s * 0.45, 18, 55), 14);
    c.tertiary = hsl(contHue, clamp(s * 0.7, 32, 75), dark ? 78 : 38);
    c.tertiaryContainer = dark ? hsl(contHue, clamp(s * 0.55, 25, 60), 30) : hsl(contHue, clamp(s * 0.6, 25, 65), 90);
    c.onTertiaryContainer = dark ? hsl(contHue, clamp(s * 0.55, 25, 60), 94) : hsl(contHue, clamp(s * 0.6, 25, 65), 14);

    if (dark) {
      c.surface = hsl(h, surfS, hc ? 8 : 7);
      c.surfaceDim = hsl(h, surfS, 4);
      c.surfaceBright = hsl(h, surfS, 20);
      c.surfaceLowest = hsl(h, surfS, 4);
      c.surfaceLow = hsl(h, surfS, 11);
      c.surfaceContainer = hsl(h, surfS, 13);
      c.surfaceHigh = hsl(h, surfS, 17);
      c.surfaceHighest = hsl(h, surfS, 21);
      c.onSurface = hsl(h, clamp(s * 0.25, 10, 25), hc ? 99 : 93);
      c.onSurfaceVariant = hsl(h, clamp(s * 0.25, 10, 26), hc ? 90 : 78);
      c.outline = hsl(h, clamp(s * 0.25, 10, 28), hc ? 82 : 60);
      c.outlineVariant = hsl(h, clamp(s * 0.22, 8, 24), hc ? 55 : 30);
      c.inverseSurface = hsl(h, surfS, 90);
      c.inverseOnSurface = hsl(h, surfS, 12);
      c.error = hsl(6, 88, 80);
      c.onError = hsl(4, 75, 14);
      c.errorContainer = hsl(4, 45, 30);
      c.onErrorContainer = hsl(6, 100, 92);
      c.success = hsl(142, 55, 74);
      c.successContainer = hsl(142, 32, 24);
      c.onSuccessContainer = hsl(140, 55, 90);
      c.warning = hsl(42, 92, 76);
      c.warningContainer = hsl(40, 38, 26);
      c.onWarningContainer = hsl(42, 90, 90);
      c.shadow = 'rgba(0, 0, 0, 0.55)';
      c.scrim = 'rgba(0, 0, 0, 0.7)';
      c.stateHover = 'rgba(255, 255, 255, 0.08)';
      c.statePressed = 'rgba(255, 255, 255, 0.14)';
    } else {
      c.surface = hsl(h, surfS, hc ? 99 : 98);
      c.surfaceDim = hsl(h, surfS, 90);
      c.surfaceBright = hsl(h, surfS, 100);
      c.surfaceLowest = hsl(h, surfS, 100);
      c.surfaceLow = hsl(h, surfS, 96);
      c.surfaceContainer = hsl(h, surfS, 94);
      c.surfaceHigh = hsl(h, surfS, 92);
      c.surfaceHighest = hsl(h, surfS, 90);
      c.onSurface = hsl(h, clamp(s * 0.35, 14, 35), hc ? 6 : 11);
      c.onSurfaceVariant = hsl(h, clamp(s * 0.28, 12, 30), hc ? 22 : 32);
      c.outline = hsl(h, clamp(s * 0.28, 12, 30), hc ? 30 : 50);
      c.outlineVariant = hsl(h, clamp(s * 0.24, 10, 26), hc ? 62 : 82);
      c.inverseSurface = hsl(h, surfS, 18);
      c.inverseOnSurface = hsl(h, surfS, 96);
      c.error = hsl(4, 74, hc ? 36 : 42);
      c.onError = '#ffffff';
      c.errorContainer = hsl(4, 80, 92);
      c.onErrorContainer = hsl(4, 65, 18);
      c.success = hsl(142, 60, hc ? 28 : 34);
      c.successContainer = hsl(140, 55, 91);
      c.onSuccessContainer = hsl(140, 60, 15);
      c.warning = hsl(38, 88, hc ? 32 : 38);
      c.warningContainer = hsl(42, 92, 90);
      c.onWarningContainer = hsl(35, 72, 17);
      c.shadow = 'rgba(30, 22, 40, 0.16)';
      c.scrim = 'rgba(24, 18, 30, 0.4)';
      c.stateHover = 'rgba(28, 20, 40, 0.06)';
      c.statePressed = 'rgba(28, 20, 40, 0.12)';
    }

    return {
      '--md-primary': c.primary,
      '--md-on-primary': c.onPrimary,
      '--md-primary-container': c.primaryContainer,
      '--md-on-primary-container': c.onPrimaryContainer,
      '--md-secondary': c.secondary,
      '--md-on-secondary': c.onSecondary,
      '--md-secondary-container': c.secondaryContainer,
      '--md-on-secondary-container': c.onSecondaryContainer,
      '--md-tertiary': c.tertiary,
      '--md-tertiary-container': c.tertiaryContainer,
      '--md-on-tertiary-container': c.onTertiaryContainer,
      '--md-surface': c.surface,
      '--md-surface-dim': c.surfaceDim,
      '--md-surface-bright': c.surfaceBright,
      '--md-surface-lowest': c.surfaceLowest,
      '--md-surface-low': c.surfaceLow,
      '--md-surface-container': c.surfaceContainer,
      '--md-surface-high': c.surfaceHigh,
      '--md-surface-highest': c.surfaceHighest,
      '--md-on-surface': c.onSurface,
      '--md-on-surface-variant': c.onSurfaceVariant,
      '--md-outline': c.outline,
      '--md-outline-variant': c.outlineVariant,
      '--md-inverse-surface': c.inverseSurface,
      '--md-inverse-on-surface': c.inverseOnSurface,
      '--md-error': c.error,
      '--md-on-error': c.onError,
      '--md-error-container': c.errorContainer,
      '--md-on-error-container': c.onErrorContainer,
      '--md-success': c.success,
      '--md-success-container': c.successContainer,
      '--md-on-success-container': c.onSuccessContainer,
      '--md-warning': c.warning,
      '--md-warning-container': c.warningContainer,
      '--md-on-warning-container': c.onWarningContainer,
      '--md-shadow': c.shadow,
      '--md-scrim': c.scrim,
      '--md-state-hover': c.stateHover,
      '--md-state-pressed': c.statePressed,
    };
  }

  // Nothing OS-inspired monochrome palette (black / white / red accent dot).
  function buildNothingPalette(highContrast) {
    const hc = highContrast;
    const c = {
      primary: '#ffffff',
      onPrimary: '#000000',
      primaryContainer: '#1c1c1c',
      onPrimaryContainer: '#ffffff',
      secondary: '#d4d4d4',
      onSecondary: '#0a0a0a',
      secondaryContainer: '#1f1f1f',
      onSecondaryContainer: '#f2f2f2',
      tertiary: '#ff453a',
      tertiaryContainer: '#3a0d0b',
      onTertiaryContainer: '#ffd7d4',
      surface: '#000000',
      surfaceDim: '#000000',
      surfaceBright: '#1c1c1c',
      surfaceLowest: '#000000',
      surfaceLow: '#0a0a0a',
      surfaceContainer: '#111111',
      surfaceHigh: '#181818',
      surfaceHighest: '#202020',
      onSurface: '#f7f7f7',
      onSurfaceVariant: hc ? '#d6d6d6' : '#b3b3b3',
      outline: hc ? '#f0f0f0' : '#8c8c8c',
      outlineVariant: hc ? '#a8a8a8' : '#333333',
      inverseSurface: '#ededed',
      inverseOnSurface: '#111111',
      error: '#ff5b52',
      onError: '#1a0000',
      errorContainer: '#4a0f0b',
      onErrorContainer: '#ffdad6',
      success: '#45d47a',
      successContainer: '#0e2f1a',
      onSuccessContainer: '#c9ffda',
      warning: '#ffcf47',
      warningContainer: '#3a2c05',
      onWarningContainer: '#fff0c2',
      shadow: 'rgba(0, 0, 0, 0.7)',
      scrim: 'rgba(0, 0, 0, 0.75)',
      stateHover: 'rgba(255, 255, 255, 0.08)',
      statePressed: 'rgba(255, 255, 255, 0.16)',
    };
    return {
      '--md-primary': c.primary,
      '--md-on-primary': c.onPrimary,
      '--md-primary-container': c.primaryContainer,
      '--md-on-primary-container': c.onPrimaryContainer,
      '--md-secondary': c.secondary,
      '--md-on-secondary': c.onSecondary,
      '--md-secondary-container': c.secondaryContainer,
      '--md-on-secondary-container': c.onSecondaryContainer,
      '--md-tertiary': c.tertiary,
      '--md-tertiary-container': c.tertiaryContainer,
      '--md-on-tertiary-container': c.onTertiaryContainer,
      '--md-surface': c.surface,
      '--md-surface-dim': c.surfaceDim,
      '--md-surface-bright': c.surfaceBright,
      '--md-surface-lowest': c.surfaceLowest,
      '--md-surface-low': c.surfaceLow,
      '--md-surface-container': c.surfaceContainer,
      '--md-surface-high': c.surfaceHigh,
      '--md-surface-highest': c.surfaceHighest,
      '--md-on-surface': c.onSurface,
      '--md-on-surface-variant': c.onSurfaceVariant,
      '--md-outline': c.outline,
      '--md-outline-variant': c.outlineVariant,
      '--md-inverse-surface': c.inverseSurface,
      '--md-inverse-on-surface': c.inverseOnSurface,
      '--md-error': c.error,
      '--md-on-error': c.onError,
      '--md-error-container': c.errorContainer,
      '--md-on-error-container': c.onErrorContainer,
      '--md-success': c.success,
      '--md-success-container': c.successContainer,
      '--md-on-success-container': c.onSuccessContainer,
      '--md-warning': c.warning,
      '--md-warning-container': c.warningContainer,
      '--md-on-warning-container': c.onWarningContainer,
      '--md-shadow': c.shadow,
      '--md-scrim': c.scrim,
      '--md-state-hover': c.stateHover,
      '--md-state-pressed': c.statePressed,
    };
  }

  const media = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  let current = normalize(readCache());
  let hasApplied = false;

  function readCache() {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (raw) return JSON.parse(raw);
    } catch (_) {}
    try {
      const legacy = localStorage.getItem(LEGACY_THEME_KEY);
      if (legacy === 'dark' || legacy === 'light') return { theme: legacy };
    } catch (_) {}
    return null;
  }

  function resolveMode(theme) {
    if (theme === 'nothing') return 'dark';
    if (theme === 'system') return media && media.matches ? 'dark' : 'light';
    return theme === 'dark' ? 'dark' : 'light';
  }

  function readBackgroundImage() {
    try {
      const raw = localStorage.getItem(BG_IMAGE_KEY);
      if (raw && raw.startsWith('data:image/')) return raw;
    } catch (_) {}
    return '';
  }

  function applyWallpaper(s) {
    const root = document.documentElement;
    const custom = readBackgroundImage();
    const active = s.backgroundPreset === 'custom' && !custom ? 'none' : s.backgroundPreset;
    root.dataset.wallpaper = active;
    if (active === 'custom' && custom) {
      root.style.setProperty('--md-wallpaper-image', `url("${custom}")`);
    } else {
      root.style.removeProperty('--md-wallpaper-image');
    }
    root.style.setProperty('--md-wallpaper-dim', String(s.backgroundDim / 100));
    root.style.setProperty('--md-wallpaper-blur', `${s.backgroundBlur}px`);
  }

  function apply(input, opts = {}) {
    const s = normalize(input);
    current = s;
    const mode = resolveMode(s.theme);
    const nothing = s.theme === 'nothing';
    const font = nothing ? 'nothing' : s.fontFamily;
    const root = document.documentElement;
    root.dataset.theme = mode;
    root.dataset.themePref = s.theme;
    root.dataset.nothing = nothing ? 'on' : 'off';
    root.dataset.font = font;
    root.dataset.contrast = s.highContrast ? 'high' : 'normal';
    root.dataset.density = s.compactDensity ? 'compact' : 'comfortable';
    root.dataset.animations = s.animations ? 'on' : 'off';
    root.dataset.bg = s.backgroundStyle;
    root.dataset.sidebar = s.compactSidebar ? 'compact' : 'full';
    root.style.colorScheme = mode;
    root.style.setProperty('--font', FONT_STACKS[font] || FONT_STACKS.system);

    const palette = nothing
      ? buildNothingPalette(s.highContrast)
      : buildPalette(s.accent, mode, s.highContrast);
    for (const [key, value] of Object.entries(palette)) {
      root.style.setProperty(key, value);
    }
    root.style.setProperty('--md-radius', `${s.cornerRadius}px`);
    root.style.setProperty('--font-scale', String(s.fontScale));
    root.style.setProperty('--accent', 'var(--md-primary)');
    root.style.setProperty('--accent-color', s.accent);
    applyWallpaper(s);

    if (opts.persist !== false) {
      try {
        localStorage.setItem(STORAGE_KEY, JSON.stringify(s));
        localStorage.setItem(LEGACY_THEME_KEY, mode);
      } catch (_) {}
    }
    hasApplied = true;
    return { settings: s, mode };
  }

  function persist(settings) {
    return apply(settings, { persist: true });
  }

  function setBackgroundImage(dataUrl) {
    if (typeof dataUrl !== 'string' || !/^data:image\/[a-z0-9.+-]+;/i.test(dataUrl)) return false;
    try {
      localStorage.setItem(BG_IMAGE_KEY, dataUrl);
    } catch (_) {
      return false;
    }
    apply({ ...current, backgroundPreset: 'custom' }, { persist: false });
    return true;
  }

  function clearBackgroundImage() {
    try {
      localStorage.removeItem(BG_IMAGE_KEY);
    } catch (_) {}
    const next = current && current.backgroundPreset === 'custom'
      ? { ...current, backgroundPreset: 'none' }
      : current;
    apply(next, { persist: false });
  }

  if (media) {
    const onSystemChange = () => {
      if (current && current.theme === 'system') apply(current, { persist: false });
    };
    if (media.addEventListener) media.addEventListener('change', onSystemChange);
    else if (media.addListener) media.addListener(onSystemChange);
  }

  window.VibaTheme = {
    DEFAULTS,
    ACCENT_PRESETS,
    FONT_STACKS,
    BACKGROUND_PRESETS,
    BG_IMAGE_KEY,
    STORAGE_KEY,
    normalize,
    apply,
    persist,
    resolveMode,
    backgroundImage: () => readBackgroundImage(),
    setBackgroundImage,
    clearBackgroundImage,
    current: () => current,
    isApplied: () => hasApplied,
  };

  // Apply cached appearance immediately to avoid a flash before settings load.
  apply(current, { persist: false });
})();
