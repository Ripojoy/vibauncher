//! Background Porthole integration: anonymous friend invite codes and joining
//! a friend's tunnel without opening or logging into the Porthole GUI.
//!
//! Porthole is (C) SeStudio, GPL-3.0-or-later:
//! https://github.com/SeStudio/porthole

use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, State};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{oneshot, Mutex};

use crate::AppState;

const RELEASES_API: &str = "https://api.github.com/repos/SeStudio/porthole/releases/latest";
const BIN_SUBDIR: &str = "bin/porthole";
const BINARY_NAME: &str = "porthole.exe";
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_EXTRACT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_EXTRACT_ENTRIES: usize = 10_000;
const READY_TIMEOUT: Duration = Duration::from_secs(90);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfo {
    pub port: u16,
    pub code: String,
    pub target: Option<String>,
    pub steam_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinInfo {
    pub code: String,
    pub port: u16,
    pub local_address: String,
    pub proto: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PortholeStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub host: Option<HostInfo>,
    pub join: Option<JoinInfo>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

struct SessionHandle {
    stop: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
    alive: Arc<AtomicBool>,
}

struct Running<T> {
    info: T,
    handle: SessionHandle,
}

#[derive(Default)]
struct Sessions {
    host: Option<Running<HostInfo>>,
    join: Option<Running<JoinInfo>>,
}

static SESSIONS: LazyLock<Mutex<Sessions>> = LazyLock::new(|| Mutex::new(Sessions::default()));
static INSTALL_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static ACTION_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|e| format!("Не удалось определить папку данных приложения: {e}"))
}

fn validate_port(port: u16) -> Result<(), String> {
    if (1024..=u16::MAX).contains(&port) {
        Ok(())
    } else {
        Err("Укажите порт от 1024 до 65535 (например, порт из лога Minecraft).".to_string())
    }
}

fn validate_code(raw: &str) -> Result<String, String> {
    let code = raw.trim();
    let ok = code
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphanumeric())
        && code.len() <= 64
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !ok {
        return Err(
            "Некорректный код приглашения. Скопируйте код из Porthole или от друга целиком."
                .to_string(),
        );
    }
    if code.len() < 4 {
        return Err("Код приглашения слишком короткий.".to_string());
    }
    Ok(code.to_string())
}

fn sanitize_version(tag: &str) -> Result<String, String> {
    let tag = tag.trim();
    if tag.is_empty()
        || tag.len() > 64
        || tag.starts_with('.')
        || !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err("Некорректная версия Porthole в ответе GitHub.".to_string());
    }
    Ok(tag.to_string())
}

fn find_installed_binary(data_dir: &Path) -> Option<(PathBuf, String)> {
    let root = data_dir.join(BIN_SUBDIR);
    let mut versions: Vec<String> = fs::read_dir(&root)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
        .filter(|name| !name.starts_with('.'))
        .collect();
    versions.sort();
    versions.reverse();
    for version in versions {
        let exe = root.join(&version).join(BINARY_NAME);
        if exe.is_file() {
            return Some((exe, version));
        }
    }
    None
}

