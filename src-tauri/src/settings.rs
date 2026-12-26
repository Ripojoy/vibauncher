use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SETTINGS_FILE_NAME: &str = "settings.json";

pub const DEFAULT_ACCENT: &str = "#6750a4";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    /// Open the separate log window as soon as a launch starts.
    /// (Crashes always open it regardless of this setting.)
    pub show_logs_on_launch: bool,
    /// UI theme: "light", "dark" or "system".
    pub theme: String,
    /// Material You source color (#rrggbb). The palette is derived from it.
    pub accent: String,
    /// Stronger outlines and contrast for surfaces/text.
    pub high_contrast: bool,
    /// Corner radius of cards and controls, in logical pixels (0..=28).
    pub corner_radius: u8,
    /// Base font scale (0.85..=1.25).
    pub font_scale: f32,
    /// Denser spacing for lists and cards.
    pub compact_density: bool,
    /// Window/control animations.
    pub animations: bool,
    /// Window background: "tonal", "gradient" or "plain".
    pub background_style: String,
    /// Collapse sidebar labels to icons only.
    pub compact_sidebar: bool,
    /// Interface font family preset: "system", "nothing", "nothing57", "rubik",
    /// "jetbrains", "pixel", "doto", "serif" or "mono".
    pub font_family: String,
    /// Include snapshots (and other non-release builds) in version lists.
    pub show_snapshots: bool,
    /// Launch the game with authlib-injector so Ely.by skins and capes work
    /// without mods (only when signed in through Ely.by).
    pub elyby_skins: bool,
    /// Custom Minecraft game folder. Empty means the default folder is used.
    pub game_dir: String,
    /// Hide the window to the system tray instead of quitting when it is closed.
    pub close_to_tray: bool,
    /// First-run onboarding wizard has been completed (or skipped).
    pub onboarded: bool,
    /// Decorative wallpaper behind the interface: "none", "aurora", "sunset",
    /// "ocean", "forest", "midnight" or "custom" (user image from localStorage).
    pub background_preset: String,
    /// Darkening overlay over the wallpaper, percent (0..=80).
    pub background_dim: u8,
    /// Wallpaper blur radius in logical pixels (0..=24).
    pub background_blur: u8,
    /// Create a backup automatically before every game launch.
    pub auto_backup_before_launch: bool,
    /// Scope of automatic backups: "light" or "full".
    pub auto_backup_scope: String,
    /// How many automatic backups to keep per build (1..=20).
    pub backup_keep: u8,
    /// Run the mod compatibility check before launching a modded build.
    #[serde(default)]
    pub compat_check_before_launch: bool,
    /// Hide the launcher window to the tray while the game is running and
    /// bring it back when the game exits.
    #[serde(default)]
    pub hide_to_tray_while_game_running: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            show_logs_on_launch: false,
            theme: "light".to_string(),
            accent: DEFAULT_ACCENT.to_string(),
            high_contrast: false,
            corner_radius: 20,
            font_scale: 1.0,
            compact_density: false,
            animations: true,
            background_style: "tonal".to_string(),
            compact_sidebar: false,
            font_family: "system".to_string(),
            show_snapshots: false,
            elyby_skins: true,
            game_dir: String::new(),
            close_to_tray: true,
            onboarded: false,
            background_preset: "none".to_string(),
            background_dim: 18,
            background_blur: 0,
            auto_backup_before_launch: false,
            auto_backup_scope: "light".to_string(),
            backup_keep: 5,
            compat_check_before_launch: false,
            hide_to_tray_while_game_running: false,
        }
    }
}

/// Wallpaper presets bundled with the app (kept in sync with theme.js / style.css).
pub const BACKGROUND_PRESETS: &[&str] = &[
    "none",
    "aurora",
    "sunset",
    "ocean",
    "forest",
    "midnight",
    "custom",
];

/// Font presets bundled with the app (kept in sync with theme.js).
pub const FONT_FAMILIES: &[&str] = &[
    "system",
    "nothing",
    "nothing57",
    "rubik",
    "jetbrains",
    "pixel",
    "doto",
    "serif",
    "mono",
];

pub fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SETTINGS_FILE_NAME)
}

fn valid_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

