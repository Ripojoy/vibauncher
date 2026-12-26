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

#[derive(Debug, Clone, Copy)]
struct WorkArea {
    x: i64,
    y: i64,
    width: u32,
    height: u32,
}

fn monitor_work_areas(window: &WebviewWindow) -> Vec<WorkArea> {
    let Ok(monitors) = window.available_monitors() else {
        return Vec::new();
    };
    monitors
        .iter()
        .map(|m| {
            let area = m.work_area();
            WorkArea {
                x: area.position.x as i64,
                y: area.position.y as i64,
                width: area.size.width,
                height: area.size.height,
            }
        })
        .collect()
}

/// Fits saved normal geometry into the connected monitors' work areas.
/// Old versions stored the outer size of a maximized window with
/// `maximized: false`; such a state covers the whole work area and is healed
/// back to maximized instead of growing the window on every launch.
fn fit_to_work_areas(mut state: SavedWindowState, areas: &[WorkArea]) -> SavedWindowState {
    let Some(fallback) = areas
        .iter()
        .max_by_key(|a| u64::from(a.width) * u64::from(a.height))
    else {
        state.x = None;
        state.y = None;
        return sanitize(state);
    };

    let mut chosen: Option<&WorkArea> = None;
    if let (Some(x), Some(y)) = (state.x, state.y) {
        let x = i64::from(x);
        let y = i64::from(y);
        let mut best_overlap = 0i64;
        for area in areas {
            let ox = (x + i64::from(state.width)).min(area.x + i64::from(area.width))
                - x.max(area.x);
            let oy = (y + i64::from(state.height)).min(area.y + i64::from(area.height))
                - y.max(area.y);
            if ox >= MIN_VISIBLE_WIDTH && oy >= MIN_VISIBLE_HEIGHT {
                let overlap = ox.saturating_mul(oy);
                if overlap > best_overlap {
                    best_overlap = overlap;
                    chosen = Some(area);
                }
            }
        }
    }
    let area = chosen.unwrap_or(fallback);
    let max_width = area.width.clamp(MIN_WIDTH, 16_384);
    let max_height = area.height.clamp(MIN_HEIGHT, 16_384);

    let too_big = state.width > max_width || state.height > max_height;
    let fills_work_area = state.width >= max_width && state.height >= max_height;
    let healed = !state.maximized && !state.fullscreen && (too_big || fills_work_area);
    if healed || too_big {
        state.maximized = true;
    }
    state.width = state.width.clamp(MIN_WIDTH, max_width);
    state.height = state.height.clamp(MIN_HEIGHT, max_height);

    if let Some(area) = chosen {
        if healed {
            if state.x.is_some() {
                state.x = Some(area.x as i32);
                state.y = Some(area.y as i32);
            }
        } else if let (Some(x), Some(y)) = (state.x, state.y) {
            let min_x = area.x - i64::from(state.width) + MIN_VISIBLE_WIDTH;
            let max_x = area.x + i64::from(area.width) - MIN_VISIBLE_WIDTH;
            let min_y = area.y;
            let max_y = area.y + i64::from(area.height) - MIN_VISIBLE_HEIGHT;
            state.x = Some(i64::from(x).clamp(min_x, max_x) as i32);
            state.y = Some(i64::from(y).clamp(min_y, max_y.max(min_y)) as i32);
        }
    } else {
        state.x = None;
        state.y = None;
    }
    sanitize(state)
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

/// Applies the saved state to the main window at startup. Sizes and positions
/// are clamped and checked against the currently connected monitors.
pub fn restore(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(dir) = app.path().app_data_dir() {
        if let Some(saved) = load_window_state(&dir) {
            if let Some(window) = app.get_webview_window("main") {
                let fitted = fit_to_work_areas(saved, &monitor_work_areas(&window));
                if let Ok(mut slot) = state.window_state.lock() {
                    *slot = Some(fitted.clone());
                }
                let _ = window.set_size(PhysicalSize::new(fitted.width, fitted.height));
                if let (Some(x), Some(y)) = (fitted.x, fitted.y) {
                    let _ = window.set_position(PhysicalPosition::new(x, y));
                }
                if fitted.fullscreen {
                    let _ = window.set_fullscreen(true);
                } else if fitted.maximized {
                    let _ = window.maximize();
                }
            }
        }
    }
    // Intermediate resize/move events caused by the restore itself must not
    // overwrite the saved state with a half-applied geometry.
    state.window_restored.store(true, Ordering::SeqCst);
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
        window.inner_size().ok(),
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
        window.inner_size().ok(),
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
    if !state.window_restored.load(Ordering::SeqCst) {
        return;
    }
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

    #[test]
    fn old_maximized_outer_size_state_is_healed() {
        let work = [WorkArea {
            x: 0,
            y: 0,
            width: 2560,
            height: 1392,
        }];
        let state = SavedWindowState {
            width: 2592,
            height: 1447,
            x: Some(-8),
            y: Some(-8),
            maximized: false,
            fullscreen: false,
        };
        let fitted = fit_to_work_areas(state, &work);
        assert!(fitted.maximized);
        assert_eq!(fitted.width, 2560);
        assert_eq!(fitted.height, 1392);
        assert_eq!(fitted.x, Some(0));
        assert_eq!(fitted.y, Some(0));
    }

    #[test]
    fn normal_geometry_is_kept_and_off_screen_position_is_cleared() {
        let work = [WorkArea {
            x: 0,
            y: 0,
            width: 2560,
            height: 1392,
        }];
        let normal = SavedWindowState {
            width: 1280,
            height: 800,
            x: Some(100),
            y: Some(60),
            maximized: false,
            fullscreen: false,
        };
        assert_eq!(fit_to_work_areas(normal.clone(), &work), normal);
        let off_screen = SavedWindowState {
            x: Some(-5000),
            y: Some(9000),
            ..normal
        };
        let fitted = fit_to_work_areas(off_screen, &work);
        assert_eq!(fitted.x, None);
        assert_eq!(fitted.y, None);
    }

    #[test]
    fn persist_keeps_normal_inner_size_when_maximized() {
        let dir = temp_dir();
        let state = AppState::default();
        state.window_restored.store(true, Ordering::SeqCst);
        persist_measured(
            &dir,
            &state,
            false,
            false,
            false,
            Some(PhysicalSize::new(1280, 800)),
            Some(PhysicalPosition::new(100, 60)),
        );
        persist_measured(
            &dir,
            &state,
            false,
            true,
            false,
            Some(PhysicalSize::new(2576, 1408)),
            Some(PhysicalPosition::new(-8, -8)),
        );
        let saved = load_window_state(&dir).unwrap();
        assert_eq!((saved.width, saved.height), (1280, 800));
        assert_eq!((saved.x, saved.y), (Some(100), Some(60)));
        assert!(saved.maximized);
        let _ = fs::remove_dir_all(&dir);
    }
}
