pub mod accounts;
pub mod auth;
pub mod backups;
pub mod compat;
pub mod content;
pub mod crashes;
pub mod ely;
pub mod installer;
pub mod java;
pub mod launcher;
pub mod maintenance;
pub mod models;
pub mod modpack;
pub mod mods;
pub mod natives;
pub mod network;
pub mod porthole;
pub mod profiles;
pub mod servers;
pub mod settings;
pub mod stats;
pub mod updater;
pub mod window_state;
pub mod worlds;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use serde::Serialize;
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

use content::{
    ContentCategory, ContentInstallResult, ContentProgressPayload, ContentSearchQuery,
    ContentSearchResult, ContentVersion, ImportedFile, InstalledContent,
};
use models::{
    ExitPayload, JavaSearchResult, LaunchResult, LaunchSession, LoaderInstallResult,
    ProgressPayload, Session, VersionDetails, VersionEntry, VersionsPayload, DEFAULT_VERSION_ID,
    REQUIRED_JAVA_MAJOR_DEFAULT,
};
use mods::LoaderVersion;
use profiles::{Profile, ProfilesFile};
use servers::ServerEntry;
use settings::AppSettings;

const LOGIN_WINDOW_LABEL: &str = "ms-login";
const LOGS_WINDOW_LABEL: &str = "logs";
const LOGIN_TIMEOUT_SECS: u64 = 5 * 60;
const LOG_BUFFER_LIMIT: usize = 8000;
const LOG_BUFFER_TRIM_TO: usize = 6000;

pub struct AppState {
    pub session: Mutex<Option<LaunchSession>>,
    pub game_running: Arc<AtomicBool>,
    pub http: reqwest::Client,
    /// Ring-like buffer with the log lines of the current/latest launch.
    pub launch_log: Arc<Mutex<Vec<String>>>,
    /// Exit information of the latest finished launch.
    pub last_exit: Arc<Mutex<Option<ExitPayload>>>,
    /// Set when the user explicitly quits (tray menu / quit path) so the main
    /// window's close handler does not hide it to the tray.
    pub quitting: AtomicBool,
    /// True once the tray icon exists; closing the window only hides it then.
    pub tray_ready: AtomicBool,
    /// True while the launcher itself hid the window because the game is running.
    pub hidden_for_game: AtomicBool,
    /// Last persisted/reported main window geometry (in-memory cache).
    pub window_state: Mutex<Option<window_state::SavedWindowState>>,
    /// Becomes true after the initial geometry restore; intermediate window
    /// events during startup are ignored until then.
    pub window_restored: AtomicBool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            session: Mutex::new(None),
            game_running: Arc::new(AtomicBool::new(false)),
            http: installer::make_client().unwrap_or_else(|_| reqwest::Client::new()),
            launch_log: Arc::new(Mutex::new(Vec::new())),
            last_exit: Arc::new(Mutex::new(None)),
            quitting: AtomicBool::new(false),
            tray_ready: AtomicBool::new(false),
            hidden_for_game: AtomicBool::new(false),
            window_state: Mutex::new(None),
            window_restored: AtomicBool::new(false),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameStatus {
    pub running: bool,
    pub last_exit: Option<ExitPayload>,
    pub log_lines: usize,
}

fn logged_out_session() -> Session {
    Session {
        logged_in: false,
        username: None,
        uuid: None,
        demo: false,
        offline: false,
        provider: String::new(),
        error: None,
    }
}

fn session_error(message: String) -> Session {
    Session {
        logged_in: false,
        username: None,
        uuid: None,
        demo: false,
        offline: false,
        provider: String::new(),
        error: Some(message),
    }
}

fn public_from_launch(s: &LaunchSession) -> Session {
    Session {
        logged_in: true,
        username: Some(s.username.clone()),
        uuid: Some(s.uuid.clone()),
        demo: s.demo,
        offline: s.provider == "offline" || s.access_token == "0",
        provider: s.provider.clone(),
        error: None,
    }
}

fn default_game_dir(app: &AppHandle) -> PathBuf {
    // 1. Explicit override: VIBAUNCHER_GAME_DIR=<path to game folder>.
    if let Some(dir) = std::env::var_os("VIBAUNCHER_GAME_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    // 1b. Folder chosen in Settings → «Папка игры».
    if let Ok(dir) = data_dir(app) {
        let custom = settings::load_settings(&dir).game_dir;
        if !custom.trim().is_empty() {
            return PathBuf::from(custom.trim());
        }
    }
    // 2. Portable layout: a `game` folder next to the executable.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent().map(|p| p.join("game")) {
            if dir.is_dir() {
                return dir;
            }
        }
    }
    // 3. Installed app: keep game files in the per-user application data folder.
    data_dir(app)
        .map(|d| d.join("game"))
        .unwrap_or_else(|_| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("game")
        })
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("Не удалось определить папку данных приложения: {e}"))
}

fn emit_progress(app: &AppHandle, stage: &str, label: &str) {
    let _ = app.emit(
        "game:progress",
        ProgressPayload {
            stage: stage.to_string(),
            label: label.to_string(),
            progress: -1,
            total: -1,
        },
    );
}

/// Appends a line to the launch log buffer and notifies every window
/// (the main window and the separate logs window listen to `game:log`).
fn push_log_buf(app: &AppHandle, buffer: &Arc<Mutex<Vec<String>>>, line: impl Into<String>) {
    let line = line.into();
    if let Ok(mut buf) = buffer.lock() {
        if buf.len() >= LOG_BUFFER_LIMIT {
            let extra = buf.len().saturating_sub(LOG_BUFFER_TRIM_TO);
            buf.drain(..extra);
        }
        buf.push(line.clone());
    }
    let _ = app.emit("game:log", line);
}

fn push_log(app: &AppHandle, state: &AppState, line: impl Into<String>) {
    push_log_buf(app, &state.launch_log, line);
}

/// Creates the separate logs window or focuses it when it already exists.
fn show_logs_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(LOGS_WINDOW_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    let builder = WebviewWindowBuilder::new(
        app,
        LOGS_WINDOW_LABEL,
        WebviewUrl::App("logs.html".into()),
    )
    .title("Логи — Vibauncher")
    .inner_size(920.0, 600.0)
    .min_inner_size(560.0, 320.0)
    .resizable(true);
    if let Err(e) = builder.build() {
        eprintln!("Не удалось открыть окно логов: {e}");
    }
}

fn java_roots(app: &AppHandle) -> Vec<PathBuf> {
    data_dir(app)
        .map(|d| vec![java::managed_java_root(&d)])
        .unwrap_or_default()
}

fn find_java_for_app(app: &AppHandle, required_major: Option<u32>) -> JavaSearchResult {
    let roots = java_roots(app);
    java::find_java_with_roots(required_major, &roots)
}

fn java_failure(required_major: Option<u32>, message: String) -> JavaSearchResult {
    let req = required_major.unwrap_or(REQUIRED_JAVA_MAJOR_DEFAULT);
    JavaSearchResult {
        found: false,
        required_major: req,
        path: None,
        major: None,
        version: None,
        version_line: None,
        probed: Vec::new(),
        hint: Some(message),
        download_urls: java::reference_download_urls(req),
    }
}

async fn ensure_java_for_app(
    app: &AppHandle,
    state: &AppState,
    required_major: Option<u32>,
) -> JavaSearchResult {
    let req = required_major.unwrap_or(REQUIRED_JAVA_MAJOR_DEFAULT);
    let dir = match data_dir(app) {
        Ok(dir) => dir,
        Err(err) => return java_failure(Some(req), err),
    };
    let app_java = app.clone();
    let app_game = app.clone();
    let progress = move |payload: ProgressPayload| {
        let _ = app_java.emit("java:progress", &payload);
        let _ = app_game.emit("game:progress", &payload);
    };
    match java::ensure_java(&state.http, &dir, Some(req), &progress).await {
        Ok(result) => result,
        Err(err) => java_failure(Some(req), err),
    }
}

#[tauri::command]
fn get_default_game_dir(app: AppHandle) -> String {
    default_game_dir(&app).to_string_lossy().into_owned()
}

#[tauri::command]
async fn find_java(app: AppHandle, required_major: Option<u32>) -> JavaSearchResult {
    tokio::task::spawn_blocking(move || find_java_for_app(&app, required_major))
        .await
        .unwrap_or_else(|e| {
            java_failure(
                required_major,
                format!("Не удалось выполнить поиск Java: {e}"),
            )
        })
}

#[tauri::command]
async fn ensure_java(
    app: AppHandle,
    state: State<'_, AppState>,
    required_major: Option<u32>,
) -> Result<JavaSearchResult, String> {
    let req = required_major.unwrap_or(REQUIRED_JAVA_MAJOR_DEFAULT);
    let dir = data_dir(&app)?;
    let app_java = app.clone();
    let app_game = app.clone();
    let progress = move |payload: ProgressPayload| {
        let _ = app_java.emit("java:progress", &payload);
        let _ = app_game.emit("game:progress", &payload);
    };
    java::ensure_java(&state.http, &dir, Some(req), &progress).await
}