fn parse_expected_sha256(sums: &str, asset_name: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == asset_name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn extract_archive(bytes: Vec<u8>, root: &Path, tag: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(root)
        .map_err(|e| format!("Не удалось создать папку для Porthole: {e}"))?;
    let dest = root.join(tag);
    let exe = dest.join(BINARY_NAME);
    if exe.is_file() {
        return Ok(exe);
    }
    let tmp = root.join(format!(
        ".tmp-{tag}-{}-{}",
        std::process::id(),
        crate::stats::now_ms()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)
        .map_err(|e| format!("Не удалось создать временную папку Porthole: {e}"))?;

    let result = (|| -> Result<(), String> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| format!("Архив Porthole повреждён: {e}"))?;
        if archive.len() > MAX_EXTRACT_ENTRIES {
            return Err("В архиве Porthole слишком много файлов.".to_string());
        }
        let mut total = 0u64;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|e| format!("Не удалось прочитать архив Porthole: {e}"))?;
            let raw_name = entry.name().to_string();
            if raw_name.contains('\\') || raw_name.contains('\0') {
                return Err("Архив Porthole содержит небезопасный путь.".to_string());
            }
            let rel = entry
                .enclosed_name()
                .ok_or_else(|| "Архив Porthole содержит небезопасный путь.".to_string())?;
            let out_path = tmp.join(&rel);
            if entry.is_dir() {
                fs::create_dir_all(&out_path)
                    .map_err(|e| format!("Не удалось распаковать Porthole: {e}"))?;
                continue;
            }
            let remaining = MAX_EXTRACT_BYTES.saturating_sub(total);
            if entry.size() > remaining {
                return Err("Архив Porthole превышает допустимый размер.".to_string());
            }
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Не удалось распаковать Porthole: {e}"))?;
            }
            let mut out = File::create(&out_path)
                .map_err(|e| format!("Не удалось распаковать Porthole: {e}"))?;
            let mut limited = (&mut entry).take(remaining.saturating_add(1));
            let copied = std::io::copy(&mut limited, &mut out)
                .map_err(|e| format!("Не удалось распаковать Porthole: {e}"))?;
            if copied > remaining {
                return Err("Архив Porthole превышает допустимый размер.".to_string());
            }
            total = total.saturating_add(copied);
        }
        if !tmp.join(BINARY_NAME).is_file() {
            return Err("В архиве Porthole не найден porthole.exe.".to_string());
        }
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_dir_all(&tmp);
        return Err(err);
    }
    if dest.exists() && !dest.join(BINARY_NAME).is_file() {
        let _ = fs::remove_dir_all(&dest);
    }
    match fs::rename(&tmp, &dest) {
        Ok(()) => {}
        Err(_) if dest.join(BINARY_NAME).is_file() => {
            let _ = fs::remove_dir_all(&tmp);
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            return Err(format!("Не удалось распаковать Porthole: {e}"));
        }
    }
    Ok(dest.join(BINARY_NAME))
}

