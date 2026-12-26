//! Remember the main window size, position, maximized and fullscreen state.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow, Window};

use crate::AppState;

pub const WINDOW_STATE_FILE_NAME: &str = "window-state.json";
const MIN_WIDTH: u32 = 780;
const MIN_HEIGHT: u32 = 560;
const DEFAULT_WIDTH: u32 = 1000;
const DEFAULT_HEIGHT: u32 = 700;
const MIN_VISIBLE_WIDTH: i64 = 120;
const MIN_VISIBLE_HEIGHT: i64 = 80;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedWindowState {
    pub width: u32,
    pub height: u32,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl Default for SavedWindowState {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            x: None,
            y: None,
            maximized: false,
            fullscreen: false,
        }
    }
}

pub fn window_state_path(data_dir: &Path) -> PathBuf {
    data_dir.join(WINDOW_STATE_FILE_NAME)
}

pub fn load_window_state(data_dir: &Path) -> Option<SavedWindowState> {
    let raw = fs::read_to_string(window_state_path(data_dir)).ok()?;
    let parsed: SavedWindowState = serde_json::from_str(&raw).ok()?;
    Some(sanitize(parsed))
}

fn sanitize(mut state: SavedWindowState) -> SavedWindowState {
    state.width = state.width.clamp(MIN_WIDTH, 16_384);
    state.height = state.height.clamp(MIN_HEIGHT, 16_384);
    if state.x.is_none() || state.y.is_none() {
        state.x = None;
        state.y = None;
    }
    state
}

pub fn save_window_state(data_dir: &Path, state: &SavedWindowState) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| format!("Ошибка сериализации состояния окна: {e}"))?;
    let path = window_state_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось сохранить состояние окна: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Не удалось сохранить состояние окна: {e}"))?;
    Ok(())
}

/// Returns true when at least a small part of the window stays visible on one
/// of the connected monitors (protects from unplugged displays).
fn position_is_visible(window: &WebviewWindow, x: i32, y: i32, width: u32, height: u32) -> bool {
    let Ok(monitors) = window.available_monitors() else {
        return false;
    };
    if monitors.is_empty() {
        return false;
    }
    let (x1, y1) = (x as i64, y as i64);
    let (x2, y2) = (x1 + width as i64, y1 + height as i64);
    for monitor in monitors {
        let pos = monitor.position();
        let size = monitor.size();
        let (mx1, my1) = (pos.x as i64, pos.y as i64);
        let (mx2, my2) = (mx1 + size.width as i64, my1 + size.height as i64);
        let overlap_x = x2.min(mx2) - x1.max(mx1);
        let overlap_y = y2.min(my2) - y1.max(my1);
        if overlap_x >= MIN_VISIBLE_WIDTH && overlap_y >= MIN_VISIBLE_HEIGHT {
            return true;
        }
    }
    false
}