#[tauri::command]
fn open_java_download(app: AppHandle, url: String) -> Result<(), String> {
    if !java::is_reference_download_url(&url) {
        return Err("Недопустимый URL загрузки Java".to_string());
    }
    app.opener()
        .open_url(&url, None::<&str>)
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Versions & loaders
// ---------------------------------------------------------------------------

/// True when the version JSON and the client jar of its base vanilla version exist.
fn is_version_installed(game_dir: &Path, version_id: &str) -> bool {
    let mut seen: Vec<String> = Vec::new();
    let mut current = version_id.to_string();
    for _ in 0..crate::launcher::MAX_INHERITS_DEPTH {
        if seen.iter().any(|id| id == &current) {
            return false;
        }
        seen.push(current.clone());
        let json_path = installer::version_json_path(game_dir, &current);
        let Ok(raw) = fs::read_to_string(&json_path) else {
            return false;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return false;
        };
        match value
            .get("inheritsFrom")
            .and_then(|v| v.as_str())
            .filter(|p| !p.trim().is_empty())
        {
            Some(parent) => current = parent.to_string(),
            None => {
                return installer::version_dir(game_dir, &current)
                    .join(format!("{current}.jar"))
                    .is_file();
            }
        }
    }
    false
}

#[tauri::command]
async fn list_versions(
    app: AppHandle,
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> Result<VersionsPayload, String> {
    let game_dir = default_game_dir(&app);
    let manifest =
        installer::fetch_manifest_cached(&state.http, &game_dir, refresh.unwrap_or(false)).await?;
    let latest_release = manifest
        .latest
        .as_ref()
        .map(|l| l.release.clone())
        .filter(|s| !s.is_empty());
    let latest_snapshot = manifest
        .latest
        .as_ref()
        .map(|l| l.snapshot.clone())
        .filter(|s| !s.is_empty());

    let mut seen: HashSet<String> = HashSet::new();
    let mut versions: Vec<VersionEntry> = Vec::with_capacity(manifest.versions.len());
    for v in &manifest.versions {
        seen.insert(v.id.clone());
        versions.push(VersionEntry {
            installed: is_version_installed(&game_dir, &v.id),
            latest_release: latest_release.as_deref() == Some(v.id.as_str()),
            latest_snapshot: latest_snapshot.as_deref() == Some(v.id.as_str()),
            custom: false,
            id: v.id.clone(),
            version_type: v.version_type.clone(),
            release_time: v.release_time.clone(),
        });
    }

    // Installed custom versions (Fabric/Forge) that are not part of the Minecraft manifest.
    if let Ok(entries) = fs::read_dir(game_dir.join("versions")) {
        let mut custom: Vec<VersionEntry> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(id) = path.file_name().and_then(|n| n.to_str()).map(|s| s.to_string())
            else {
                continue;
            };
            if seen.contains(&id) {
                continue;
            }
            let json_path = path.join(format!("{id}.json"));
            let Ok(raw) = fs::read_to_string(&json_path) else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
                continue;
            };
            let inherits = value
                .get("inheritsFrom")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if inherits.is_none() {
                continue;
            }
            let lower = id.to_ascii_lowercase();
            let version_type = if lower.contains("fabric") {
                "fabric"
            } else if lower.contains("quilt") {
                "quilt"
            } else if lower.contains("neoforge") {
                "neoforge"
            } else if lower.contains("forge") {
                "forge"
            } else if lower.contains("optifine") {
                "optifine"
            } else {
                "custom"
            };
            custom.push(VersionEntry {
                installed: is_version_installed(&game_dir, &id),
                custom: true,
                latest_release: false,
                latest_snapshot: false,
                id,
                version_type: version_type.to_string(),
                release_time: value
                    .get("releaseTime")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
            });
        }
        custom.sort_by(|a, b| b.id.cmp(&a.id));
        versions.extend(custom);
    }

    Ok(VersionsPayload {
        versions,
        latest_release,
        latest_snapshot,
    })
}

#[tauri::command]
async fn get_version_details(
    app: AppHandle,
    state: State<'_, AppState>,
    version_id: String,
) -> Result<VersionDetails, String> {
    let game_dir = default_game_dir(&app);
    let id = version_id.trim().to_string();
    if id.is_empty() {
        return Err("Не указана версия.".to_string());
    }
    let parsed = installer::ensure_version_json(&state.http, &game_dir, &id).await?;
    let Some(parsed) = parsed else {
        return Ok(VersionDetails {
            id,
            exists: false,
            java_major: REQUIRED_JAVA_MAJOR_DEFAULT,
            version_type: None,
            inherits_from: None,
            installed: false,
        });
    };
    let java_major = installer::required_java_major(&state.http, &game_dir, &id)
        .await
        .ok()
        .flatten()
        .unwrap_or(REQUIRED_JAVA_MAJOR_DEFAULT);
    Ok(VersionDetails {
        installed: is_version_installed(&game_dir, &id),
        exists: true,
        id,
        java_major,
        version_type: if parsed.r#type.is_empty() {
            None
        } else {
            Some(parsed.r#type)
        },
        inherits_from: parsed.inherits_from,
    })
}

#[tauri::command]
async fn list_loaders(
    state: State<'_, AppState>,
    loader: String,
    game_version: String,
) -> Result<Vec<LoaderVersion>, String> {
    let game_version = game_version.trim();
    if game_version.is_empty() {
        return Err("Сначала выберите версию Minecraft.".to_string());
    }
    let fetch = async {
        match loader.as_str() {
            "fabric" => mods::list_fabric_loaders(&state.http, game_version).await,
            "forge" => mods::list_forge_versions(&state.http, game_version).await,
            "quilt" => mods::list_quilt_loaders(&state.http, game_version).await,
            "neoforge" => mods::list_neoforge_versions(&state.http, game_version).await,
            "optifine" => mods::list_optifine_versions(&state.http, game_version).await,
            other => Err(format!("Неизвестный загрузчик: {other}")),
        }
    };
    tokio::time::timeout(Duration::from_secs(20), fetch)
        .await
        .map_err(|_| {
            "Сервер загрузчиков не ответил вовремя. Проверьте интернет и попробуйте ещё раз."
                .to_string()
        })?
}

#[tauri::command]
async fn install_loader(
    app: AppHandle,
    state: State<'_, AppState>,
    loader: String,
    game_version: String,
    loader_version: Option<String>,
) -> Result<LoaderInstallResult, String> {
    let game_dir = default_game_dir(&app);
    let game_version = game_version.trim().to_string();
    if game_version.is_empty() {
        return Err("Сначала выберите версию Minecraft.".to_string());
    }
    let loader_version = loader_version
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    let app_cb = app.clone();
    let progress = move |payload: ProgressPayload| {
        let _ = app_cb.emit("game:progress", payload);
    };

    match loader.as_str() {
        "fabric" => {
            let version_id = mods::install_fabric(
                &state.http,
                &game_dir,
                &game_version,
                loader_version.as_deref(),
                &progress,
            )
            .await?;
            let used_loader = loader_version.unwrap_or_else(|| {
                mods::loader_from_fabric_id(&version_id, &game_version)
            });
            Ok(LoaderInstallResult {
                version_id,
                loader: "fabric".to_string(),
                game_version,
                loader_version: used_loader,
            })
        }
        "forge" => {
            let Some(forge_version) = loader_version else {
                return Err("Не выбрана версия Forge.".to_string());
            };
            let required = installer::required_java_major(&state.http, &game_dir, &game_version)
                .await
                .ok()
                .flatten();
            let java_res = ensure_java_for_app(&app, state.inner(), required).await;
            let Some(java_path) = java_res.path else {
                let hint = java_res
                    .hint
                    .unwrap_or_else(|| "Для установки Forge нужна Java.".to_string());
                return Err(hint);
            };
            let version_id = mods::install_forge(
                &state.http,
                &game_dir,
                &java_path,
                &game_version,
                &forge_version,
                &progress,
            )
            .await?;
            Ok(LoaderInstallResult {
                version_id,
                loader: "forge".to_string(),
                game_version,
                loader_version: forge_version,
            })
        }
        "quilt" => {
            let version_id = mods::install_quilt(
                &state.http,
                &game_dir,
                &game_version,
                loader_version.as_deref(),
                &progress,
            )
            .await?;
            let used_loader = loader_version.unwrap_or_else(|| {
                mods::loader_from_quilt_id(&version_id, &game_version)
            });
            Ok(LoaderInstallResult {
                version_id,
                loader: "quilt".to_string(),
                game_version,
                loader_version: used_loader,
            })
        }
        "neoforge" => {
            let Some(nf_version) = loader_version else {
                return Err("Не выбрана версия NeoForge.".to_string());
            };
            let required = installer::required_java_major(&state.http, &game_dir, &game_version)
                .await
                .ok()
                .flatten();
            let java_res = ensure_java_for_app(&app, state.inner(), required).await;
            let Some(java_path) = java_res.path else {
                let hint = java_res
                    .hint
                    .unwrap_or_else(|| "Для установки NeoForge нужна Java.".to_string());
                return Err(hint);
            };
            let version_id = mods::install_neoforge(
                &state.http,
                &game_dir,
                &java_path,
                &game_version,
                &nf_version,
                &progress,
            )
            .await?;
            Ok(LoaderInstallResult {
                version_id,
                loader: "neoforge".to_string(),
                game_version,
                loader_version: nf_version,
            })
        }
        "optifine" => {
            let Some(of_version) = loader_version else {
                return Err("Не выбрана версия OptiFine.".to_string());
            };
            let required = installer::required_java_major(&state.http, &game_dir, &game_version)
                .await
                .ok()
                .flatten();
            let java_res = ensure_java_for_app(&app, state.inner(), required).await;
            let Some(java_path) = java_res.path else {
                let hint = java_res
                    .hint
                    .unwrap_or_else(|| "Для установки OptiFine нужна Java.".to_string());
                return Err(hint);
            };
            let version_id = mods::install_optifine(
                &state.http,
                &game_dir,
                &java_path,
                &game_version,
                &of_version,
                &progress,
            )
            .await?;
            Ok(LoaderInstallResult {
                version_id,
                loader: "optifine".to_string(),
                game_version,
                loader_version: of_version,
            })
        }
        other => Err(format!("Неизвестный загрузчик: {other}")),
    }
}

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_profiles(app: AppHandle) -> Result<ProfilesFile, String> {
    let dir = data_dir(&app)?;
    Ok(profiles::load_profiles(&dir))
}

#[tauri::command]
fn save_profile(app: AppHandle, profile: Profile) -> Result<ProfilesFile, String> {
    let dir = data_dir(&app)?;
    profiles::upsert_profile(&dir, profile)
}

#[tauri::command]
fn delete_profile(app: AppHandle, id: String) -> Result<ProfilesFile, String> {
    let dir = data_dir(&app)?;
    profiles::delete_profile(&dir, &id)
}

#[tauri::command]
fn set_active_profile(app: AppHandle, id: String) -> Result<ProfilesFile, String> {
    let dir = data_dir(&app)?;
    profiles::set_active(&dir, &id)
}

#[tauri::command]
async fn duplicate_profile(
    app: AppHandle,
    id: String,
) -> Result<profiles::DuplicateProfileResult, String> {
    let dir = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    tokio::task::spawn_blocking(move || profiles::duplicate_profile(&dir, &game_dir, &id))
        .await
        .map_err(|e| format!("Не удалось скопировать сборку: {e}"))?
}