fn normalized(mut settings: AppSettings) -> AppSettings {
    settings.theme = match settings.theme.trim().to_ascii_lowercase().as_str() {
        "dark" => "dark".to_string(),
        "system" => "system".to_string(),
        "nothing" => "nothing".to_string(),
        _ => "light".to_string(),
    };
    settings.font_family = settings.font_family.trim().to_ascii_lowercase();
    if !FONT_FAMILIES.contains(&settings.font_family.as_str()) {
        settings.font_family = "system".to_string();
    }
    settings.accent = settings.accent.trim().to_ascii_lowercase();
    if !valid_hex_color(&settings.accent) {
        settings.accent = DEFAULT_ACCENT.to_string();
    }
    settings.corner_radius = settings.corner_radius.min(28);
    if !settings.font_scale.is_finite() {
        settings.font_scale = 1.0;
    }
    settings.font_scale = (settings.font_scale.clamp(0.85, 1.25) * 100.0).round() / 100.0;
    settings.background_style = match settings.background_style.trim().to_ascii_lowercase().as_str() {
        "gradient" => "gradient".to_string(),
        "plain" => "plain".to_string(),
        _ => "tonal".to_string(),
    };
    settings.background_preset = settings.background_preset.trim().to_ascii_lowercase();
    if !BACKGROUND_PRESETS.contains(&settings.background_preset.as_str()) {
        settings.background_preset = "none".to_string();
    }
    settings.background_dim = settings.background_dim.min(80);
    settings.background_blur = settings.background_blur.min(24);
    settings.auto_backup_scope = match settings.auto_backup_scope.trim().to_ascii_lowercase().as_str() {
        "full" => "full".to_string(),
        _ => "light".to_string(),
    };
    settings.backup_keep = settings.backup_keep.clamp(1, 20);
    settings.game_dir = settings.game_dir.trim().to_string();
    settings
}

/// Loads settings; a missing or broken file falls back to defaults.
pub fn load_settings(data_dir: &Path) -> AppSettings {
    let loaded = fs::read_to_string(settings_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<AppSettings>(&raw).ok())
        .unwrap_or_default();
    normalized(loaded)
}