async fn ensure_binary(
    http: &reqwest::Client,
    data_dir: &Path,
) -> Result<(PathBuf, String), String> {
    if let Some(found) = find_installed_binary(data_dir) {
        return Ok(found);
    }
    let _guard = INSTALL_LOCK.lock().await;
    if let Some(found) = find_installed_binary(data_dir) {
        return Ok(found);
    }

    let release_resp = http
        .get(RELEASES_API)
        .header(reqwest::header::USER_AGENT, "Vibauncher")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| {
            "Не удалось получить релиз Porthole с GitHub. Проверьте подключение к интернету."
                .to_string()
        })?;
    if !release_resp.status().is_success() {
        return Err(format!(
            "GitHub вернул ошибку {} при получении релиза Porthole. Попробуйте позже.",
            release_resp.status().as_u16()
        ));
    }
    let release: GhRelease = release_resp
        .json()
        .await
        .map_err(|e| format!("Не удалось разобрать ответ GitHub о релизе Porthole: {e}"))?;
    let tag = sanitize_version(&release.tag_name)?;
    let asset = release
        .assets
        .iter()
        .find(|a| a.name.starts_with("porthole-") && a.name.ends_with("-windows-x86_64.zip"))
        .ok_or_else(|| "В релизе Porthole нет Windows-сборки.".to_string())?;
    let sums_asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS"))
        .ok_or_else(|| "В релизе Porthole нет SHA256SUMS — загрузку нельзя проверить.".to_string())?;
    if !asset.browser_download_url.starts_with("https://")
        || !sums_asset.browser_download_url.starts_with("https://")
    {
        return Err("GitHub вернул небезопасную ссылку на Porthole.".to_string());
    }

    let sums_resp = http
        .get(&sums_asset.browser_download_url)
        .header(reqwest::header::USER_AGENT, "Vibauncher")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| "Не удалось скачать SHA256SUMS для Porthole.".to_string())?;
    if !sums_resp.status().is_success() {
        return Err(format!(
            "Не удалось скачать SHA256SUMS для Porthole (HTTP {}).",
            sums_resp.status().as_u16()
        ));
    }
    let sums_text = sums_resp
        .text()
        .await
        .map_err(|e| format!("Не удалось прочитать SHA256SUMS: {e}"))?;
    let expected = parse_expected_sha256(&sums_text, &asset.name)
        .ok_or_else(|| "В SHA256SUMS нет контрольной суммы для Porthole.".to_string())?;

    let zip_resp = http
        .get(&asset.browser_download_url)
        .header(reqwest::header::USER_AGENT, "Vibauncher")
        .timeout(Duration::from_secs(180))
        .send()
        .await
        .map_err(|_| "Не удалось скачать Porthole с GitHub.".to_string())?;
    if !zip_resp.status().is_success() {
        return Err(format!(
            "Не удалось скачать Porthole (HTTP {}).",
            zip_resp.status().as_u16()
        ));
    }
    if let Some(len) = zip_resp.content_length() {
        if len > MAX_ARCHIVE_BYTES {
            return Err("Архив Porthole слишком большой.".to_string());
        }
    }
    let mut bytes: Vec<u8> = Vec::new();
    let mut stream = zip_resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "Загрузка Porthole прервалась. Попробуйте ещё раз.".to_string())?;
        if bytes.len() as u64 + chunk.len() as u64 > MAX_ARCHIVE_BYTES {
            return Err("Архив Porthole слишком большой.".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    if !sha256_hex(&bytes).eq_ignore_ascii_case(&expected) {
        return Err("Контрольная сумма Porthole не совпала — загрузка отклонена.".to_string());
    }

    let root = data_dir.join(BIN_SUBDIR);
    let tag_for_extract = tag.clone();
    let exe = tokio::task::spawn_blocking(move || extract_archive(bytes, &root, &tag_for_extract))
        .await
        .map_err(|e| format!("Не удалось распаковать Porthole: {e}"))??;
    Ok((exe, tag))
}

fn parse_host_ready(value: &serde_json::Value, port: u16) -> Result<HostInfo, String> {
    let code = value
        .get("code")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Porthole не вернул код приглашения.".to_string())?
        .to_string();
    Ok(HostInfo {
        port,
        code,
        target: value
            .get("target")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        steam_id: value
            .get("steam_id")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    })
}

fn parse_join_ready(value: &serde_json::Value, code: &str) -> Result<JoinInfo, String> {
    let local = value
        .get("local")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let port = value
        .get("port")
        .and_then(|v| v.as_u64())
        .and_then(|p| u16::try_from(p).ok())
        .or_else(|| {
            local
                .as_deref()
                .and_then(|s| s.rsplit(':').next())
                .and_then(|s| s.parse::<u16>().ok())
        })
        .filter(|p| *p > 0)
        .ok_or_else(|| "Porthole не вернул локальный порт подключения.".to_string())?;
    let local_address = local.unwrap_or_else(|| format!("127.0.0.1:{port}"));
    Ok(JoinInfo {
        code: code.to_string(),
        port,
        local_address,
        proto: value
            .get("proto")
            .and_then(|v| v.as_str())
            .unwrap_or("tcp")
            .to_string(),
    })
}

async fn start_process(
    exe: &Path,
    args: &[String],
    expected_event: &'static str,
) -> Result<(serde_json::Value, SessionHandle), String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить Porthole: {e}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Не удалось подключиться к выводу Porthole.".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "Не удалось подключиться к выводу Porthole.".to_string())?;

    let (event_tx, event_rx) = oneshot::channel::<Result<serde_json::Value, String>>();
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    let alive = Arc::new(AtomicBool::new(true));
    let alive_task = alive.clone();
    let task = tokio::spawn(async move {
        let mut stdout_lines = BufReader::new(stdout).lines();
        let mut stderr_lines = BufReader::new(stderr).lines();
        let mut event_tx = Some(event_tx);
        let mut last_err: Vec<String> = Vec::new();
        loop {
            tokio::select! {
                _ = &mut stop_rx => {
                    let _ = child.kill().await;
                    if let Some(tx) = event_tx.take() {
                        let _ = tx.send(Err("Porthole остановлен.".to_string()));
                    }
                    break;
                }
                status = child.wait() => {
                    if let Some(tx) = event_tx.take() {
                        let detail = if last_err.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", last_err.join(" | "))
                        };
                        let _ = tx.send(Err(format!("Porthole завершился до подключения{detail}")));
                    }
                    let _ = status;
                    break;
                }
                line = stdout_lines.next_line() => {
                    match line {
                        Ok(Some(line)) => {
                            if let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                                if value.get("event").and_then(|v| v.as_str()) == Some(expected_event) {
                                    if let Some(tx) = event_tx.take() {
                                        let _ = tx.send(Ok(value));
                                    }
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {}
                    }
                }
                line = stderr_lines.next_line() => {
                    match line {
                        Ok(Some(line)) => {
                            let line = line.trim();
                            if !line.is_empty() {
                                last_err.push(line.to_string());
                                if last_err.len() > 5 {
                                    last_err.remove(0);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        alive_task.store(false, Ordering::SeqCst);
    });

    let event = match tokio::time::timeout(READY_TIMEOUT, event_rx).await {
        Ok(Ok(Ok(value))) => value,
        Ok(Ok(Err(err))) => {
            let _ = stop_tx.send(());
            task.abort();
            return Err(err);
        }
        Ok(Err(_)) => {
            let _ = stop_tx.send(());
            task.abort();
            return Err("Porthole не вернул данные подключения.".to_string());
        }
        Err(_) => {
            let _ = stop_tx.send(());
            task.abort();
            return Err(
                "Porthole не ответил вовремя. Проверьте подключение к интернету и попробуйте ещё раз."
                    .to_string(),
            );
        }
    };
    Ok((
        event,
        SessionHandle {
            stop: Some(stop_tx),
            task: Some(task),
            alive,
        },
    ))
}

async fn stop_handle(mut handle: SessionHandle) {
    handle.alive.store(false, Ordering::SeqCst);
    if let Some(tx) = handle.stop.take() {
        let _ = tx.send(());
    }
    if let Some(mut task) = handle.task.take() {
        if tokio::time::timeout(Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
    }
}

async fn stop_running<T>(running: Option<Running<T>>) {
    if let Some(running) = running {
        stop_handle(running.handle).await;
    }
}

/// Stops host and join Porthole processes (called when the game or launcher exits).
pub async fn stop_all() {
    let (host, join) = {
        let mut guard = SESSIONS.lock().await;
        (guard.host.take(), guard.join.take())
    };
    stop_running(host).await;
    stop_running(join).await;
}

#[tauri::command]
pub async fn porthole_status(app: AppHandle) -> Result<PortholeStatus, String> {
    let data_dir = app_data_dir(&app)?;
    let (installed, version) = match find_installed_binary(&data_dir) {
        Some((_, version)) => (true, Some(version)),
        None => (false, None),
    };
    let (host, join) = {
        let mut guard = SESSIONS.lock().await;
        if guard
            .host
            .as_ref()
            .is_some_and(|r| !r.handle.alive.load(Ordering::SeqCst))
        {
            guard.host.take();
        }
        if guard
            .join
            .as_ref()
            .is_some_and(|r| !r.handle.alive.load(Ordering::SeqCst))
        {
            guard.join.take();
        }
        (
            guard.host.as_ref().map(|r| r.info.clone()),
            guard.join.as_ref().map(|r| r.info.clone()),
        )
    };
    Ok(PortholeStatus {
        installed,
        version,
        host,
        join,
    })
}

#[tauri::command]
pub async fn porthole_start_host(
    app: AppHandle,
    state: State<'_, AppState>,
    port: u16,
) -> Result<HostInfo, String> {
    validate_port(port)?;
    let _action = ACTION_LOCK.lock().await;
    let data_dir = app_data_dir(&app)?;
    let (exe, _version) = ensure_binary(&state.http, &data_dir).await?;
    let previous = {
        let mut guard = SESSIONS.lock().await;
        guard.host.take()
    };
    stop_running(previous).await;

    let args = vec![
        "--json".to_string(),
        "--anonymous".to_string(),
        "expose".to_string(),
        format!("tcp/127.0.0.1:{port}"),
        "--name".to_string(),
        "Vibauncher".to_string(),
    ];
    let (value, handle) = start_process(&exe, &args, "server_ready").await?;
    let info = match parse_host_ready(&value, port) {
        Ok(info) => info,
        Err(err) => {
            stop_handle(handle).await;
            return Err(err);
        }
    };
    let mut guard = SESSIONS.lock().await;
    guard.host = Some(Running {
        info: info.clone(),
        handle,
    });
    Ok(info)
}

#[tauri::command]
pub async fn porthole_stop_host() -> Result<(), String> {
    let _action = ACTION_LOCK.lock().await;
    let running = {
        let mut guard = SESSIONS.lock().await;
        guard.host.take()
    };
    stop_running(running).await;
    Ok(())
}

#[tauri::command]
pub async fn porthole_join(
    app: AppHandle,
    state: State<'_, AppState>,
    code: String,
) -> Result<JoinInfo, String> {
    let code = validate_code(&code)?;
    let _action = ACTION_LOCK.lock().await;
    let data_dir = app_data_dir(&app)?;
    let (exe, _version) = ensure_binary(&state.http, &data_dir).await?;
    let previous = {
        let mut guard = SESSIONS.lock().await;
        guard.join.take()
    };
    stop_running(previous).await;

    let args = vec![
        "--json".to_string(),
        "--anonymous".to_string(),
        "connect".to_string(),
        code.clone(),
        "--auto-approve".to_string(),
    ];
    let (value, handle) = start_process(&exe, &args, "port_ready").await?;
    let info = match parse_join_ready(&value, &code) {
        Ok(info) => info,
        Err(err) => {
            stop_handle(handle).await;
            return Err(err);
        }
    };
    let mut guard = SESSIONS.lock().await;
    guard.join = Some(Running {
        info: info.clone(),
        handle,
    });
    Ok(info)
}

#[tauri::command]
pub async fn porthole_stop_join() -> Result<(), String> {
    let _action = ACTION_LOCK.lock().await;
    let running = {
        let mut guard = SESSIONS.lock().await;
        guard.join.take()
    };
    stop_running(running).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_share_codes() {
        assert_eq!(validate_code("  abcd1234  ").unwrap(), "abcd1234");
        assert!(validate_code("").is_err());
        assert!(validate_code("--anonymous").is_err());
        assert!(validate_code("code with space").is_err());
    }

    #[test]
    fn parses_sha256sums_lines() {
        let sums = "AAAA  other.zip\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  porthole-4.0.0-windows-x86_64.zip\n";
        assert_eq!(
            parse_expected_sha256(sums, "porthole-4.0.0-windows-x86_64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_expected_sha256(sums, "missing.zip"), None);
    }

    #[test]
    fn extraction_rejects_path_traversal_and_accepts_plain_archive() {
        use std::io::Write;

        fn zip_with(name: &str, data: &[u8]) -> Vec<u8> {
            let mut cursor = Cursor::new(Vec::new());
            {
                let mut writer = zip::ZipWriter::new(&mut cursor);
                let opts = zip::write::SimpleFileOptions::default();
                writer.start_file(name, opts).unwrap();
                writer.write_all(data).unwrap();
                writer.finish().unwrap();
            }
            cursor.into_inner()
        }

        let dir = std::env::temp_dir().join(format!(
            "vibauncher-porthole-test-{}-{}",
            std::process::id(),
            crate::stats::now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        assert!(extract_archive(zip_with("../evil.exe", b"x"), &dir, "bad").is_err());
        assert!(!dir.join("evil.exe").exists());
        let exe = extract_archive(zip_with("porthole.exe", b"MZ"), &dir, "good").unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"MZ");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_porthole_events() {
        let host: serde_json::Value = serde_json::from_str(
            r#"{"event":"server_ready","steam_id":"7656119","code":"AB12CD34EF","target":"peer:1"}"#,
        )
        .unwrap();
        let info = parse_host_ready(&host, 25565).unwrap();
        assert_eq!(info.code, "AB12CD34EF");
        assert_eq!(info.port, 25565);
        assert_eq!(info.steam_id.as_deref(), Some("7656119"));

        let join: serde_json::Value =
            serde_json::from_str(r#"{"event":"port_ready","proto":"tcp","port":25565,"local":"127.0.0.1:25565"}"#)
                .unwrap();
        let info = parse_join_ready(&join, "AB12CD34EF").unwrap();
        assert_eq!(info.port, 25565);
        assert_eq!(info.local_address, "127.0.0.1:25565");
        assert_eq!(info.proto, "tcp");
        assert!(parse_host_ready(&serde_json::json!({"event":"server_ready"}), 25565).is_err());
    }
}