fn resolve_profile(app: &AppHandle, profile_id: Option<&str>) -> Result<Profile, String> {
    let dir = data_dir(app)?;
    let file = profiles::load_profiles(&dir);
    profile_id
        .and_then(|id| file.profiles.iter().find(|p| p.id == id).cloned())
        .or_else(|| file.profiles.iter().find(|p| p.id == file.active_id).cloned())
        .or_else(|| file.profiles.first().cloned())
        .ok_or_else(|| "Сборка не найдена — создайте сборку.".to_string())
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_settings(app: AppHandle) -> Result<AppSettings, String> {
    let dir = data_dir(&app)?;
    Ok(settings::load_settings(&dir))
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: AppSettings) -> Result<AppSettings, String> {
    let dir = data_dir(&app)?;
    settings::save_settings(&dir, settings)
}

// ---------------------------------------------------------------------------
// Logs window
// ---------------------------------------------------------------------------

// Must be `async`: synchronous commands run on the main thread, where creating a
// WebView2 window blocks the event loop and leaves the new window blank.
#[tauri::command]
async fn open_logs_window(app: AppHandle) {
    show_logs_window(&app);
}

#[tauri::command]
fn get_launch_log(state: State<'_, AppState>) -> Vec<String> {
    state
        .launch_log
        .lock()
        .map(|buf| buf.clone())
        .unwrap_or_default()
}

#[tauri::command]
fn clear_launch_log(state: State<'_, AppState>) {
    if let Ok(mut buf) = state.launch_log.lock() {
        buf.clear();
    }
}

#[tauri::command]
fn get_game_status(state: State<'_, AppState>) -> GameStatus {
    GameStatus {
        running: state.game_running.load(Ordering::SeqCst),
        last_exit: state.last_exit.lock().ok().and_then(|slot| slot.clone()),
        log_lines: state.launch_log.lock().map(|buf| buf.len()).unwrap_or(0),
    }
}

#[tauri::command]
fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    let parsed =
        tauri::Url::parse(url.trim()).map_err(|_| "Некорректная ссылка.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Можно открывать только http(s)-ссылки.".to_string());
    }
    app.opener()
        .open_url(parsed.as_str(), None::<&str>)
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Content (Modrinth)
// ---------------------------------------------------------------------------

#[tauri::command]
async fn search_content(
    _app: AppHandle,
    state: State<'_, AppState>,
    query: ContentSearchQuery,
) -> Result<ContentSearchResult, String> {
    content::search_content(&state.http, query).await
}

#[tauri::command]
async fn list_content_versions(
    _app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
    project_id: String,
    game_version: Option<String>,
    loader: Option<String>,
) -> Result<Vec<ContentVersion>, String> {
    content::list_content_versions(
        &state.http,
        &kind,
        &project_id,
        game_version.as_deref(),
        loader.as_deref(),
    )
    .await
}

#[tauri::command]
async fn install_content(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
    version_id: String,
    project_title: Option<String>,
    profile_id: Option<String>,
) -> Result<ContentInstallResult, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    let app_cb = app.clone();
    let on_progress = move |payload: ContentProgressPayload| {
        let _ = app_cb.emit("content:progress", payload);
    };
    let result = content::install_content(
        &state.http,
        &game_dir,
        &dir,
        &instance_dir,
        &kind,
        &version_id,
        project_title.as_deref(),
        &on_progress,
    )
    .await?;
    let _ = app.emit("content:installed", result.clone());
    Ok(result)
}

#[tauri::command]
async fn list_content_categories(
    _app: AppHandle,
    state: State<'_, AppState>,
    kind: String,
) -> Result<Vec<ContentCategory>, String> {
    content::list_content_categories(&state.http, &kind).await
}

#[tauri::command]
async fn list_installed_content(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
) -> Result<InstalledContent, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    Ok(content::scan_installed_enriched(&state.http, &dir, &instance_dir).await)
}

#[tauri::command]
async fn delete_installed_content(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
    kind: String,
    name: String,
) -> Result<InstalledContent, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    content::remove_installed(&instance_dir, &kind, &name)?;
    Ok(content::scan_installed_enriched(&state.http, &dir, &instance_dir).await)
}

#[tauri::command]
async fn set_content_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
    kind: String,
    name: String,
    enabled: bool,
) -> Result<InstalledContent, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    content::toggle_installed(&instance_dir, &kind, &name, enabled)?;
    Ok(content::scan_installed_enriched(&state.http, &dir, &instance_dir).await)
}

#[tauri::command]
async fn check_content_updates(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
) -> Result<Vec<content::ContentUpdate>, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    content::check_content_updates(
        &state.http,
        &dir,
        &instance_dir,
        &profile.game_version,
        &profile.loader,
    )
    .await
}

#[tauri::command]
async fn import_local_content(
    app: AppHandle,
    kind: String,
    profile_id: Option<String>,
    paths: Vec<String>,
) -> Result<Vec<ImportedFile>, String> {
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    tokio::task::spawn_blocking(move || content::import_local_files(&instance_dir, &kind, &paths))
        .await
        .map_err(|e| format!("Не удалось импортировать файлы: {e}"))?
}

#[tauri::command]
async fn import_local_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<ContentInstallResult, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let app_cb = app.clone();
    let on_progress = move |payload: ContentProgressPayload| {
        let _ = app_cb.emit("content:progress", payload);
    };
    let result = content::import_local_modpack(
        &state.http,
        &game_dir,
        &dir,
        Path::new(&path),
        &on_progress,
    )
    .await?;
    let _ = app.emit("content:installed", result.clone());
    Ok(result)
}

#[tauri::command]
fn pick_modpack_file() -> Option<String> {
    rfd::FileDialog::new()
        .set_title("Выберите сборку Modrinth (.mrpack) или CurseForge (.zip)")
        .add_filter("Сборки Minecraft", &["mrpack", "zip"])
        .pick_file()
        .map(|path| path.to_string_lossy().into_owned())
}