/// Applies the saved state to the main window at startup. Sizes and positions
/// are clamped and checked against the currently connected monitors.
pub fn restore(app: &AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let Some(state) = load_window_state(&dir) else {
        return;
    };
    if let Ok(mut slot) = app.state::<AppState>().window_state.lock() {
        *slot = Some(state.clone());
    }
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let size = PhysicalSize::new(state.width, state.height);
    let _ = window.set_size(size);
    if let (Some(x), Some(y)) = (state.x, state.y) {
        if position_is_visible(&window, x, y, state.width, state.height) {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
    }
    if state.fullscreen {
        let _ = window.set_fullscreen(true);
    } else if state.maximized {
        let _ = window.maximize();
    }
}

/// Reads the current geometry and persists it to disk when it changed.
pub fn persist(window: &Window, state: &AppState) {
    let Ok(dir) = window.app_handle().path().app_data_dir() else {
        return;
    };
    persist_measured(
        &dir,
        state,
        window.is_fullscreen().unwrap_or(false),
        window.is_maximized().unwrap_or(false),
        window.is_minimized().unwrap_or(false),
        window.outer_size().ok(),
        window.outer_position().ok(),
    );
}

/// Same as `persist`, for callers holding a `WebviewWindow`.
pub fn persist_webview(window: &WebviewWindow, state: &AppState) {
    let Ok(dir) = window.app_handle().path().app_data_dir() else {
        return;
    };
    persist_measured(
        &dir,
        state,
        window.is_fullscreen().unwrap_or(false),
        window.is_maximized().unwrap_or(false),
        window.is_minimized().unwrap_or(false),
        window.outer_size().ok(),
        window.outer_position().ok(),
    );
}

fn persist_measured(
    dir: &Path,
    state: &AppState,
    fullscreen: bool,
    maximized: bool,
    minimized: bool,
    size: Option<PhysicalSize<u32>>,
    pos: Option<PhysicalPosition<i32>>,
) {
    let mut saved = state
        .window_state
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .or_else(|| load_window_state(dir))
        .unwrap_or_default();

    // While maximized/fullscreen/minimized the outer geometry does not
    // represent the normal window; keep the last known normal size/position.
    if !fullscreen && !maximized && !minimized {
        if let Some(size) = size {
            if size.width >= MIN_WIDTH && size.height >= MIN_HEIGHT {
                saved.width = size.width.min(16_384);
                saved.height = size.height.min(16_384);
            }
        }
        if let Some(pos) = pos {
            saved.x = Some(pos.x);
            saved.y = Some(pos.y);
        }
    }
    saved.maximized = maximized;
    saved.fullscreen = fullscreen;
    let saved = sanitize(saved);

    let same = state
        .window_state
        .lock()
        .ok()
        .map(|slot| slot.as_ref() == Some(&saved))
        .unwrap_or(false);
    if same && window_state_path(dir).is_file() {
        return;
    }
    if let Err(err) = save_window_state(dir, &saved) {
        eprintln!("[vibauncher] {err}");
        return;
    }
    if let Ok(mut slot) = state.window_state.lock() {
        *slot = Some(saved);
    }
}

/// Persists the main window state (used on exit events).
pub fn persist_from_app(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let state = app.state::<AppState>();
        persist_webview(&window, &state);
    }
}

/// Marks that the launcher hid the window for the duration of the game.
pub fn hide_for_game(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.quitting.load(Ordering::SeqCst) || !state.tray_ready.load(Ordering::SeqCst) {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        state.hidden_for_game.store(true, Ordering::SeqCst);
        let _ = window.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_dir() -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-window-state-{}-{}",
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn roundtrip_keeps_geometry_and_flags() {
        let dir = temp_dir();
        let state = SavedWindowState {
            width: 1280,
            height: 800,
            x: Some(-1200),
            y: Some(40),
            maximized: true,
            fullscreen: false,
        };
        save_window_state(&dir, &state).unwrap();
        assert_eq!(load_window_state(&dir), Some(state));
        let raw = fs::read_to_string(window_state_path(&dir)).unwrap();
        assert!(raw.contains("\"width\": 1280"));
        assert!(raw.contains("\"maximized\": true"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_broken_file_is_ignored_and_sizes_are_clamped() {
        let dir = temp_dir();
        assert_eq!(load_window_state(&dir), None);
        fs::create_dir_all(&dir).unwrap();
        fs::write(window_state_path(&dir), "{ nope").unwrap();
        assert_eq!(load_window_state(&dir), None);
        let tiny = sanitize(SavedWindowState {
            width: 100,
            height: 100,
            x: None,
            y: Some(10),
            ..Default::default()
        });
        assert_eq!(tiny.width, MIN_WIDTH);
        assert_eq!(tiny.height, MIN_HEIGHT);
        assert_eq!(tiny.x, None);
        assert_eq!(tiny.y, None);
        let huge = sanitize(SavedWindowState {
            width: 99_999,
            height: 99_999,
            ..Default::default()
        });
        assert_eq!(huge.width, 16_384);
        assert_eq!(huge.height, 16_384);
        let _ = fs::remove_dir_all(&dir);
    }
}