pub fn save_settings(data_dir: &Path, settings: AppSettings) -> Result<AppSettings, String> {
    let settings = normalized(settings);
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(&settings)
        .map_err(|e| format!("Ошибка сериализации настроек: {e}"))?;
    let path = settings_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось сохранить настройки: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Не удалось сохранить настройки: {e}"))?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_data_dir() -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-settings-test-{}-{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_roundtrip_and_trimming() {
        let dir = temp_data_dir();
        let loaded = load_settings(&dir);
        assert!(!loaded.show_logs_on_launch);
        assert_eq!(loaded.theme, "light");
        assert_eq!(loaded.accent, DEFAULT_ACCENT);
        assert_eq!(loaded.corner_radius, 20);
        assert_eq!(loaded.font_scale, 1.0);
        assert!(loaded.animations);
        assert_eq!(loaded.background_style, "tonal");
        assert!(!loaded.high_contrast);
        assert!(!loaded.compact_density);
        assert!(!loaded.compact_sidebar);
        assert_eq!(loaded.font_family, "system");
        assert!(!loaded.show_snapshots);
        assert!(loaded.elyby_skins);
        assert!(loaded.game_dir.is_empty());
        assert!(loaded.close_to_tray);
        assert!(!loaded.onboarded);
        assert_eq!(loaded.background_preset, "none");
        assert_eq!(loaded.background_dim, 18);
        assert_eq!(loaded.background_blur, 0);
        assert!(!loaded.compat_check_before_launch);
        assert!(!loaded.hide_to_tray_while_game_running);
        assert!(!loaded.auto_backup_before_launch);
        assert_eq!(loaded.auto_backup_scope, "light");
        assert_eq!(loaded.backup_keep, 5);

        let saved = save_settings(
            &dir,
            AppSettings {
                show_logs_on_launch: true,
                theme: "nothing".to_string(),
                accent: "#12AB34".to_string(),
                high_contrast: true,
                corner_radius: 12,
                font_scale: 1.1,
                compact_density: true,
                animations: false,
                background_style: "gradient".to_string(),
                compact_sidebar: true,
                font_family: "Nothing".to_string(),
                show_snapshots: true,
                elyby_skins: false,
                game_dir: "  D:\\Games\\Minecraft  ".to_string(),
                close_to_tray: false,
                onboarded: true,
                background_preset: " Aurora ".to_string(),
                background_dim: 42,
                background_blur: 8,
                auto_backup_before_launch: true,
                auto_backup_scope: " FULL ".to_string(),
                backup_keep: 9,
                compat_check_before_launch: true,
                hide_to_tray_while_game_running: true,
            },
        )
        .unwrap();
        assert!(saved.show_snapshots);
        assert!(!saved.elyby_skins);
        assert!(!saved.close_to_tray);
        assert!(saved.onboarded);
        assert_eq!(saved.background_preset, "aurora");
        assert_eq!(saved.background_dim, 42);
        assert_eq!(saved.background_blur, 8);
        assert!(saved.auto_backup_before_launch);
        assert_eq!(saved.auto_backup_scope, "full");
        assert_eq!(saved.backup_keep, 9);
        assert_eq!(saved.game_dir, "D:\\Games\\Minecraft");
        assert!(saved.show_logs_on_launch);
        assert_eq!(saved.theme, "nothing");
        assert_eq!(saved.font_family, "nothing");
        assert_eq!(saved.accent, "#12ab34");
        assert_eq!(saved.corner_radius, 12);
        assert!(!saved.animations);

        let raw = fs::read_to_string(settings_path(&dir)).unwrap();
        assert!(raw.contains("\"showLogsOnLaunch\": true"));
        assert!(raw.contains("\"theme\": \"nothing\""));
        assert!(raw.contains("\"fontFamily\": \"nothing\""));
        assert!(raw.contains("\"accent\": \"#12ab34\""));
        assert!(raw.contains("\"backgroundStyle\": \"gradient\""));

        let loaded = load_settings(&dir);
        assert!(loaded.show_logs_on_launch);
        assert_eq!(loaded.theme, "nothing");
        assert_eq!(loaded.font_family, "nothing");
        assert_eq!(loaded.font_scale, 1.1);
        assert!(loaded.high_contrast);
        assert!(loaded.compact_density);
        assert!(loaded.compact_sidebar);
        assert!(loaded.show_snapshots);
        assert!(!loaded.elyby_skins);
        assert_eq!(loaded.game_dir, "D:\\Games\\Minecraft");
        assert!(raw.contains("\"showSnapshots\": true"));
        assert!(raw.contains("\"elybySkins\": false"));
        assert!(raw.contains("\"gameDir\""));
        assert!(raw.contains("\"closeToTray\": false"));
        assert!(raw.contains("\"onboarded\": true"));
        assert!(raw.contains("\"backgroundPreset\": \"aurora\""));
        assert!(raw.contains("\"backgroundDim\": 42"));
        assert!(raw.contains("\"backgroundBlur\": 8"));
        assert!(raw.contains("\"hideToTrayWhileGameRunning\": true"));
        assert_eq!(loaded.hide_to_tray_while_game_running, true);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_settings_without_show_snapshots_defaults_to_hidden() {
        let dir = temp_data_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            settings_path(&dir),
            r#"{"theme":"dark","showLogsOnLaunch":true}"#,
        )
        .unwrap();
        let loaded = load_settings(&dir);
        assert_eq!(loaded.theme, "dark");
        assert!(loaded.show_logs_on_launch);
        assert!(!loaded.show_snapshots);
        assert!(loaded.elyby_skins, "legacy settings must default Ely.by skins to on");
        assert!(loaded.game_dir.is_empty(), "legacy settings must use the default game folder");
        assert!(loaded.close_to_tray, "legacy settings must default close-to-tray to on");
        assert!(!loaded.onboarded, "legacy settings must default onboarding to pending");
        assert_eq!(loaded.background_preset, "none");
        assert!(!loaded.hide_to_tray_while_game_running);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_settings_file_falls_back_to_defaults() {
        let dir = temp_data_dir();
        fs::write(settings_path(&dir), "{ not json").unwrap();
        let loaded = load_settings(&dir);
        assert!(!loaded.show_logs_on_launch);
        assert_eq!(loaded.theme, "light");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn theme_is_normalized() {
        let bad = normalized(AppSettings {
            show_logs_on_launch: false,
            theme: "  DARK  ".to_string(),
            ..Default::default()
        });
        assert_eq!(bad.theme, "dark");

        let system = normalized(AppSettings {
            theme: "System".to_string(),
            accent: "not-a-color".to_string(),
            corner_radius: 200,
            font_scale: 9.0,
            background_style: "weird".to_string(),
            ..Default::default()
        });
        assert_eq!(system.theme, "system");
        assert_eq!(system.accent, DEFAULT_ACCENT);
        assert_eq!(system.corner_radius, 28);
        assert_eq!(system.font_scale, 1.25);
        assert_eq!(system.background_style, "tonal");

        let tiny = normalized(AppSettings {
            font_scale: f32::NAN,
            ..Default::default()
        });
        assert_eq!(tiny.font_scale, 1.0);

        let nothing = normalized(AppSettings {
            theme: " NOTHING ".to_string(),
            font_family: "rubik".to_string(),
            ..Default::default()
        });
        assert_eq!(nothing.theme, "nothing");
        assert_eq!(nothing.font_family, "rubik");

        let weird_font = normalized(AppSettings {
            font_family: "comic papyrus".to_string(),
            ..Default::default()
        });
        assert_eq!(weird_font.font_family, "system");

        let wallpaper = normalized(AppSettings {
            background_preset: "  SUNSET ".to_string(),
            background_dim: 250,
            background_blur: 99,
            ..Default::default()
        });
        assert_eq!(wallpaper.background_preset, "sunset");
        assert_eq!(wallpaper.background_dim, 80);
        assert_eq!(wallpaper.background_blur, 24);

        let weird_wallpaper = normalized(AppSettings {
            background_preset: "hacker".to_string(),
            auto_backup_scope: "everything".to_string(),
            backup_keep: 0,
            ..Default::default()
        });
        assert_eq!(weird_wallpaper.background_preset, "none");
        assert_eq!(weird_wallpaper.auto_backup_scope, "light");
        assert_eq!(weird_wallpaper.backup_keep, 1);
    }
}