#[tauri::command]
fn pick_game_folder() -> Option<String> {
    rfd::FileDialog::new()
        .set_title("Выберите папку игры Minecraft")
        .pick_folder()
        .map(|path| path.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// Server browser (servers.dat)
// ---------------------------------------------------------------------------

fn servers_dir_for(app: &AppHandle, profile_id: Option<&str>) -> Result<PathBuf, String> {
    let game_dir = default_game_dir(app);
    let profile = resolve_profile(app, profile_id)?;
    Ok(profiles::instance_dir(&game_dir, &profile))
}

#[tauri::command]
fn get_servers(app: AppHandle, profile_id: Option<String>) -> Result<Vec<ServerEntry>, String> {
    let dir = servers_dir_for(&app, profile_id.as_deref())?;
    servers::load_servers(&dir)
}

#[tauri::command]
fn save_server(
    app: AppHandle,
    profile_id: Option<String>,
    server: ServerEntry,
    original_ip: Option<String>,
) -> Result<Vec<ServerEntry>, String> {
    let dir = servers_dir_for(&app, profile_id.as_deref())?;
    let ip = servers::sanitize_ip(&server.ip)?;
    let mut entry = server;
    entry.ip = ip;
    let existing = servers::load_servers(&dir)?;
    let updated = servers::upsert_server(existing, entry, original_ip.as_deref());
    servers::save_servers(&dir, &updated)?;
    Ok(updated)
}

#[tauri::command]
fn delete_server(
    app: AppHandle,
    profile_id: Option<String>,
    ip: String,
) -> Result<Vec<ServerEntry>, String> {
    let dir = servers_dir_for(&app, profile_id.as_deref())?;
    let existing = servers::load_servers(&dir)?;
    let updated = servers::remove_server(existing, &ip);
    servers::save_servers(&dir, &updated)?;
    Ok(updated)
}

#[tauri::command]
async fn ping_server(ip: String) -> Result<servers::ServerStatus, String> {
    tokio::task::spawn_blocking(move || servers::ping_blocking(&ip))
        .await
        .map_err(|e| format!("Не удалось проверить сервер: {e}"))?
}

#[tauri::command]
async fn list_worlds(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<Vec<worlds::WorldEntry>, String> {
    let dir = servers_dir_for(&app, profile_id.as_deref())?;
    tokio::task::spawn_blocking(move || worlds::list_worlds(&dir))
        .await
        .map_err(|e| format!("Не удалось получить список миров: {e}"))
}

#[tauri::command]
async fn delete_world(
    app: AppHandle,
    profile_id: Option<String>,
    folder: String,
) -> Result<Vec<worlds::WorldEntry>, String> {
    let dir = servers_dir_for(&app, profile_id.as_deref())?;
    tokio::task::spawn_blocking(move || {
        worlds::delete_world(&dir, &folder)?;
        Ok(worlds::list_worlds(&dir))
    })
    .await
    .map_err(|e| format!("Не удалось удалить мир: {e}"))?
}

#[tauri::command]
async fn list_screenshots(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<Vec<worlds::ScreenshotEntry>, String> {
    let dir = servers_dir_for(&app, profile_id.as_deref())?;
    tokio::task::spawn_blocking(move || worlds::list_screenshots(&dir))
        .await
        .map_err(|e| format!("Не удалось получить список скриншотов: {e}"))
}

#[tauri::command]
async fn delete_screenshot(
    app: AppHandle,
    profile_id: Option<String>,
    name: String,
) -> Result<Vec<worlds::ScreenshotEntry>, String> {
    let dir = servers_dir_for(&app, profile_id.as_deref())?;
    tokio::task::spawn_blocking(move || {
        worlds::delete_screenshot(&dir, &name)?;
        Ok(worlds::list_screenshots(&dir))
    })
    .await
    .map_err(|e| format!("Не удалось удалить скриншот: {e}"))?
}

#[tauri::command]
fn open_game_folder(
    app: AppHandle,
    profile_id: Option<String>,
    folder: Option<String>,
) -> Result<(), String> {
    let base = servers_dir_for(&app, profile_id.as_deref())?;
    let sub = folder.unwrap_or_default();
    let sub = sub.trim();
    let target = match sub {
        "" => base,
        "saves" | "screenshots" | "mods" | "resourcepacks" | "shaderpacks" | "config"
        | "logs" | "crash-reports" => base.join(sub),
        _ => {
            // A single world folder inside `saves/` (used by the «Миры» tab).
            if let Some(world) = sub.strip_prefix("saves/") {
                let valid = !world.is_empty()
                    && world != "."
                    && world != ".."
                    && !world.contains('/')
                    && !world.contains('\\')
                    && !world.contains('\0');
                let path = base.join("saves").join(world);
                if !valid || !path.is_dir() {
                    return Err("Папка мира не найдена.".to_string());
                }
                path
            } else {
                return Err("Неизвестная папка сборки.".to_string());
            }
        }
    };
    std::fs::create_dir_all(&target)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", target.display()))?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку: {e}"))?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Authentication
// ---------------------------------------------------------------------------

#[tauri::command]
async fn get_session(app: AppHandle, state: State<'_, AppState>) -> Result<Session, String> {
    if let Some(s) = state.session.lock().unwrap().as_ref() {
        return Ok(public_from_launch(s));
    }

    let Ok(data_dir) = data_dir(&app) else {
        return Ok(session_error(
            "Не удалось определить папку данных приложения.".to_string(),
        ));
    };
    // Migrate legacy single-provider sessions into the accounts registry.
    let _ = accounts::load_accounts(&data_dir);
    // Offline session (last login wins: saving an offline login removes the other files).
    if let Some(saved) = auth::load_offline_auth(&data_dir) {
        let launch = LaunchSession {
            username: saved.username,
            uuid: saved.uuid,
            access_token: "0".to_string(),
            client_id: "0".to_string(),
            xuid: "0".to_string(),
            user_type: "mojang".to_string(),
            demo: false,
            provider: "offline".to_string(),
            expires_at_ms: 0,
        };
        let session = public_from_launch(&launch);
        *state.session.lock().unwrap() = Some(launch);
        return Ok(session);
    }
    // Ely.by session: refresh only when the token is expiring. Network errors do
    // not block the restore; a rejected token requires logging in again.
    if let Some(saved) = ely::load_saved(&data_dir) {
        let expiring = saved.expires_at_ms() == 0
            || saved.expires_at_ms() <= auth::now_ms().saturating_add(60_000);
        let outcome = if expiring {
            match ely::refresh_session(&state.http, &data_dir).await {
                ely::RefreshOutcome::Success(outcome) => {
                    accounts::sync_active(&data_dir);
                    outcome
                }
                ely::RefreshOutcome::Rejected(msg) => {
                    accounts::forget_active(&data_dir);
                    ely::clear_auth(&data_dir);
                    return Ok(session_error(msg));
                }
                ely::RefreshOutcome::Transient(_) | ely::RefreshOutcome::Missing => {
                    ely::outcome_from_stored(&saved)
                }
            }
        } else {
            ely::outcome_from_stored(&saved)
        };
        let session = public_from_launch(&outcome.launch);
        *state.session.lock().unwrap() = Some(outcome.launch);
        return Ok(session);
    }
    if !auth::has_saved(&data_dir) {
        return Ok(logged_out_session());
    }

    Ok(match auth::restore_session(&state.http, &data_dir).await {
        Ok(Some(outcome)) => {
            accounts::sync_active(&data_dir);
            *state.session.lock().unwrap() = Some(outcome.launch);
            outcome.session
        }
        Ok(None) => logged_out_session(),
        Err(msg) => session_error(msg),
    })
}

type LoginSender = Arc<Mutex<Option<oneshot::Sender<Result<String, String>>>>>;

fn finish_login(sender: &LoginSender, settled: &Arc<AtomicBool>, result: Result<String, String>) {
    if settled.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(tx) = sender.lock().unwrap().take() {
        let _ = tx.send(result);
    }
}

#[tauri::command]
async fn login_microsoft(app: AppHandle, state: State<'_, AppState>) -> Result<Session, String> {
    let Ok(data_dir) = data_dir(&app) else {
        return Ok(session_error(
            "Не удалось определить папку данных приложения.".to_string(),
        ));
    };

    if let Some(old) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
        let _ = old.close();
    }

    let oauth_state = auth::generate_oauth_state();
    let Ok(url) = tauri::Url::parse(&auth::authorize_url(&oauth_state)) else {
        return Ok(session_error(
            "Не удалось сформировать ссылку входа Microsoft.".to_string(),
        ));
    };

    let (tx, rx) = oneshot::channel::<Result<String, String>>();
    let sender: LoginSender = Arc::new(Mutex::new(Some(tx)));
    let settled = Arc::new(AtomicBool::new(false));

    let app_nav = app.clone();
    let sender_nav = sender.clone();
    let settled_nav = settled.clone();
    let state_nav = oauth_state.clone();
    let builder = WebviewWindowBuilder::new(&app, LOGIN_WINDOW_LABEL, WebviewUrl::External(url))
        .title("Вход — Microsoft")
        .inner_size(520.0, 680.0)
        .center()
        .on_navigation(move |nav_url| {
            if auth::is_oauth_redirect(nav_url) {
                let result = auth::parse_oauth_redirect(nav_url, &state_nav);
                finish_login(&sender_nav, &settled_nav, result);
                if let Some(w) = app_nav.get_webview_window(LOGIN_WINDOW_LABEL) {
                    let _ = w.close();
                }
                return false;
            }
            true
        });

    let main_win = app.get_webview_window("main");
    let build_result = if let Some(main) = main_win.as_ref() {
        builder.parent(main).and_then(|b| b.build())
    } else {
        builder.build()
    };
    let win = match build_result {
        Ok(w) => w,
        Err(e) => {
            finish_login(
                &sender,
                &settled,
                Err(format!("Не удалось открыть окно входа: {e}")),
            );
            return Ok(session_error(format!(
                "Не удалось открыть окно входа: {e}"
            )));
        }
    };

    // Detect the user closing the window manually.
    let sender_close = sender.clone();
    let settled_close = settled.clone();
    win.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            finish_login(&sender_close, &settled_close, Err(auth::cancelled_error()));
        }
    });

    // Fallback: poll the current URL in case a redirect wasn't reported to on_navigation.
    let win_poll = win.clone();
    let sender_poll = sender.clone();
    let settled_poll = settled.clone();
    let state_poll = oauth_state.clone();
    tokio::spawn(async move {
        while !settled_poll.load(Ordering::SeqCst) {
            if let Ok(current) = win_poll.url() {
                if auth::is_oauth_redirect(&current) {
                    let result = auth::parse_oauth_redirect(&current, &state_poll);
                    finish_login(&sender_poll, &settled_poll, result);
                    let _ = win_poll.close();
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });

    let code_result = match tokio::time::timeout(Duration::from_secs(LOGIN_TIMEOUT_SECS), rx).await {
        Ok(Ok(inner)) => inner,
        Ok(Err(_)) => Err(auth::cancelled_error()),
        Err(_) => {
            finish_login(&sender, &settled, Err(auth::timeout_error()));
            if let Some(w) = app.get_webview_window(LOGIN_WINDOW_LABEL) {
                let _ = w.close();
            }
            Err(auth::timeout_error())
        }
    };

    let code = match code_result {
        Ok(c) => c,
        Err(msg) => return Ok(session_error(msg)),
    };

    Ok(match auth::complete_login(&state.http, &code, &data_dir).await {
        Ok(outcome) => {
            auth::clear_offline_auth(&data_dir);
            ely::clear_auth(&data_dir);
            if let Some(saved) = auth::load_saved(&data_dir) {
                if let Err(err) = accounts::remember_ms(&data_dir, &saved) {
                    eprintln!("[vibauncher] не удалось сохранить аккаунт: {err}");
                }
            }
            *state.session.lock().unwrap() = Some(outcome.launch);
            outcome.session
        }
        Err(msg) => session_error(msg),
    })
}

#[tauri::command]
fn offline_login(app: AppHandle, state: State<AppState>, username: String) -> Session {
    let clean = username.trim();
    if clean.is_empty() || clean.chars().count() > 16 {
        return Session {
            logged_in: false,
            username: None,
            uuid: None,
            demo: false,
            offline: true,
            provider: String::new(),
            error: Some("Никнейм должен быть от 1 до 16 символов.".to_string()),
        };
    }
    let uuid = launcher::offline_uuid(clean);
    if let Ok(dir) = data_dir(&app) {
        // Offline login replaces any previously saved Microsoft / Ely.by session.
        auth::clear_ms_auth(&dir);
        ely::clear_auth(&dir);
        if let Err(e) = auth::save_offline_auth(&dir, clean, &uuid) {
            eprintln!("[vibauncher] не удалось сохранить офлайн-сессию: {e}");
        }
        if let Err(e) = accounts::remember_offline(&dir, clean, &uuid) {
            eprintln!("[vibauncher] не удалось сохранить аккаунт: {e}");
        }
    }
    let launch_session = LaunchSession {
        username: clean.to_string(),
        uuid: uuid.clone(),
        access_token: "0".to_string(),
        client_id: "0".to_string(),
        xuid: "0".to_string(),
        user_type: "mojang".to_string(),
        demo: false,
        provider: "offline".to_string(),
        expires_at_ms: 0,
    };
    *state.session.lock().unwrap() = Some(launch_session);
    Session {
        logged_in: true,
        username: Some(clean.to_string()),
        uuid: Some(uuid),
        demo: false,
        offline: true,
        provider: "offline".to_string(),
        error: None,
    }
}

/// Response of `login_elyby`; `status` is one of `ok`, `two_factor_required`,
/// `invalid_two_factor`, `invalid_credentials`, `network_error`, `error`.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElyLoginResponse {
    pub status: String,
    pub message: Option<String>,
    pub session: Option<Session>,
}

impl ElyLoginResponse {
    fn status(status: &str, message: Option<String>) -> Self {
        Self {
            status: status.to_string(),
            message,
            session: None,
        }
    }
}

#[tauri::command]
async fn login_elyby(
    app: AppHandle,
    state: State<'_, AppState>,
    username: String,
    password: String,
    two_factor_code: Option<String>,
) -> Result<ElyLoginResponse, String> {
    let data_dir = match data_dir(&app) {
        Ok(dir) => dir,
        Err(_) => {
            return Ok(ElyLoginResponse::status(
                "error",
                Some("Не удалось определить папку данных приложения.".to_string()),
            ));
        }
    };
    match ely::authenticate(
        &state.http,
        &data_dir,
        &username,
        &password,
        two_factor_code.as_deref(),
    )
    .await
    {
        ely::ElyLoginOutcome::Success(outcome) => {
            // Ely.by login replaces any previously saved Microsoft / offline session.
            auth::clear_ms_auth(&data_dir);
            auth::clear_offline_auth(&data_dir);
            if let Some(saved) = ely::load_saved(&data_dir) {
                if let Err(err) = accounts::remember_ely(&data_dir, &saved) {
                    eprintln!("[vibauncher] не удалось сохранить аккаунт: {err}");
                }
            }
            *state.session.lock().unwrap() = Some(outcome.launch);
            Ok(ElyLoginResponse {
                status: "ok".to_string(),
                message: None,
                session: Some(outcome.session),
            })
        }
        ely::ElyLoginOutcome::TwoFactorRequired => Ok(ElyLoginResponse::status(
            "two_factor_required",
            Some(
                "Аккаунт защищён двухфакторной аутентификацией. Введите код из приложения или письма."
                    .to_string(),
            ),
        )),
        ely::ElyLoginOutcome::InvalidTwoFactor => Ok(ElyLoginResponse::status(
            "invalid_two_factor",
            Some("Неверный или устаревший код двухфакторной аутентификации.".to_string()),
        )),
        ely::ElyLoginOutcome::InvalidCredentials(msg) => Ok(ElyLoginResponse::status(
            "invalid_credentials",
            Some(msg),
        )),
        ely::ElyLoginOutcome::NetworkError(msg) => {
            Ok(ElyLoginResponse::status("network_error", Some(msg)))
        }
        ely::ElyLoginOutcome::Error(msg) => Ok(ElyLoginResponse::status("error", Some(msg))),
    }
}

#[tauri::command]
async fn logout(app: AppHandle, state: State<'_, AppState>) -> Result<Session, String> {
    let current = state.session.lock().unwrap().take();
    if let Ok(dir) = data_dir(&app) {
        // Best-effort invalidation of the Ely.by token before removing the files.
        let ely_tokens = match current.as_ref() {
            Some(session) if session.provider == ely::ELY_PROVIDER => Some((
                session.access_token.clone(),
                session.client_id.clone(),
            )),
            _ => ely::load_saved(&dir).map(|s| (s.access_token, s.client_token)),
        };
        if let Some((access_token, client_token)) = ely_tokens {
            ely::invalidate(&state.http, &access_token, &client_token).await;
        }
        if let Err(err) = accounts::logout_active(&dir) {
            eprintln!("[vibauncher] не удалось выйти из аккаунта: {err}");
            auth::logout(&dir);
        }
    }
    Ok(logged_out_session())
}

// ---------------------------------------------------------------------------
// Saved accounts
// ---------------------------------------------------------------------------

#[tauri::command]
fn list_accounts(app: AppHandle) -> Result<Vec<accounts::AccountSummary>, String> {
    let dir = data_dir(&app)?;
    let _ = accounts::load_accounts(&dir);
    Ok(accounts::summaries(&dir))
}

fn offline_launch_session(username: String, uuid: String) -> LaunchSession {
    LaunchSession {
        username,
        uuid,
        access_token: "0".to_string(),
        client_id: "0".to_string(),
        xuid: "0".to_string(),
        user_type: "mojang".to_string(),
        demo: false,
        provider: "offline".to_string(),
        expires_at_ms: 0,
    }
}

#[tauri::command]
async fn switch_account(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Session, String> {
    let dir = data_dir(&app)?;
    let entry = accounts::find(&dir, &id).ok_or_else(|| "Аккаунт не найден.".to_string())?;
    let previous = accounts::active_entry(&dir);
    let revert = |dir: &Path| {
        if let Some(prev) = previous.as_ref() {
            let _ = accounts::write_active_files(dir, prev);
            let _ = accounts::set_active_id(dir, &prev.id);
        }
    };

    if let Err(err) = accounts::write_active_files(&dir, &entry) {
        return Err(err);
    }
    accounts::set_active_id(&dir, &id)?;

    match entry.provider.as_str() {
        accounts::PROVIDER_OFFLINE => {
            let offline = entry
                .offline
                .as_ref()
                .ok_or_else(|| "В сохранённом офлайн-аккаунте нет данных. Войдите заново.".to_string())?;
            let launch = offline_launch_session(offline.username.clone(), offline.uuid.clone());
            let session = public_from_launch(&launch);
            *state.session.lock().unwrap() = Some(launch);
            Ok(session)
        }
        accounts::PROVIDER_ELYBY => match ely::refresh_session(&state.http, &dir).await {
            ely::RefreshOutcome::Success(outcome) => {
                accounts::sync_active(&dir);
                let session = public_from_launch(&outcome.launch);
                *state.session.lock().unwrap() = Some(outcome.launch);
                Ok(session)
            }
            ely::RefreshOutcome::Transient(_) | ely::RefreshOutcome::Missing => {
                // Keep the stored session if refresh failed only because of the network.
                let Some(saved) = ely::load_saved(&dir) else {
                    revert(&dir);
                    return Err("Сохранённая сессия Ely.by не найдена. Войдите заново.".to_string());
                };
                let outcome = ely::outcome_from_stored(&saved);
                let session = public_from_launch(&outcome.launch);
                *state.session.lock().unwrap() = Some(outcome.launch);
                Ok(session)
            }
            ely::RefreshOutcome::Rejected(msg) => {
                let _ = accounts::remove(&dir, &id);
                revert(&dir);
                Err(msg)
            }
        },
        accounts::PROVIDER_MICROSOFT => match auth::restore_session(&state.http, &dir).await {
            Ok(Some(outcome)) => {
                accounts::sync_active(&dir);
                *state.session.lock().unwrap() = Some(outcome.launch);
                Ok(outcome.session)
            }
            Ok(None) => {
                revert(&dir);
                Err("Сохранённая сессия Microsoft не найдена. Войдите заново.".to_string())
            }
            Err(msg) => {
                revert(&dir);
                Err(format!(
                    "Не удалось войти в сохранённый аккаунт Microsoft: {msg}"
                ))
            }
        },
        other => Err(format!("Неизвестный тип аккаунта: {other}")),
    }
}

#[tauri::command]
async fn remove_account(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<Vec<accounts::AccountSummary>, String> {
    let dir = data_dir(&app)?;
    let active = accounts::load_accounts(&dir).active_id == id;
    if active {
        let current = state.session.lock().unwrap().take();
        let ely_tokens = match current.as_ref() {
            Some(session) if session.provider == ely::ELY_PROVIDER => Some((
                session.access_token.clone(),
                session.client_id.clone(),
            )),
            _ => ely::load_saved(&dir).map(|s| (s.access_token, s.client_token)),
        };
        if let Some((access_token, client_token)) = ely_tokens {
            ely::invalidate(&state.http, &access_token, &client_token).await;
        }
    }
    accounts::remove(&dir, &id)?;
    Ok(accounts::summaries(&dir))
}

// ---------------------------------------------------------------------------
// Game launch
// ---------------------------------------------------------------------------

/// Snapshot of the launch target used to record play statistics and crashes.
#[derive(Clone)]
struct LaunchMeta {
    data_dir: Option<PathBuf>,
    profile_id: String,
    profile_name: String,
    game_version: String,
    loader: String,
    started_ms: u64,
}

fn log_tail_lines(log: &Arc<Mutex<Vec<String>>>, limit: usize) -> Vec<String> {
    let buf = match log.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let start = buf.len().saturating_sub(limit);
    buf[start..].to_vec()
}

fn record_failed_launch(
    meta: &Arc<Mutex<Option<LaunchMeta>>>,
    log: &Arc<Mutex<Vec<String>>>,
    error: &str,
) {
    let Some(meta) = meta.lock().map(|slot| slot.clone()).unwrap_or(None) else {
        return;
    };
    let Some(dir) = meta.data_dir.as_ref() else {
        return;
    };
    let ended_ms = stats::now_ms().max(meta.started_ms);
    stats::record_session(
        dir,
        stats::LaunchRecord {
            profile_id: meta.profile_id,
            profile_name: meta.profile_name,
            game_version: meta.game_version,
            loader: meta.loader,
            started_ms: meta.started_ms,
            ended_ms,
            duration_ms: 0,
            exit_code: None,
            crashed: false,
            launch_failed: true,
            error: Some(error.to_string()),
            log_tail: log_tail_lines(log, 80),
            ..Default::default()
        },
    );
}

#[tauri::command]
async fn play_game(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
    quick_play: Option<String>,
) -> Result<LaunchResult, String> {
    if state.game_running.swap(true, Ordering::SeqCst) {
        return Ok(LaunchResult {
            started: false,
            error: Some("Игра уже запущена.".to_string()),
        });
    }

    // A fresh launch gets a fresh log and a fresh exit status.
    if let Ok(mut buf) = state.launch_log.lock() {
        buf.clear();
    }
    if let Ok(mut slot) = state.last_exit.lock() {
        *slot = None;
    }
    let _ = app.emit("game:launch-start", ());

    let show_on_launch = data_dir(&app)
        .map(|dir| settings::load_settings(&dir).show_logs_on_launch)
        .unwrap_or(false);
    if show_on_launch {
        show_logs_window(&app);
    }

    // Launch failures that are caused by missing prerequisites (not signed in,
    // Java missing) are reported on the main screen only.
    let running_quiet = state.game_running.clone();
    let fail_quiet = move |app: &AppHandle, msg: String| -> LaunchResult {
        running_quiet.store(false, Ordering::SeqCst);
        emit_progress(app, "error", &msg);
        LaunchResult {
            started: false,
            error: Some(msg),
        }
    };

    let launch_started_ms = stats::now_ms();
    let launch_meta: Arc<Mutex<Option<LaunchMeta>>> = Arc::new(Mutex::new(None));

    // Technical failures during preparation/launch are logged and always open
    // the logs window so the user can see what went wrong.
    let running_show = state.game_running.clone();
    let log_for_fail = state.launch_log.clone();
    let meta_for_fail = launch_meta.clone();
    let fail_show = move |app: &AppHandle, msg: String| -> LaunchResult {
        running_show.store(false, Ordering::SeqCst);
        emit_progress(app, "error", &msg);
        push_log_buf(app, &log_for_fail, format!("Ошибка запуска: {msg}"));
        record_failed_launch(&meta_for_fail, &log_for_fail, &msg);
        let _ = app.emit("game:launch-failed", msg.clone());
        show_logs_window(app);
        LaunchResult {
            started: false,
            error: Some(msg),
        }
    };

    let game_dir = default_game_dir(&app);
    let profile = match resolve_profile(&app, profile_id.as_deref()) {
        Ok(profile) => profile,
        Err(msg) => return Ok(fail_quiet(&app, msg)),
    };
    if let Ok(mut slot) = launch_meta.lock() {
        *slot = Some(LaunchMeta {
            data_dir: data_dir(&app).ok(),
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            game_version: profile.game_version.clone(),
            loader: profile.loader.clone(),
            started_ms: launch_started_ms,
        });
    }
    let quick_play = quick_play
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let session_opt = state.session.lock().unwrap().clone();
    let Some(mut session) = session_opt else {
        return Ok(fail_quiet(
            &app,
            "Сначала войдите (офлайн, через Microsoft или Ely.by).".to_string(),
        ));
    };

    // Refresh the session silently if the access token is expiring.
    let expiring = session.expires_at_ms == 0
        || session.expires_at_ms <= auth::now_ms().saturating_add(60_000);
    if session.provider == "microsoft" && session.access_token != "0" && expiring {
        let refreshed = match data_dir(&app) {
            Ok(dir) => auth::restore_session(&state.http, &dir).await,
            Err(_) => Ok(None),
        };
        match refreshed {
            Ok(Some(outcome)) => {
                session = outcome.launch.clone();
                *state.session.lock().unwrap() = Some(outcome.launch);
                if let Ok(dir) = data_dir(&app) {
                    accounts::sync_active(&dir);
                }
            }
            _ => {
                return Ok(fail_show(
                    &app,
                    "Не удалось обновить сессию Microsoft. Войдите заново.".to_string(),
                ));
            }
        }
    } else if session.provider == ely::ELY_PROVIDER && expiring {
        if let Ok(dir) = data_dir(&app) {
            match ely::refresh_session(&state.http, &dir).await {
                ely::RefreshOutcome::Success(outcome) => {
                    session = outcome.launch.clone();
                    *state.session.lock().unwrap() = Some(outcome.launch);
                    accounts::sync_active(&dir);
                }
                ely::RefreshOutcome::Rejected(msg) => {
                    accounts::forget_active(&dir);
                    return Ok(fail_show(&app, msg));
                }
                ely::RefreshOutcome::Transient(msg) => {
                    // A network problem must not block the launch: the existing
                    // token may still be valid enough to start the game.
                    let warning = format!(
                        "Не удалось обновить токен Ely.by ({msg}). Запуск с текущим токеном."
                    );
                    push_log(&app, &state, &warning);
                    let _ = app.emit("game:notice", warning);
                }
                ely::RefreshOutcome::Missing => {
                    push_log(
                        &app,
                        &state,
                        "Сохранённая сессия Ely.by не найдена — запуск с текущим токеном.",
                    );
                }
            }
        }
    }

    let _ = app.emit(
        "game:progress",
        ProgressPayload {
            stage: "java".to_string(),
            label: "Проверка Java…".to_string(),
            progress: -1,
            total: -1,
        },
    );

    // Resolve the launch version, installing the selected mod loader if needed.
    let mut version = if profile.version_id.trim().is_empty() {
        profile.game_version.trim().to_string()
    } else {
        profile.version_id.trim().to_string()
    };
    if version.is_empty() {
        version = DEFAULT_VERSION_ID.to_string();
    }
    let loader_json_missing = !installer::version_json_path(&game_dir, &version).is_file();
    if loader_json_missing && profile.loader == "fabric" {
        let app_cb = app.clone();
        let progress = move |payload: ProgressPayload| {
            let _ = app_cb.emit("game:progress", payload);
        };
        match mods::install_fabric(
            &state.http,
            &game_dir,
            &profile.game_version,
            Some(profile.loader_version.as_str()),
            &progress,
        )
        .await
        {
            Ok(id) => version = id,
            Err(err) => return Ok(fail_show(&app, err)),
        }
    }
    if loader_json_missing && profile.loader == "quilt" {
        let app_cb = app.clone();
        let progress = move |payload: ProgressPayload| {
            let _ = app_cb.emit("game:progress", payload);
        };
        match mods::install_quilt(
            &state.http,
            &game_dir,
            &profile.game_version,
            Some(profile.loader_version.as_str()),
            &progress,
        )
        .await
        {
            Ok(id) => version = id,
            Err(err) => return Ok(fail_show(&app, err)),
        }
    }

    let required_java = installer::required_java_major(&state.http, &game_dir, &version)
        .await
        .ok()
        .flatten();

    if loader_json_missing && profile.loader == "forge" {
        let java_res = ensure_java_for_app(&app, state.inner(), required_java).await;
        let Some(java_path) = java_res.path else {
            let msg = java_res
                .hint
                .unwrap_or_else(|| "Для установки Forge нужна Java.".to_string());
            return Ok(fail_quiet(&app, msg));
        };
        let app_cb = app.clone();
        let progress = move |payload: ProgressPayload| {
            let _ = app_cb.emit("game:progress", payload);
        };
        match mods::install_forge(
            &state.http,
            &game_dir,
            &java_path,
            &profile.game_version,
            &profile.loader_version,
            &progress,
        )
        .await
        {
            Ok(id) => version = id,
            Err(err) => return Ok(fail_show(&app, err)),
        }
    }
    if loader_json_missing && profile.loader == "neoforge" {
        let java_res = ensure_java_for_app(&app, state.inner(), required_java).await;
        let Some(java_path) = java_res.path else {
            let msg = java_res
                .hint
                .unwrap_or_else(|| "Для установки NeoForge нужна Java.".to_string());
            return Ok(fail_quiet(&app, msg));
        };
        let app_cb = app.clone();
        let progress = move |payload: ProgressPayload| {
            let _ = app_cb.emit("game:progress", payload);
        };
        match mods::install_neoforge(
            &state.http,
            &game_dir,
            &java_path,
            &profile.game_version,
            &profile.loader_version,
            &progress,
        )
        .await
        {
            Ok(id) => version = id,
            Err(err) => return Ok(fail_show(&app, err)),
        }
    }
    if loader_json_missing && profile.loader == "optifine" {
        let java_res = ensure_java_for_app(&app, state.inner(), required_java).await;
        let Some(java_path) = java_res.path else {
            let msg = java_res
                .hint
                .unwrap_or_else(|| "Для установки OptiFine нужна Java.".to_string());
            return Ok(fail_quiet(&app, msg));
        };
        let app_cb = app.clone();
        let progress = move |payload: ProgressPayload| {
            let _ = app_cb.emit("game:progress", payload);
        };
        match mods::install_optifine(
            &state.http,
            &game_dir,
            &java_path,
            &profile.game_version,
            &profile.loader_version,
            &progress,
        )
        .await
        {
            Ok(id) => version = id,
            Err(err) => return Ok(fail_show(&app, err)),
        }
    }

    let required_java = match required_java {
        Some(major) => Some(major),
        None => installer::required_java_major(&state.http, &game_dir, &version)
            .await
            .ok()
            .flatten(),
    };
    let java_res = ensure_java_for_app(&app, state.inner(), required_java).await;
    let Some(java_path) = java_res.path else {
        let msg = java_res
            .hint
            .unwrap_or_else(|| "Подходящая Java не найдена.".to_string());
        return Ok(fail_quiet(&app, msg));
    };

    // Verify/download game files (version json, client jar, libraries, assets).
    let app_for_install = app.clone();
    if let Err(err) = installer::ensure_installed(
        game_dir.clone(),
        version.clone(),
        move |payload| {
            let _ = app_for_install.emit("game:progress", payload);
        },
    )
    .await
    {
        return Ok(fail_show(&app, format!("Ошибка установки: {err}")));
    }

    emit_progress(&app, "launch", &format!("Запуск Minecraft {version}…"));

    // Ely.by skins: launch with authlib-injector when signed in through Ely.by
    // and the global toggle is on. Failures are non-fatal (game starts without it).
    let mut javaagent: Option<String> = None;
    if session.provider == ely::ELY_PROVIDER {
        let skins_enabled = data_dir(&app)
            .map(|dir| settings::load_settings(&dir).elyby_skins)
            .unwrap_or(true);
        if skins_enabled {
            if let Ok(dir) = data_dir(&app) {
                emit_progress(&app, "elyby", "Подготовка скинов Ely.by…");
                match ely::ensure_injector(&state.http, &dir).await {
                    Ok(path) => {
                        let arg = format!("-javaagent:{}=ely.by", path.display());
                        push_log(&app, &state, format!("Скины Ely.by: {arg}"));
                        javaagent = Some(arg);
                    }
                    Err(err) => {
                        let warning = format!(
                            "{err}. Игра запустится без скинов Ely.by — проверьте интернет и перезапустите игру."
                        );
                        push_log(&app, &state, warning.clone());
                        let _ = app.emit("game:notice", warning);
                    }
                }
            }
        } else {
            push_log(&app, &state, "Показ скинов Ely.by отключён в настройках.");
        }
    }

    let instance_dir = profiles::instance_dir(&game_dir, &profile);

    // Optional pre-launch backup (automatic backups rotate separately from manual ones).
    if let Ok(dir) = data_dir(&app) {
        let launch_settings = settings::load_settings(&dir);
        if launch_settings.auto_backup_before_launch {
            emit_progress(&app, "backup", "Резервная копия перед запуском…");
            let backup_profile = profile.clone();
            let backup_instance = instance_dir.clone();
            let backup_scope = launch_settings.auto_backup_scope.clone();
            let keep = launch_settings.backup_keep;
            let backup_result = tokio::task::spawn_blocking(move || {
                backups::create_auto_backup(&dir, &backup_instance, &backup_profile, &backup_scope, keep)
            })
            .await;
            match backup_result {
                Ok(Ok(entry)) => {
                    push_log(&app, &state, format!("Автобэкап перед запуском: {}", entry.name));
                }
                Ok(Err(err)) => {
                    let warning = format!("Автобэкап перед запуском не создан: {err}");
                    push_log(&app, &state, warning.clone());
                    let _ = app.emit("game:notice", warning);
                }
                Err(err) => {
                    let warning = format!("Автобэкап перед запуском не создан: {err}");
                    push_log(&app, &state, warning.clone());
                    let _ = app.emit("game:notice", warning);
                }
            }
        }
    }

    let options = launcher::LaunchOptions {
        version_id: version.clone(),
        instance_dir,
        min_memory_mb: profile.min_memory_mb,
        max_memory_mb: profile.max_memory_mb,
        width: profile.width,
        height: profile.height,
        extra_jvm_args: profiles::split_args(&profile.jvm_args),
        extra_game_args: profiles::split_args(&profile.game_args),
        quick_play_multiplayer: quick_play,
        javaagent,
    };

    let app_for_log = app.clone();
    let log_for_lines = state.launch_log.clone();
    let app_for_exit = app.clone();
    let running_flag = state.game_running.clone();
    let log_for_exit = state.launch_log.clone();
    let last_exit_slot = state.last_exit.clone();
    let meta_for_exit = launch_meta.clone();
    let game_dir_for_exit = game_dir.clone();

    match launcher::launch_game(
        game_dir,
        java_path,
        session,
        options,
        move |line| {
            push_log_buf(&app_for_log, &log_for_lines, line);
        },
        move |exit| {
            running_flag.store(false, Ordering::SeqCst);
            let crashed = exit.code != Some(0);
            if app_for_exit
                .state::<AppState>()
                .hidden_for_game
                .swap(false, Ordering::SeqCst)
            {
                show_main_window(&app_for_exit);
            }
            let summary = if crashed {
                match (exit.code, exit.signal.as_deref()) {
                    (Some(code), _) => {
                        format!("Игра аварийно завершилась (код выхода: {code}).")
                    }
                    (None, Some(sig)) => format!("Игра аварийно завершилась (сигнал: {sig})."),
                    (None, None) => "Игра аварийно завершилась.".to_string(),
                }
            } else {
                "Игра завершена (код выхода: 0).".to_string()
            };
            push_log_buf(&app_for_exit, &log_for_exit, summary);
            if let Ok(mut slot) = last_exit_slot.lock() {
                *slot = Some(exit.clone());
            }
            let ended_ms = stats::now_ms();
            if let Some(meta) = meta_for_exit.lock().map(|slot| slot.clone()).unwrap_or(None) {
                let compat_dir = meta.data_dir.clone();
                let compat_profile_id = meta.profile_id.clone();
                let compat_loader = meta.loader.clone();
                let compat_version = meta.game_version.clone();
                if let Some(dir) = meta.data_dir.as_ref() {
                    let exit_code = exit.code;
                    stats::record_session(
                        dir,
                        stats::LaunchRecord {
                            profile_id: meta.profile_id,
                            profile_name: meta.profile_name,
                            game_version: meta.game_version,
                            loader: meta.loader,
                            started_ms: meta.started_ms,
                            ended_ms,
                            duration_ms: ended_ms.saturating_sub(meta.started_ms),
                            exit_code,
                            crashed,
                            launch_failed: false,
                            error: if crashed && exit_code.is_none() {
                                exit.signal
                                    .as_ref()
                                    .map(|signal| format!("Сигнал: {signal}"))
                            } else {
                                None
                            },
                            log_tail: log_tail_lines(&log_for_exit, 60),
                            ..Default::default()
                        },
                    );
                }
                // Remember dependencies that were missing from Modrinth after a
                // successful launch; an actual crash clears the confirmation.
                if let Some(data_dir) = compat_dir {
                    let effective_instance = profiles::load_profiles(&data_dir)
                        .profiles
                        .into_iter()
                        .find(|p| p.id == compat_profile_id)
                        .map(|p| profiles::instance_dir(&game_dir_for_exit, &p))
                        .unwrap_or_else(|| {
                            let temp = Profile {
                                id: compat_profile_id.clone(),
                                loader: compat_loader,
                                game_version: compat_version,
                                separate_dir: true,
                                ..Profile::default()
                            };
                            profiles::instance_dir(&game_dir_for_exit, &temp)
                        });
                    if crashed {
                        compat::clear_profile_confirmed(&data_dir, &compat_profile_id);
                    } else {
                        compat::confirm_profile_missing(
                            &data_dir,
                            &compat_profile_id,
                            &effective_instance,
                        );
                    }
                }
            }
            // The world is closed with the game, so UPnP and Porthole are no longer needed.
            tauri::async_runtime::spawn(async {
                tokio::join!(network::cleanup_mappings(), porthole::stop_all());
            });
            let _ = app_for_exit.emit("game:exit", exit.clone());
            // Crashes always bring the logs window to the front.
            if crashed {
                show_logs_window(&app_for_exit);
            }
        },
    )
    .await
    {
        Ok(pid) => {
            push_log(
                &app,
                &state,
                format!("Процесс игры запущен (PID: {pid})"),
            );
            let hide_while_playing = data_dir(&app)
                .map(|dir| settings::load_settings(&dir).hide_to_tray_while_game_running)
                .unwrap_or(false);
            if hide_while_playing {
                window_state::hide_for_game(&app);
            }
            Ok(LaunchResult {
                started: true,
                error: None,
            })
        }
        Err(err) => Ok(fail_show(&app, err)),
    }
}

// ---------------------------------------------------------------------------
// Play statistics (idea 13)
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_play_stats(app: AppHandle) -> Result<stats::PlayStats, String> {
    let dir = data_dir(&app)?;
    Ok(stats::play_stats(&dir))
}

#[tauri::command]
fn clear_play_stats(app: AppHandle) -> Result<stats::PlayStats, String> {
    let dir = data_dir(&app)?;
    stats::clear_stats(&dir)?;
    Ok(stats::play_stats(&dir))
}

#[tauri::command]
fn remove_launch_session(app: AppHandle, id: u64) -> Result<stats::PlayStats, String> {
    let dir = data_dir(&app)?;
    if !stats::remove_session(&dir, id)? {
        return Err("Запись запуска не найдена.".to_string());
    }
    Ok(stats::play_stats(&dir))
}

// ---------------------------------------------------------------------------
// Crashes (idea 4)
// ---------------------------------------------------------------------------

#[tauri::command]
async fn list_crashes(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<Vec<crashes::CrashEntry>, String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    let sessions = stats::sessions(&data);
    tokio::task::spawn_blocking(move || {
        crashes::list_crashes(&instance_dir, &sessions, &profile.id)
    })
    .await
    .map_err(|e| format!("Не удалось получить список крашей: {e}"))
}

#[tauri::command]
async fn read_crash_text(
    app: AppHandle,
    profile_id: Option<String>,
    source: String,
    name: String,
) -> Result<String, String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    let sessions = stats::sessions(&data);
    tokio::task::spawn_blocking(move || {
        crashes::read_crash_text(&instance_dir, &source, &name, &sessions)
    })
    .await
    .map_err(|e| format!("Не удалось прочитать краш-репорт: {e}"))?
}

#[tauri::command]
async fn delete_crash(
    app: AppHandle,
    profile_id: Option<String>,
    source: String,
    name: String,
) -> Result<Vec<crashes::CrashEntry>, String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    tokio::task::spawn_blocking(move || {
        crashes::delete_crash(&instance_dir, &source, &name)?;
        let sessions = stats::sessions(&data);
        Ok(crashes::list_crashes(&instance_dir, &sessions, &profile.id))
    })
    .await
    .map_err(|e| format!("Не удалось удалить краш-репорт: {e}"))?
}

// ---------------------------------------------------------------------------
// Storage usage (idea 11)
// ---------------------------------------------------------------------------

#[tauri::command]
async fn get_storage_report(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<maintenance::StorageReport, String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    tokio::task::spawn_blocking(move || maintenance::storage_report(&data, &game_dir, &profile))
        .await
        .map_err(|e| format!("Не удалось рассчитать размеры папок: {e}"))
}

#[tauri::command]
fn open_storage_folder(
    app: AppHandle,
    profile_id: Option<String>,
    target: String,
) -> Result<(), String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let path = maintenance::resolve_storage_target(&data, &game_dir, &profile, &target)?;
    maintenance::open_folder(&path)
}

