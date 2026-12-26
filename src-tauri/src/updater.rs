//! In-app auto-update (idea 3).
//!
//! Uses `tauri-plugin-updater` to check the GitHub Releases `latest.json`
//! manifest, verify the minisign signature and install the NSIS package.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

/// Guards against starting two installations at once.
pub static UPDATE_INSTALLING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: String,
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgress {
    stage: &'static str,
    downloaded: u64,
    total: Option<u64>,
    percent: Option<u8>,
}

async fn check_impl(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| UpdateInfo {
        version: u.version.clone(),
        current_version: u.current_version.clone(),
        notes: u.body.clone().unwrap_or_default(),
        date: u.date.map(|d| d.to_string()),
    }))
}

/// Checks the configured endpoint and returns metadata of a newer release,
/// or `None` when the installed version is up to date.
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    check_impl(&app).await
}

/// Downloads, verifies and installs the pending update.
///
/// Emits `update:progress` events (`downloading` with bytes/percent, then
/// `installing`). On Windows the updater plugin launches the NSIS installer
/// and exits the current process; the installer restarts the app by default.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    if UPDATE_INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("Обновление уже скачивается или устанавливается.".into());
    }

    let result = async {
        let updater = app.updater().map_err(|e| e.to_string())?;
        let update = updater
            .check()
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Установлена последняя версия.".to_string())?;

        // On Windows the plugin exits the process itself, bypassing
        // RunEvent::Exit: persist the window and release router mappings first.
        crate::window_state::persist_from_app(&app);
        crate::network::cleanup_mappings().await;
        crate::porthole::stop_all().await;

        let chunk_app = app.clone();
        let finish_app = app.clone();
        let mut downloaded: u64 = 0;
        let mut last_percent: i32 = -1;
        let mut last_emit = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);

        update
            .download_and_install(
                move |chunk_len, total| {
                    downloaded = downloaded.saturating_add(chunk_len as u64);
                    let percent = total.filter(|t| *t > 0).map(|t| {
                        ((downloaded.min(t) as f64 / t as f64) * 100.0).round() as u8
                    });
                    let current = percent.map(i32::from).unwrap_or(-1);
                    if current != last_percent || last_emit.elapsed() >= Duration::from_millis(250) {
                        last_percent = current;
                        last_emit = Instant::now();
                        let _ = chunk_app.emit(
                            "update:progress",
                            UpdateProgress {
                                stage: "downloading",
                                downloaded,
                                total,
                                percent,
                            },
                        );
                    }
                },
                move || {
                    let _ = finish_app.emit(
                        "update:progress",
                        UpdateProgress {
                            stage: "installing",
                            downloaded: 0,
                            total: None,
                            percent: Some(100),
                        },
                    );
                },
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok::<(), String>(())
    }
    .await;

    if let Err(err) = result {
        UPDATE_INSTALLING.store(false, Ordering::SeqCst);
        return Err(err);
    }

    // On Windows the plugin's `download_and_install` already launches the
    // installer and calls `std::process::exit(0)`; other platforms need an
    // explicit relaunch after installation.
    #[cfg(not(target_os = "windows"))]
    app.restart();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_info_serializes_camel_case() {
        let info = UpdateInfo {
            version: "0.8.1".into(),
            current_version: "0.8.0".into(),
            notes: "Исправления".into(),
            date: Some("2026-12-26".into()),
        };
        let json = serde_json::to_string(&info).expect("serialize");
        assert!(json.contains("\"version\":\"0.8.1\""));
        assert!(json.contains("\"currentVersion\":\"0.8.0\""));
        assert!(json.contains("\"notes\":\"Исправления\""));
    }

    #[test]
    fn progress_serializes_stage_and_percent() {
        let p = UpdateProgress {
            stage: "downloading",
            downloaded: 512,
            total: Some(1024),
            percent: Some(50),
        };
        let json = serde_json::to_value(&p).expect("serialize");
        assert_eq!(json["stage"], "downloading");
        assert_eq!(json["downloaded"], 512);
        assert_eq!(json["total"], 1024);
        assert_eq!(json["percent"], 50);
    }
}