/// Version id whose files are checked/repaired for a profile.
fn version_to_check(profile: &Profile) -> String {
    let version = profile.version_id.trim();
    if !version.is_empty() {
        return version.to_string();
    }
    let game_version = profile.game_version.trim();
    if !game_version.is_empty() {
        return game_version.to_string();
    }
    DEFAULT_VERSION_ID.to_string()
}

// ---------------------------------------------------------------------------
// File integrity check (idea 11)
// ---------------------------------------------------------------------------

#[tauri::command]
async fn check_game_files(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<installer::FileCheckReport, String> {
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let version = version_to_check(&profile);
    tokio::task::spawn_blocking(move || installer::check_installed(&game_dir, &version))
        .await
        .map_err(|e| format!("Не удалось проверить файлы игры: {e}"))
}

#[tauri::command]
async fn repair_game_files(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<installer::FileCheckReport, String> {
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let version = version_to_check(&profile);
    let app_cb = app.clone();
    let progress = move |payload: ProgressPayload| {
        let _ = app_cb.emit("files:progress", payload);
    };
    installer::ensure_installed(game_dir.clone(), version.clone(), progress)
        .await
        .map_err(|e| format!("Не удалось восстановить файлы игры: {e}"))?;
    tokio::task::spawn_blocking(move || installer::check_installed(&game_dir, &version))
        .await
        .map_err(|e| format!("Не удалось проверить файлы игры: {e}"))
}

#[tauri::command]
fn clear_content_cache(app: AppHandle) -> Result<u64, String> {
    let dir = data_dir(&app)?;
    Ok(maintenance::clear_content_cache(&dir))
}

#[tauri::command]
fn get_system_memory() -> Result<u64, String> {
    system_total_memory_bytes()
}

#[tauri::command]
async fn check_profile_compat(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
) -> Result<compat::CompatReport, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    Ok(compat::check_profile_compat(&state.http, &dir, &instance_dir, &profile).await)
}

#[tauri::command]
async fn get_system_specs() -> Result<modpack::SystemSpecs, String> {
    tokio::task::spawn_blocking(modpack::detect_system_specs)
        .await
        .map_err(|e| format!("Не удалось определить характеристики компьютера: {e}"))
}

#[tauri::command]
fn plan_modpack(
    goal: String,
    tier: String,
    loader: String,
    total_ram_mb: Option<u64>,
    cpu_cores: Option<u32>,
    gpu_discrete: Option<bool>,
) -> Result<Vec<modpack::CatalogMod>, String> {
    modpack::plan_modpack_for_hardware(
        &goal,
        &tier,
        &loader,
        total_ram_mb,
        cpu_cores,
        gpu_discrete,
    )
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallMissingModResult {
    summary: modpack::ModpackInstallSummary,
    report: compat::CompatReport,
}

#[tauri::command]
async fn install_missing_mod(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
    mod_id: String,
) -> Result<InstallMissingModResult, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    let summary = modpack::install_missing_mod(
        &state.http,
        &game_dir,
        &dir,
        &instance_dir,
        &profile.id,
        &profile.loader,
        &profile.game_version,
        &mod_id,
    )
    .await;
    let report = compat::check_profile_compat(&state.http, &dir, &instance_dir, &profile).await;
    Ok(InstallMissingModResult { summary, report })
}

#[tauri::command]
async fn audit_modpack_optimizations(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<modpack::OptimizationAudit, String> {
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    tokio::task::spawn_blocking(move || {
        let specs = modpack::detect_system_specs();
        modpack::audit_optimizations(
            &instance_dir,
            &profile.id,
            &profile.loader,
            &profile.game_version,
            &specs.tier,
            Some(specs.total_ram_mb),
            Some(specs.cpu_cores),
            Some(specs.gpu_discrete),
        )
    })
    .await
    .map_err(|e| format!("Не удалось проверить оптимизации: {e}"))?
}

#[tauri::command]
async fn install_ready_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    version_id: String,
    project_title: Option<String>,
    profile_name: Option<String>,
    max_memory_mb: Option<u32>,
) -> Result<ContentInstallResult, String> {
    let game_dir = default_game_dir(&app);
    let data = data_dir(&app)?;
    let app_event = app.clone();
    let on_progress = move |payload: ContentProgressPayload| {
        let _ = app_event.emit("content:progress", payload);
    };
    let result = content::install_ready_modpack(
        &state.http,
        &game_dir,
        &data,
        &version_id,
        project_title.as_deref(),
        profile_name.as_deref(),
        max_memory_mb,
        &on_progress,
    )
    .await?;
    let _ = app.emit("content:installed", &result);
    Ok(result)
}

/// Latest diagnosis for the logs window (used right after a crash/failed launch).
#[tauri::command]
async fn latest_crash_diagnosis(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<Option<crashes::CrashEntry>, String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    tokio::task::spawn_blocking(move || {
        let sessions = stats::sessions(&data);
        let mut entries = crashes::list_crashes(&instance_dir, &sessions, &profile.id);
        Ok(entries.drain(..).next())
    })
    .await
    .map_err(|e| format!("Не удалось получить диагностику краша: {e}"))?
}

#[tauri::command]
async fn install_modpack_mods(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    slugs: Vec<String>,
) -> Result<modpack::ModpackInstallSummary, String> {
    let game_dir = default_game_dir(&app);
    let dir = data_dir(&app)?;
    let profile = resolve_profile(&app, Some(&profile_id))?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    let app_event = app.clone();
    let on_event = move |payload: modpack::ModpackProgressPayload| {
        let _ = app_event.emit("modpack:progress", payload);
    };
    let app_content = app.clone();
    let on_content = move |payload: ContentProgressPayload| {
        let _ = app_content.emit("content:progress", payload);
    };
    Ok(modpack::install_mods(
        &state.http,
        &game_dir,
        &dir,
        &instance_dir,
        &profile.id,
        &profile.loader,
        &profile.game_version,
        &slugs,
        &on_event,
        &on_content,
    )
    .await)
}

#[cfg(target_os = "windows")]
fn system_total_memory_bytes() -> Result<u64, String> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 {
        return Err("Не удалось определить объём оперативной памяти.".to_string());
    }
    Ok(status.ullTotalPhys)
}

#[cfg(not(target_os = "windows"))]
fn system_total_memory_bytes() -> Result<u64, String> {
    Err("Определение ОЗУ поддерживается только в Windows.".to_string())
}

// ---------------------------------------------------------------------------
// Backups (idea 5)
// ---------------------------------------------------------------------------

#[tauri::command]
async fn list_backups(
    app: AppHandle,
    profile_id: Option<String>,
) -> Result<Vec<backups::BackupEntry>, String> {
    let data = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    tokio::task::spawn_blocking(move || backups::list_backups(&data, &profile.id))
        .await
        .map_err(|e| format!("Не удалось получить список резервных копий: {e}"))?
}

#[tauri::command]
async fn create_backup(
    app: AppHandle,
    profile_id: Option<String>,
    scope: String,
) -> Result<Vec<backups::BackupEntry>, String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    tokio::task::spawn_blocking(move || -> Result<Vec<backups::BackupEntry>, String> {
        backups::create_backup(&data, &instance_dir, &profile, &scope)?;
        backups::list_backups(&data, &profile.id)
    })
    .await
    .map_err(|e| format!("Не удалось создать резервную копию: {e}"))?
}

#[tauri::command]
async fn restore_backup(
    app: AppHandle,
    profile_id: Option<String>,
    name: String,
) -> Result<backups::BackupRestoreResult, String> {
    let data = data_dir(&app)?;
    let game_dir = default_game_dir(&app);
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let instance_dir = profiles::instance_dir(&game_dir, &profile);
    let profile_id = profile.id;
    tokio::task::spawn_blocking(move || {
        backups::restore_backup(&data, &instance_dir, &profile_id, &name)
    })
    .await
    .map_err(|e| format!("Не удалось восстановить резервную копию: {e}"))?
}

#[tauri::command]
async fn delete_backup(
    app: AppHandle,
    profile_id: Option<String>,
    name: String,
) -> Result<Vec<backups::BackupEntry>, String> {
    let data = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    tokio::task::spawn_blocking(move || backups::delete_backup(&data, &profile.id, &name))
        .await
        .map_err(|e| format!("Не удалось удалить резервную копию: {e}"))?
}

#[tauri::command]
fn open_backups_folder(app: AppHandle, profile_id: Option<String>) -> Result<(), String> {
    let data = data_dir(&app)?;
    let profile = resolve_profile(&app, profile_id.as_deref())?;
    let dir = backups::ensure_backups_dir(&data, &profile.id)?;
    maintenance::open_folder(&dir)
}

// ---------------------------------------------------------------------------
// Tray (idea 12)
// ---------------------------------------------------------------------------

fn show_main_window(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.hidden_for_game.store(false, Ordering::SeqCst);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .manage(AppState::default())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let show_item = MenuItemBuilder::with_id("tray_show", "Открыть Vibauncher").build(app)?;
            let play_item = MenuItemBuilder::with_id("tray_play", "▶ Играть").build(app)?;
            let separator = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItemBuilder::with_id("tray_quit", "Выход").build(app)?;
            let menu = MenuBuilder::new(app)
                .item(&show_item)
                .item(&play_item)
                .item(&separator)
                .item(&quit_item)
                .build()?;
            let mut tray = TrayIconBuilder::with_id("vibauncher-tray")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("Vibauncher")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "tray_show" => show_main_window(app),
                    "tray_play" => {
                        show_main_window(app);
                        let _ = app.emit("tray:play", ());
                    }
                    "tray_quit" => {
                        app.state::<AppState>().quitting.store(true, Ordering::SeqCst);
                        window_state::persist_from_app(app);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            if tray.build(app).is_ok() {
                app.state::<AppState>()
                    .tray_ready
                    .store(true, Ordering::SeqCst);
            }
            window_state::restore(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    window_state::persist(window, window.state::<AppState>().inner());
                    let state = window.state::<AppState>();
                    let close_to_tray = window
                        .app_handle()
                        .path()
                        .app_data_dir()
                        .map(|dir| settings::load_settings(&dir).close_to_tray)
                        .unwrap_or(true);
                    if close_to_tray
                        && !state.quitting.load(Ordering::SeqCst)
                        && state.tray_ready.load(Ordering::SeqCst)
                    {
                        api.prevent_close();
                        state.hidden_for_game.store(false, Ordering::SeqCst);
                        let _ = window.hide();
                    }
                }
                WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                    window_state::persist(window, window.state::<AppState>().inner());
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_default_game_dir,
            find_java,
            ensure_java,
            open_java_download,
            list_versions,
            get_version_details,
            list_loaders,
            install_loader,
            get_profiles,
            save_profile,
            delete_profile,
            set_active_profile,
            duplicate_profile,
            get_settings,
            save_settings,
            open_logs_window,
            get_launch_log,
            clear_launch_log,
            get_game_status,
            open_external_url,
            search_content,
            list_content_versions,
            list_content_categories,
            install_content,
            list_installed_content,
            delete_installed_content,
            set_content_enabled,
            check_content_updates,
            import_local_content,
            import_local_modpack,
            pick_modpack_file,
            pick_game_folder,
            get_servers,
            save_server,
            delete_server,
            ping_server,
            list_worlds,
            delete_world,
            list_screenshots,
            delete_screenshot,
            open_game_folder,
            get_session,
            login_microsoft,
            login_elyby,
            offline_login,
            logout,
            list_accounts,
            switch_account,
            remove_account,
            play_game,
            get_play_stats,
            clear_play_stats,
            remove_launch_session,
            list_crashes,
            read_crash_text,
            delete_crash,
            get_storage_report,
            open_storage_folder,
            clear_content_cache,
            get_system_memory,
            check_profile_compat,
            get_system_specs,
            plan_modpack,
            audit_modpack_optimizations,
            install_ready_modpack,
            install_missing_mod,
            latest_crash_diagnosis,
            install_modpack_mods,
            check_game_files,
            repair_game_files,
            list_backups,
            create_backup,
            restore_backup,
            delete_backup,
            open_backups_folder,
            network::network_status,
            network::detect_lan_port,
            network::open_lan_port,
            network::close_lan_port,
            network::close_all_lan_ports,
            porthole::porthole_status,
            porthole::porthole_start_host,
            porthole::porthole_stop_host,
            porthole::porthole_join,
            porthole::porthole_stop_join,
            updater::check_for_update,
            updater::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            tauri::RunEvent::ExitRequested { .. } => {
                window_state::persist_from_app(app);
            }
            tauri::RunEvent::Exit => {
                window_state::persist_from_app(app);
                tauri::async_runtime::block_on(async {
                    let _ = tokio::time::timeout(Duration::from_secs(3), async {
                        tokio::join!(network::cleanup_mappings(), porthole::stop_all());
                    })
                    .await;
                });
            }
            _ => {}
        });
}
