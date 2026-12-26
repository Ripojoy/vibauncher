use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::models::{
    rules_allow, AssetIndexRef, ProgressPayload, ResolvedArtifact, VersionJson, LIBRARIES_BASE_URL,
};

pub const VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
pub const RESOURCES_BASE_URL: &str = "https://resources.download.minecraft.net/";

const ASSET_CONCURRENCY: usize = 24;
const DOWNLOAD_ATTEMPTS: u32 = 3;
const MANIFEST_TTL_SECS: u64 = 3600;
/// Upper bound for `fetch_bytes` (metadata, manifests, small JSON files).
const DEFAULT_FETCH_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
/// Upper bound for a single streamed file when its size is not known in advance.
const MAX_FILE_DOWNLOAD_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LatestVersions {
    #[serde(default)]
    pub release: String,
    #[serde(default)]
    pub snapshot: String,
}

#[derive(Debug, Deserialize)]
pub struct VersionManifest {
    pub versions: Vec<ManifestVersion>,
    #[serde(default)]
    pub latest: Option<LatestVersions>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub release_time: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AssetIndexFile {
    objects: HashMap<String, AssetObject>,
}

#[derive(Debug, Deserialize)]
struct AssetObject {
    hash: String,
    size: u64,
}

fn sha1_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn sha1_file(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Some(hex::encode(hasher.finalize()))
}

fn file_matches(path: &Path, expected_sha1: Option<&str>, expected_size: Option<u64>) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if let Some(size) = expected_size {
        if meta.len() != size {
            return false;
        }
    }
    if let Some(sha1) = expected_sha1 {
        if let Some(actual) = sha1_file(path) {
            return actual.eq_ignore_ascii_case(sha1);
        }
        return false;
    }
    true
}

/// Returns true for hosts that must never be reached by launcher downloads:
/// localhost names and literal loopback/private/link-local/CGNAT addresses.
pub fn is_blocked_download_host(host: &str) -> bool {
    let lower = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
    {
        return true;
    }
    let Ok(ip) = lower.parse::<IpAddr>() else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || (octets[0] == 100 && (octets[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Validates a download URL before any request is made: only public HTTPS hosts.
pub fn ensure_safe_public_url(url: &str) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("Некорректная ссылка {url}: {e}"))?;
    if parsed.scheme() != "https" {
        return Err(format!(
            "Ссылка должна использовать HTTPS: {}",
            parsed.as_str()
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| format!("В ссылке нет хоста: {url}"))?;
    if is_blocked_download_host(host) {
        return Err(format!(
            "Ссылка ведёт на локальный или служебный адрес и заблокирована: {url}"
        ));
    }
    Ok(parsed)
}

pub fn make_client() -> Result<reqwest::Client, String> {
    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "слишком много перенаправлений",
            ));
        }
        let url = attempt.url();
        if url.scheme() != "https" {
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "перенаправление на не-HTTPS адрес запрещено",
            ));
        }
        let blocked = url
            .host_str()
            .map(is_blocked_download_host)
            .unwrap_or(true);
        if blocked {
            return attempt.error(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "перенаправление на локальный адрес запрещено",
            ));
        }
        attempt.follow()
    });

    reqwest::Client::builder()
        .user_agent(format!("Vibauncher/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(300))
        .https_only(true)
        .redirect(redirect_policy)
        .build()
        .map_err(|e| format!("Не удалось создать HTTP-клиент: {e}"))
}

/// Fetches a small response into memory with a hard byte limit.
pub async fn fetch_bytes_limited(
    client: &reqwest::Client,
    url: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    ensure_safe_public_url(url)?;
    let mut last_err = String::new();
    for attempt in 1..=DOWNLOAD_ATTEMPTS {
        match client.get(url).send().await {
            Ok(resp) => {
                if !resp.status().is_success() {
                    last_err = format!("HTTP {}", resp.status());
                } else if resp
                    .content_length()
                    .is_some_and(|len| len > max_bytes)
                {
                    last_err = format!(
                        "ответ слишком большой (Content-Length больше {} байт)",
                        max_bytes
                    );
                } else {
                    let mut stream = resp.bytes_stream();
                    let mut out: Vec<u8> = Vec::new();
                    let mut read_err: Option<String> = None;
                    while let Some(chunk) = stream.next().await {
                        match chunk {
                            Ok(bytes) => {
                                if out.len() as u64 + bytes.len() as u64 > max_bytes {
                                    read_err = Some(format!(
                                        "ответ превысил лимит {} байт",
                                        max_bytes
                                    ));
                                    break;
                                }
                                out.extend_from_slice(&bytes);
                            }
                            Err(e) => {
                                read_err = Some(format!("ошибка чтения ответа: {e}"));
                                break;
                            }
                        }
                    }
                    match read_err {
                        Some(e) => last_err = e,
                        None => return Ok(out),
                    }
                }
            }
            Err(e) => last_err = format!("сетевая ошибка: {e}"),
        }
        if attempt < DOWNLOAD_ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
        }
    }
    Err(format!("{url}: {last_err}"))
}

pub async fn fetch_bytes(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    fetch_bytes_limited(client, url, DEFAULT_FETCH_LIMIT_BYTES).await
}

/// Downloads a file if missing or invalid. Returns true if a download happened.
/// The response is streamed to a `.part` file and bounded in size.
pub async fn ensure_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
    check_sha1_when_exists: bool,
) -> Result<bool, String> {
    let check_sha1 = if check_sha1_when_exists {
        expected_sha1
    } else {
        None
    };
    if file_matches(dest, check_sha1, expected_size) {
        return Ok(false);
    }
    ensure_safe_public_url(url)?;

    let max_bytes = expected_size.unwrap_or(MAX_FILE_DOWNLOAD_BYTES);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?;
    }
    let tmp = dest.with_extension("part");

    let mut last_err = String::new();
    for attempt in 1..=DOWNLOAD_ATTEMPTS {
        let _ = fs::remove_file(&tmp);
        let attempt_result: Result<(), String> = async {
            let mut resp = client
                .get(url)
                .send()
                .await
                .map_err(|e| format!("сетевая ошибка: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status()));
            }
            if resp.content_length().is_some_and(|len| len > max_bytes) {
                return Err(format!(
                    "размер ответа больше допустимого лимита {max_bytes} байт"
                ));
            }

            let mut file = fs::File::create(&tmp)
                .map_err(|e| format!("Не удалось записать {}: {e}", tmp.display()))?;
            let mut hasher = Sha1::new();
            let mut total: u64 = 0;
            while let Some(chunk) = resp.chunk().await.map_err(|e| format!("ошибка загрузки: {e}"))? {
                total = total.saturating_add(chunk.len() as u64);
                if total > max_bytes {
                    return Err(format!(
                        "размер загружаемого файла превысил допустимый лимит {max_bytes} байт"
                    ));
                }
                hasher.update(&chunk);
                file.write_all(&chunk)
                    .map_err(|e| format!("Не удалось записать {}: {e}", tmp.display()))?;
            }
            file.flush()
                .map_err(|e| format!("Не удалось записать {}: {e}", tmp.display()))?;
            drop(file);

            if let Some(expected) = expected_sha1 {
                let actual = hex::encode(hasher.finalize());
                if !actual.eq_ignore_ascii_case(expected) {
                    return Err(format!(
                        "SHA1 не совпал для {url}: ожидалось {expected}, получено {actual}"
                    ));
                }
            }
            if let Some(expected) = expected_size {
                if total != expected {
                    return Err(format!(
                        "Размер файла не совпал для {url}: ожидалось {expected}, получено {total}"
                    ));
                }
            }
            fs::rename(&tmp, dest)
                .map_err(|e| format!("Не удалось переместить {}: {e}", dest.display()))?;
            Ok(())
        }
        .await;

        match attempt_result {
            Ok(()) => return Ok(true),
            Err(e) => last_err = e,
        }
        if attempt < DOWNLOAD_ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(format!("{url}: {last_err}"))
}

pub async fn fetch_version_manifest(client: &reqwest::Client) -> Result<VersionManifest, String> {
    let bytes = fetch_bytes(client, VERSION_MANIFEST_URL).await?;
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("Ошибка парсинга манифеста версий Mojang: {e}"))
}

pub fn manifest_cache_path(game_dir: &Path) -> PathBuf {
    game_dir.join("versions").join("version_manifest_v2.json")
}

/// Manifest with a 1-hour on-disk cache. Falls back to a stale cache when the
/// network is unavailable, so an already installed version can still launch offline.
pub async fn fetch_manifest_cached(
    client: &reqwest::Client,
    game_dir: &Path,
    force_refresh: bool,
) -> Result<VersionManifest, String> {
    let path = manifest_cache_path(game_dir);
    if !force_refresh {
        let fresh = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|d| d.as_secs() < MANIFEST_TTL_SECS)
            .unwrap_or(false);
        if fresh {
            if let Ok(raw) = fs::read(&path) {
                if let Ok(manifest) = serde_json::from_slice::<VersionManifest>(&raw) {
                    return Ok(manifest);
                }
            }
        }
    }

    match fetch_bytes(client, VERSION_MANIFEST_URL).await {
        Ok(bytes) => {
            let manifest: VersionManifest = serde_json::from_slice(&bytes)
                .map_err(|e| format!("Ошибка парсинга манифеста версий Mojang: {e}"))?;
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, &bytes).is_ok() {
                let _ = fs::rename(&tmp, &path);
            }
            Ok(manifest)
        }
        Err(net_err) => {
            if let Ok(raw) = fs::read(&path) {
                if let Ok(manifest) = serde_json::from_slice::<VersionManifest>(&raw) {
                    return Ok(manifest);
                }
            }
            Err(net_err)
        }
    }
}

pub fn version_dir(game_dir: &Path, version_id: &str) -> PathBuf {
    game_dir.join("versions").join(version_id)
}

pub fn version_json_path(game_dir: &Path, version_id: &str) -> PathBuf {
    version_dir(game_dir, version_id).join(format!("{version_id}.json"))
}

fn emit(on_progress: &impl Fn(ProgressPayload), stage: &str, label: &str, progress: i64, total: i64) {
    on_progress(ProgressPayload {
        stage: stage.to_string(),
        label: label.to_string(),
        progress,
        total,
    });
}

struct ChainItem {
    id: String,
    value: serde_json::Value,
    parsed: VersionJson,
}

async fn install_libraries<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    version: &VersionJson,
    label_version: &str,
    on_progress: &Arc<F>,
) -> Result<(), String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    let libraries_dir = game_dir.join("libraries");
    let empty_features = HashMap::new();
    let mut tasks: Vec<ResolvedArtifact> = Vec::new();
    for lib in &version.libraries {
        if !rules_allow(&lib.rules, &empty_features) {
            continue;
        }
        if let Some(artifact) = lib.resolve_main_artifact() {
            tasks.push(artifact);
        }
        tasks.extend(lib.resolve_classifier_artifacts());
    }

    let total_libs = tasks.len();
    emit(
        &**on_progress,
        "libraries",
        &format!("Библиотеки {label_version} (0 из {total_libs})"),
        0,
        total_libs as i64,
    );
    let done_libs = Arc::new(AtomicU64::new(0));
    let progress_cb = on_progress.clone();
    let done_libs_cb = done_libs.clone();

    let lib_results: Vec<Result<(), String>> = futures_util::stream::iter(tasks.into_iter().map(
        |artifact| {
            let client = client.clone();
            let done_libs = done_libs_cb.clone();
            let progress_cb = progress_cb.clone();
            let dest = libraries_dir.join(&artifact.rel_path);
            async move {
                if !file_matches(&dest, artifact.sha1.as_deref(), artifact.size) {
                    ensure_file(
                        &client,
                        &artifact.url,
                        &dest,
                        artifact.sha1.as_deref(),
                        artifact.size,
                        true,
                    )
                    .await?;
                }
                let done = done_libs.fetch_add(1, Ordering::SeqCst) + 1;
                emit(
                    &*progress_cb,
                    "libraries",
                    &format!("Библиотеки {label_version} ({done} из {total_libs})"),
                    done as i64,
                    total_libs as i64,
                );
                Ok(())
            }
        },
    ))
    .buffer_unordered(ASSET_CONCURRENCY)
    .collect()
    .await;

    let mut lib_errors = Vec::new();
    for res in lib_results {
        if let Err(e) = res {
            lib_errors.push(e);
        }
    }
    if !lib_errors.is_empty() {
        return Err(format!(
            "Не удалось скачать библиотеки {label_version} ({} ошибок; первая: {}). Нажмите «Играть» ещё раз — загрузка продолжится.",
            lib_errors.len(),
            lib_errors[0]
        ));
    }
    Ok(())
}

async fn install_assets<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    asset_index_ref: &AssetIndexRef,
    on_progress: &Arc<F>,
) -> Result<(), String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    let assets_dir = game_dir.join("assets");
    let index_url = asset_index_ref
        .url
        .as_deref()
        .ok_or_else(|| "В version.json нет assetIndex.url".to_string())?;
    let asset_index_id = &asset_index_ref.id;
    let index_path = assets_dir
        .join("indexes")
        .join(format!("{asset_index_id}.json"));
    ensure_file(
        client,
        index_url,
        &index_path,
        asset_index_ref.sha1.as_deref(),
        asset_index_ref.size,
        true,
    )
    .await?;

    let index_raw = fs::read_to_string(&index_path)
        .map_err(|e| format!("Не удалось прочитать индекс ассетов {}: {e}", index_path.display()))?;
    let index: AssetIndexFile = serde_json::from_str(&index_raw)
        .map_err(|e| format!("Ошибка парсинга индекса ассетов: {e}"))?;

    let objects_dir = assets_dir.join("objects");
    let mut assets: Vec<(String, u64)> = index
        .objects
        .into_values()
        .map(|obj| (obj.hash, obj.size))
        .collect();
    // Deduplicate by hash (multiple names can reference the same object).
    let mut seen = HashSet::new();
    assets.retain(|(hash, _)| seen.insert(hash.clone()));

    let total_bytes: u64 = assets.iter().map(|(_, size)| *size).sum();
    let object_path = |hash: &str| -> PathBuf {
        let prefix = &hash[..2.min(hash.len())];
        objects_dir.join(prefix).join(hash)
    };

    let mut already_bytes: u64 = 0;
    let mut to_download: Vec<(String, PathBuf, u64)> = Vec::new();
    for (hash, size) in assets {
        let dest = object_path(&hash);
        let ok = file_matches(&dest, Some(&hash), Some(size));
        if ok {
            already_bytes += size;
        } else {
            to_download.push((hash, dest, size));
        }
    }

    emit(
        &**on_progress,
        "assets",
        &format!("Ассеты: уже на месте {already_bytes} из {total_bytes} байт"),
        already_bytes as i64,
        total_bytes as i64,
    );

    let done_bytes = Arc::new(AtomicU64::new(already_bytes));
    let total_files = to_download.len();
    let done_files = Arc::new(AtomicU64::new(0));
    let progress_cb = on_progress.clone();
    let done_bytes_cb = done_bytes.clone();
    let done_files_cb = done_files.clone();
    let total_bytes_i = total_bytes as i64;

    let results: Vec<Result<(), String>> = futures_util::stream::iter(to_download.into_iter().map(
        |(hash, dest, size)| {
            let client = client.clone();
            let done_bytes = done_bytes_cb.clone();
            let done_files = done_files_cb.clone();
            let progress_cb = progress_cb.clone();
            async move {
                let url = format!("{RESOURCES_BASE_URL}{}/{}", &hash[..2], hash);
                let bytes = fetch_bytes(&client, &url).await?;
                let actual = sha1_bytes(&bytes);
                if !actual.eq_ignore_ascii_case(&hash) {
                    return Err(format!(
                        "SHA1 ассета не совпал: ожидалось {hash}, получено {actual}"
                    ));
                }
                if bytes.len() as u64 != size {
                    return Err(format!(
                        "Размер ассета {hash} не совпал: ожидалось {size}, получено {}",
                        bytes.len()
                    ));
                }
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).map_err(|e| {
                        format!("Не удалось создать папку {}: {e}", parent.display())
                    })?;
                }
                let tmp = dest.with_extension("part");
                fs::write(&tmp, &bytes)
                    .map_err(|e| format!("Не удалось записать {}: {e}", tmp.display()))?;
                fs::rename(&tmp, &dest)
                    .map_err(|e| format!("Не удалось переместить {}: {e}", dest.display()))?;
                let now_bytes = done_bytes.fetch_add(size, Ordering::SeqCst) + size;
                let now_files = done_files.fetch_add(1, Ordering::SeqCst) + 1;
                emit(
                    &*progress_cb,
                    "assets",
                    &format!("Ассеты ({now_files} из {total_files} файлов загружено)"),
                    now_bytes as i64,
                    total_bytes_i,
                );
                Ok(())
            }
        },
    ))
    .buffer_unordered(ASSET_CONCURRENCY)
    .collect()
    .await;

    let mut asset_errors = Vec::new();
    for res in results {
        if let Err(e) = res {
            asset_errors.push(e);
        }
    }
    if !asset_errors.is_empty() {
        return Err(format!(
            "Не удалось скачать часть ассетов ({} ошибок; первая: {}). Нажмите «Играть» ещё раз — загрузка продолжится.",
            asset_errors.len(),
            asset_errors[0]
        ));
    }
    Ok(())
}

/// Ensures a version (vanilla, snapshot, old release, or a custom loader version
/// such as Fabric/Forge with `inheritsFrom`) is fully downloaded:
/// version json, client jar, logging config, libraries, asset index and assets.
pub async fn ensure_installed<F>(
    game_dir: PathBuf,
    version_id: String,
    on_progress: F,
) -> Result<VersionJson, String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    let on_progress = Arc::new(on_progress);
    let client = make_client()?;
    fs::create_dir_all(&game_dir)
        .map_err(|e| format!("Не удалось создать папку игры {}: {e}", game_dir.display()))?;

    emit(
        &*on_progress,
        "version",
        &format!("Проверка версии {version_id} в списке версий Mojang…"),
        -1,
        -1,
    );
    let manifest = fetch_manifest_cached(&client, &game_dir, false).await;

    // Build the inheritsFrom chain: chain[0] is the requested version, the last
    // element is the base vanilla version.
    let mut chain: Vec<ChainItem> = Vec::new();
    let mut current = version_id.clone();
    loop {
        if let Some(pos) = chain.iter().position(|item| item.id == current) {
            let mut names: Vec<&str> = chain[pos..].iter().map(|item| item.id.as_str()).collect();
            names.push(current.as_str());
            return Err(format!(
                "Циклическая зависимость inheritsFrom: {}",
                names.join(" → ")
            ));
        }
        if chain.len() >= crate::launcher::MAX_INHERITS_DEPTH {
            return Err(format!(
                "Слишком длинная цепочка inheritsFrom у версии {version_id}"
            ));
        }
        let vjson_path = version_json_path(&game_dir, &current);
        let manifest_info = manifest
            .as_ref()
            .ok()
            .and_then(|m| m.versions.iter().find(|v| v.id == current).cloned());

        if let Some(info) = &manifest_info {
            emit(
                &*on_progress,
                "version",
                &format!("Скачивание файлов версии {current} (json + jar)…"),
                -1,
                -1,
            );
            if let Err(e) = ensure_file(
                &client,
                &info.url,
                &vjson_path,
                info.sha1.as_deref(),
                None,
                true,
            )
            .await
            {
                if !vjson_path.is_file() {
                    return Err(e);
                }
            }
        }

        if !vjson_path.is_file() {
            return Err(match &manifest {
                Err(e) => format!("Не удалось получить список версий Mojang: {e}"),
                Ok(m) => {
                    if m.versions.iter().any(|v| v.id == current) {
                        format!("Не удалось скачать {current}.json")
                    } else {
                        format!(
                            "Версия {current} не найдена ни в списке версий Mojang, ни в папке versions."
                        )
                    }
                }
            });
        }

        let raw = fs::read_to_string(&vjson_path)
            .map_err(|e| format!("Не удалось прочитать {}: {e}", vjson_path.display()))?;
        let value: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| format!("Ошибка разбора {}: {e}", vjson_path.display()))?;
        let parsed: VersionJson = serde_json::from_str(&raw)
            .map_err(|e| format!("Ошибка парсинга {}: {e}", vjson_path.display()))?;
        let parent = parsed
            .inherits_from
            .clone()
            .filter(|p| !p.trim().is_empty());
        chain.push(ChainItem {
            id: current.clone(),
            value,
            parsed,
        });
        match parent {
            Some(p) => current = p,
            None => break,
        }
    }

    // Install from the base vanilla version up to the requested (loader) version.
    for item in chain.iter().rev() {
        let is_base = std::ptr::eq(item, chain.last().unwrap());
        if is_base {
            emit(
                &*on_progress,
                "version",
                &format!("Проверка версии {}…", item.id),
                -1,
                -1,
            );
        }

        // Client jar (present in vanilla/base version JSONs).
        if let Some(client_dl) = item.value.get("downloads").and_then(|d| d.get("client")) {
            let url = client_dl
                .get("url")
                .and_then(|u| u.as_str())
                .ok_or_else(|| "В version.json нет downloads.client.url".to_string())?;
            let sha1 = client_dl.get("sha1").and_then(|s| s.as_str());
            let size = client_dl.get("size").and_then(|s| s.as_u64());
            let jar_path = version_dir(&game_dir, &item.id).join(format!("{}.jar", item.id));
            emit(
                &*on_progress,
                "version",
                "Проверка client.jar…",
                -1,
                1,
            );
            ensure_file(&client, url, &jar_path, sha1, size, true).await?;
            emit(&*on_progress, "version", "Файлы версии готовы", 1, 1);
        }

        // Logging config.
        if let Some(log_client) = item
            .parsed
            .logging
            .as_ref()
            .and_then(|l| l.client.as_ref())
        {
            if let Some(file) = item
                .value
                .get("logging")
                .and_then(|l| l.get("client"))
                .and_then(|c| c.get("file"))
            {
                if let Some(url) = file.get("url").and_then(|u| u.as_str()) {
                    let dest = game_dir
                        .join("assets")
                        .join("log_configs")
                        .join(&log_client.file.id);
                    let sha1 = file.get("sha1").and_then(|s| s.as_str());
                    let size = file.get("size").and_then(|s| s.as_u64());
                    let _ = ensure_file(&client, url, &dest, sha1, size, true).await;
                }
            }
        }

        // Libraries (base libraries first, then loader libraries).
        emit(
            &*on_progress,
            "libraries",
            &format!("Проверка библиотек {}…", item.id),
            -1,
            -1,
        );
        install_libraries(&client, &game_dir, &item.parsed, &item.id, &on_progress).await?;

        // Assets (only base/vanilla versions declare assetIndex).
        if let Some(asset_index_ref) = &item.parsed.asset_index {
            install_assets(&client, &game_dir, asset_index_ref, &on_progress).await?;
        }
    }

    let (effective, _base_id) = crate::launcher::load_effective_version(&game_dir, &version_id)?;
    emit(
        &*on_progress,
        "done",
        "Игра готова к запуску",
        -1,
        -1,
    );
    Ok(effective)
}

/// Makes sure only the version JSON for `version_id` is present (downloads it
/// from the manifest if needed) and returns it. Used for previews/details.
pub async fn ensure_version_json(
    client: &reqwest::Client,
    game_dir: &Path,
    version_id: &str,
) -> Result<Option<VersionJson>, String> {
    let vjson_path = version_json_path(game_dir, version_id);
    if !vjson_path.is_file() {
        let manifest = fetch_manifest_cached(client, game_dir, false).await?;
        let Some(info) = manifest.versions.iter().find(|v| v.id == version_id) else {
            return Ok(None);
        };
        ensure_file(
            client,
            &info.url,
            &vjson_path,
            info.sha1.as_deref(),
            None,
            true,
        )
        .await?;
    }
    let raw = fs::read_to_string(&vjson_path)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", vjson_path.display()))?;
    let parsed = serde_json::from_str(&raw)
        .map_err(|e| format!("Ошибка парсинга {}: {e}", vjson_path.display()))?;
    Ok(Some(parsed))
}

/// Returns the Java major version required by a version (follows inheritsFrom).
/// Iterative, with cycle and depth protection.
pub async fn required_java_major(
    client: &reqwest::Client,
    game_dir: &Path,
    version_id: &str,
) -> Result<Option<u32>, String> {
    let mut chain: Vec<String> = Vec::new();
    let mut current = version_id.to_string();
    loop {
        if chain.iter().any(|id| id == &current) {
            let mut path = chain.join(" → ");
            if !path.is_empty() {
                path.push_str(" → ");
            }
            path.push_str(&current);
            return Err(format!("Циклическая зависимость inheritsFrom: {path}"));
        }
        if chain.len() >= crate::launcher::MAX_INHERITS_DEPTH {
            return Err(format!(
                "Слишком длинная цепочка inheritsFrom у версии {version_id}"
            ));
        }
        chain.push(current.clone());

        let Some(v) = ensure_version_json(client, game_dir, &current).await? else {
            return Ok(None);
        };
        if let Some(java) = v.java_version.as_ref() {
            return Ok(Some(java.major_version));
        }
        match v.inherits_from.as_deref().filter(|p| !p.is_empty()) {
            Some(parent) => current = parent.to_string(),
            None => {
                // Old version JSONs have no javaVersion field: infer it from the
                // version id and release time instead of demanding the latest Java.
                let inferred = infer_java_major(&current, v.release_time.as_deref());
                return Ok(Some(inferred));
            }
        }
    }
}

/// Best-effort Java requirement for old versions whose JSON has no javaVersion.
fn infer_java_major(version_id: &str, release_time: Option<&str>) -> u32 {
    let id = version_id.trim();
    let (major, minor, patch) = {
        let mut parts = id.split('.');
        let a = parts.next().and_then(|p| p.parse::<u32>().ok());
        let b = parts.next().and_then(|p| p.parse::<u32>().ok());
        let c = parts
            .next()
            .and_then(|p| p.split('-').next())
            .and_then(|p| p.parse::<u32>().ok());
        (a, b, c)
    };
    if let Some(a) = major {
        if a == 1 {
            match minor {
                Some(m) if m <= 16 => return 8,
                Some(17) => return 16,
                Some(m) if m <= 20 => {
                    return if m == 20 && patch.is_some_and(|p| p >= 5) { 21 } else { 17 };
                }
                Some(21) => return 21,
                _ => {}
            }
        } else if a >= 2 {
            // Modern year-based versions (e.g. 26.3) without javaVersion are new.
            return 21;
        }
    }
    if let Some(year) = release_time.and_then(|t| t.get(..4)).and_then(|y| y.parse::<u32>().ok()) {
        let month = release_time
            .and_then(|t| t.get(5..7))
            .and_then(|m| m.parse::<u32>().ok())
            .unwrap_or(12);
        let (y, m) = (year, month);
        if (y, m) < (2021, 6) {
            return 8;
        }
        if (y, m) < (2021, 11) {
            return 16;
        }
        if (y, m) < (2024, 4) {
            return 17;
        }
        return 21;
    }
    // Unknown old-style id: 8 is the safest baseline for legacy versions.
    8
}

/// Re-exported so other modules can build library URLs consistently.
pub fn libraries_base_url() -> &'static str {
    LIBRARIES_BASE_URL
}

// ---------------------------------------------------------------------------
// Local file integrity check (no network)
// ---------------------------------------------------------------------------

pub const MAX_FILE_PROBLEMS: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProblem {
    /// "version", "library", "asset-index", "asset" or "logging".
    pub kind: String,
    pub name: String,
    pub path: String,
    /// "missing", "size", "sha1" or "corrupt".
    pub reason: String,
    pub size: Option<u64>,
    pub expected_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileCheckReport {
    pub version_id: String,
    pub checked_files: u64,
    pub checked_bytes: u64,
    pub missing: u64,
    pub corrupted: u64,
    pub ok: bool,
    pub truncated: bool,
    pub problems: Vec<FileProblem>,
}

struct FileCheckState<'a> {
    game_dir: &'a Path,
    report: FileCheckReport,
}

impl<'a> FileCheckState<'a> {
    fn problem(
        &mut self,
        kind: &str,
        name: &str,
        path: &Path,
        reason: &str,
        size: Option<u64>,
        expected_size: Option<u64>,
    ) {
        if reason == "missing" {
            self.report.missing += 1;
        } else {
            self.report.corrupted += 1;
        }
        if self.report.problems.len() < MAX_FILE_PROBLEMS {
            self.report.problems.push(FileProblem {
                kind: kind.to_string(),
                name: name.to_string(),
                path: path.to_string_lossy().to_string(),
                reason: reason.to_string(),
                size,
                expected_size,
            });
        } else {
            self.report.truncated = true;
        }
    }

    fn check(
        &mut self,
        kind: &str,
        name: &str,
        path: &Path,
        sha1: Option<&str>,
        size: Option<u64>,
    ) {
        self.report.checked_files += 1;
        let Ok(meta) = fs::metadata(path) else {
            self.problem(kind, name, path, "missing", None, size);
            return;
        };
        if !meta.is_file() {
            self.problem(kind, name, path, "missing", None, size);
            return;
        }
        let actual_size = meta.len();
        self.report.checked_bytes = self.report.checked_bytes.saturating_add(actual_size);
        if let Some(expected) = size {
            if actual_size != expected {
                self.problem(kind, name, path, "size", Some(actual_size), Some(expected));
                return;
            }
        }
        if let Some(expected) = sha1 {
            let matches = sha1_file(path)
                .map(|actual| actual.eq_ignore_ascii_case(expected))
                .unwrap_or(false);
            if !matches {
                self.problem(kind, name, path, "sha1", Some(actual_size), size);
            }
        }
    }
}

fn plain_version_component(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.len() <= 128
        && !value.contains('/')
        && !value.contains('\\')
        && !value.contains('\0')
        && !value.contains(':')
}

fn check_asset_index(state: &mut FileCheckState<'_>, index_ref: &AssetIndexRef) {
    let assets_dir = state.game_dir.join("assets");
    let index_rel = format!("indexes/{}.json", index_ref.id);
    let index_path = assets_dir.join("indexes").join(format!("{}.json", index_ref.id));
    state.check(
        "asset-index",
        &index_rel,
        &index_path,
        index_ref.sha1.as_deref(),
        index_ref.size,
    );
    let Ok(raw) = fs::read(&index_path) else {
        return;
    };
    let index: AssetIndexFile = match serde_json::from_slice(&raw) {
        Ok(index) => index,
        Err(_) => {
            state.problem(
                "asset-index",
                &index_rel,
                &index_path,
                "corrupt",
                Some(raw.len() as u64),
                index_ref.size,
            );
            return;
        }
    };
    let mut names: Vec<&String> = index.objects.keys().collect();
    names.sort();
    let mut seen: HashSet<String> = HashSet::new();
    for name in names {
        let Some(object) = index.objects.get(name) else {
            continue;
        };
        let hash = object.hash.to_ascii_lowercase();
        if hash.len() < 2 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            state.problem(
                "asset",
                name,
                &assets_dir.join("objects"),
                "corrupt",
                None,
                Some(object.size),
            );
            continue;
        }
        if !seen.insert(hash.clone()) {
            continue;
        }
        let path = assets_dir
            .join("objects")
            .join(&hash[..2])
            .join(&hash);
        state.check("asset", name, &path, Some(&hash), Some(object.size));
    }
}

/// Locally verifies that every file of an installed version (its `inheritsFrom`
/// chain, client jars, libraries, logging config and assets) exists and matches
/// the SHA1/size declared in the version JSONs. Never touches the network.
pub fn check_installed(game_dir: &Path, version_id: &str) -> FileCheckReport {
    let version_id = version_id.trim().to_string();
    let mut state = FileCheckState {
        game_dir,
        report: FileCheckReport {
            version_id: version_id.clone(),
            ..Default::default()
        },
    };
    if !plain_version_component(&version_id) {
        state.problem(
            "version",
            &version_id,
            &game_dir.join("versions"),
            "corrupt",
            None,
            None,
        );
        state.report.ok = false;
        return state.report;
    }

    // Walk the inheritsFrom chain using only local JSON files.
    let mut chain: Vec<(String, serde_json::Value, VersionJson)> = Vec::new();
    let mut current = version_id.clone();
    let mut visited: HashSet<String> = HashSet::new();
    loop {
        let vjson_path = version_json_path(game_dir, &current);
        let vjson_name = format!("{current}.json");
        if !visited.insert(current.clone()) {
            state.problem("version", &vjson_name, &vjson_path, "corrupt", None, None);
            break;
        }
        if chain.len() >= 32 {
            state.problem("version", &vjson_name, &vjson_path, "corrupt", None, None);
            break;
        }
        let raw = match fs::read_to_string(&vjson_path) {
            Ok(raw) => raw,
            Err(_) => {
                state.problem("version", &vjson_name, &vjson_path, "missing", None, None);
                break;
            }
        };
        let value: serde_json::Value = match serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(_) => {
                state.problem(
                    "version",
                    &vjson_name,
                    &vjson_path,
                    "corrupt",
                    Some(raw.len() as u64),
                    None,
                );
                break;
            }
        };
        let parsed: VersionJson = match serde_json::from_value(value.clone()) {
            Ok(parsed) => parsed,
            Err(_) => {
                state.problem(
                    "version",
                    &vjson_name,
                    &vjson_path,
                    "corrupt",
                    Some(raw.len() as u64),
                    None,
                );
                break;
            }
        };
        let parent = parsed
            .inherits_from
            .clone()
            .filter(|p| !p.trim().is_empty());
        chain.push((current.clone(), value, parsed));
        match parent {
            Some(p) if plain_version_component(&p) => current = p,
            Some(p) => {
                let path = game_dir.join("versions").join(&p);
                state.problem(
                    "version",
                    &format!("{p}.json"),
                    &path,
                    "corrupt",
                    None,
                    None,
                );
                break;
            }
            None => break,
        }
    }

    let libraries_dir = game_dir.join("libraries");
    let empty_features: HashMap<&str, bool> = HashMap::new();
    for (id, value, parsed) in &chain {
        // Client jar.
        if let Some(client_dl) = value.get("downloads").and_then(|d| d.get("client")) {
            if client_dl.get("url").and_then(|u| u.as_str()).is_some() {
                let sha1 = client_dl.get("sha1").and_then(|s| s.as_str());
                let size = client_dl.get("size").and_then(|s| s.as_u64());
                let jar_path = version_dir(game_dir, id).join(format!("{id}.jar"));
                state.check(
                    "version",
                    &format!("{id}.jar"),
                    &jar_path,
                    sha1,
                    size,
                );
            }
        }
        // Logging config.
        if let Some(file) = value
            .get("logging")
            .and_then(|l| l.get("client"))
            .and_then(|c| c.get("file"))
        {
            if file.get("url").and_then(|u| u.as_str()).is_some() {
                if let Some(log_id) = file.get("id").and_then(|v| v.as_str()) {
                    if plain_version_component(log_id) {
                        let dest = game_dir
                            .join("assets")
                            .join("log_configs")
                            .join(log_id);
                        let sha1 = file.get("sha1").and_then(|s| s.as_str());
                        let size = file.get("size").and_then(|s| s.as_u64());
                        state.check("logging", log_id, &dest, sha1, size);
                    }
                }
            }
        }
        // Libraries.
        for lib in &parsed.libraries {
            if !rules_allow(&lib.rules, &empty_features) {
                continue;
            }
            if let Some(artifact) = lib.resolve_main_artifact() {
                let dest = libraries_dir.join(&artifact.rel_path);
                state.check(
                    "library",
                    &artifact.rel_path,
                    &dest,
                    artifact.sha1.as_deref(),
                    artifact.size,
                );
            }
            for artifact in lib.resolve_classifier_artifacts() {
                let dest = libraries_dir.join(&artifact.rel_path);
                state.check(
                    "library",
                    &artifact.rel_path,
                    &dest,
                    artifact.sha1.as_deref(),
                    artifact.size,
                );
            }
        }
        // Assets (declared only by vanilla/base versions in the chain).
        if let Some(index_ref) = &parsed.asset_index {
            check_asset_index(&mut state, index_ref);
        }
    }

    state.report.ok = state.report.problems.is_empty();
    state.report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_java_major_for_legacy_and_modern_versions() {
        assert_eq!(infer_java_major("1.8.9", None), 8);
        assert_eq!(infer_java_major("1.12.2", None), 8);
        assert_eq!(infer_java_major("1.16.5", None), 8);
        assert_eq!(infer_java_major("1.17.1", None), 16);
        assert_eq!(infer_java_major("1.18.2", None), 17);
        assert_eq!(infer_java_major("1.20.4", None), 17);
        assert_eq!(infer_java_major("1.20.5", None), 21);
        assert_eq!(infer_java_major("1.21.1", None), 21);
        assert_eq!(infer_java_major("26.3", None), 21);
        assert_eq!(infer_java_major("1.12.2", Some("2017-09-18T08:00:00+00:00")), 8);
        // Unknown id -> release time fallback.
        assert_eq!(infer_java_major("custom", Some("2022-01-01T00:00:00+00:00")), 17);
        assert_eq!(infer_java_major("custom", Some("2024-06-01T00:00:00+00:00")), 21);
        assert_eq!(infer_java_major("custom", None), 8);
    }

    fn temp_game(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-installer-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn seed_install(game_dir: &Path) -> (String, String, String) {
        let client = b"client-jar-bytes".to_vec();
        let lib = b"library-bytes".to_vec();
        let asset = b"sound-bytes".to_vec();
        let log = b"<log config/>".to_vec();
        let loader_lib = b"fabric-loader-jar".to_vec();
        let client_sha = sha1_bytes(&client);
        let lib_sha = sha1_bytes(&lib);
        let asset_sha = sha1_bytes(&asset);
        let log_sha = sha1_bytes(&log);
        let loader_sha = sha1_bytes(&loader_lib);

        write_file(&game_dir.join("versions/1.0/1.0.jar"), &client);
        write_file(&game_dir.join("versions/1.0/1.0.json"), r#"{
            "id": "1.0",
            "type": "release",
            "mainClass": "net.minecraft.client.main.Main",
            "downloads": {
                "client": {"url": "https://example.invalid/client.jar", "sha1": "CLIENT_SHA", "size": CLIENT_SIZE}
            },
            "logging": {"client": {"argument": "-Dlog4j.configurationFile=${path}", "file": {"id": "client-1.0.xml", "url": "https://example.invalid/log.xml", "sha1": "LOG_SHA", "size": LOG_SIZE}}},
            "libraries": [
                {"name": "com.example:lib:1.0", "downloads": {"artifact": {"path": "com/example/lib/1.0/lib-1.0.jar", "url": "https://example.invalid/lib.jar", "sha1": "LIB_SHA", "size": LIB_SIZE}}}
            ],
            "assetIndex": {"id": "1.0", "url": "https://example.invalid/index.json", "sha1": "INDEX_SHA", "size": INDEX_SIZE}
        }"#
        .replace("CLIENT_SHA", &client_sha)
        .replace("CLIENT_SIZE", &client.len().to_string())
        .replace("LOG_SHA", &log_sha)
        .replace("LOG_SIZE", &log.len().to_string())
        .replace("LIB_SHA", &lib_sha)
        .replace("LIB_SIZE", &lib.len().to_string())
        .replace("INDEX_SHA", &sha1_bytes(b"{}"))
        .replace("INDEX_SIZE", "2")
        .as_bytes());
        write_file(&game_dir.join("libraries/com/example/lib/1.0/lib-1.0.jar"), &lib);
        write_file(&game_dir.join("assets/log_configs/client-1.0.xml"), &log);

        let index = format!(
            r#"{{"objects":{{"minecraft/sounds/a.ogg":{{"hash":"{asset_sha}","size":{}}}}}}}"#,
            asset.len()
        );
        let index_sha = sha1_bytes(index.as_bytes());
        // Rewrite the version JSON with the real index sha1/size now that the index is known.
        let vjson_path = game_dir.join("versions/1.0/1.0.json");
        let raw = fs::read_to_string(&vjson_path).unwrap();
        let fixed = raw
            .replace(&sha1_bytes(b"{}"), &index_sha)
            .replace("\"size\": 2", &format!("\"size\": {}", index.len()));
        // The naive replace above only touches the assetIndex size (JSON field order is fixed in the template).
        write_file(&vjson_path, fixed.as_bytes());
        write_file(&game_dir.join("assets/indexes/1.0.json"), index.as_bytes());
        write_file(
            &game_dir.join("assets/objects").join(&asset_sha[..2]).join(&asset_sha),
            &asset,
        );

        write_file(
            &game_dir.join("versions/fabric-1.0/fabric-1.0.json"),
            format!(
                r#"{{
                    "id": "fabric-1.0",
                    "inheritsFrom": "1.0",
                    "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
                    "libraries": [
                        {{"name": "net.fabricmc:loader:0.16", "url": "https://example.invalid/", "sha1": "{loader_sha}", "size": {}}}
                    ]
                }}"#,
                loader_lib.len()
            )
            .as_bytes(),
        );
        write_file(
            &game_dir.join("libraries/net/fabricmc/loader/0.16/loader-0.16.jar"),
            &loader_lib,
        );
        (lib_sha, asset_sha, log_sha)
    }

    #[test]
    fn check_installed_reports_ok_and_finds_missing_and_corrupted_files() {
        let game = temp_game("intact");
        let (_lib_sha, asset_sha, _log_sha) = seed_install(&game);

        let report = check_installed(&game, "fabric-1.0");
        assert!(report.ok, "problems: {:?}", report.problems);
        assert_eq!(report.version_id, "fabric-1.0");
        // client jar, logging config, library, asset index, 1 asset, loader library.
        assert_eq!(report.checked_files, 6);
        assert_eq!(report.missing, 0);
        assert_eq!(report.corrupted, 0);
        assert!(report.checked_bytes >= (17 + 11 + 13 + 10 + 2) as u64);
        assert!(!report.truncated);

        // Break things: remove client jar + logging config, corrupt library (same size), resize asset.
        fs::remove_file(game.join("versions/1.0/1.0.jar")).unwrap();
        fs::remove_file(game.join("assets/log_configs/client-1.0.xml")).unwrap();
        write_file(
            &game.join("libraries/com/example/lib/1.0/lib-1.0.jar"),
            b"LIBRARY-BYTES", // same length as "library-bytes"
        );
        write_file(
            &game.join("assets/objects").join(&asset_sha[..2]).join(&asset_sha),
            b"short",
        );

        let report = check_installed(&game, "fabric-1.0");
        assert!(!report.ok);
        assert_eq!(report.checked_files, 6);
        assert_eq!(report.missing, 2);
        assert_eq!(report.corrupted, 2);
        let reason_for = |kind: &str, needle: &str| -> Option<String> {
            report
                .problems
                .iter()
                .find(|p| p.kind == kind && p.name.contains(needle))
                .map(|p| p.reason.clone())
        };
        assert_eq!(reason_for("version", "1.0.jar").as_deref(), Some("missing"));
        assert_eq!(reason_for("logging", "client-1.0.xml").as_deref(), Some("missing"));
        assert_eq!(reason_for("library", "lib-1.0.jar").as_deref(), Some("sha1"));
        assert_eq!(reason_for("asset", "a.ogg").as_deref(), Some("size"));
        let asset_problem = report.problems.iter().find(|p| p.kind == "asset").unwrap();
        assert_eq!(asset_problem.expected_size, Some(11));
        assert_eq!(asset_problem.size, Some(5));
        assert!(asset_problem.path.contains("assets"));

        // A missing base version JSON breaks the inheritsFrom chain.
        fs::remove_file(game.join("versions/1.0/1.0.json")).unwrap();
        let broken = check_installed(&game, "fabric-1.0");
        assert!(!broken.ok);
        assert!(broken
            .problems
            .iter()
            .any(|p| p.kind == "version" && p.name == "1.0.json" && p.reason == "missing"));
        // The loader library is still checked.
        assert!(broken.checked_files >= 1);

        // Completely unknown version and unsafe ids.
        let missing = check_installed(&game, "no-such-version");
        assert!(!missing.ok);
        assert_eq!(missing.missing, 1);
        assert_eq!(missing.problems[0].kind, "version");
        assert_eq!(missing.problems[0].reason, "missing");
        let unsafe_id = check_installed(&game, "../escape");
        assert!(!unsafe_id.ok);
        assert_eq!(unsafe_id.corrupted, 1);
        assert_eq!(unsafe_id.problems[0].reason, "corrupt");
        let _ = fs::remove_dir_all(&game);
    }

    #[test]
    fn check_installed_detects_corrupt_asset_index_and_ignores_disallowed_rules() {
        let game = temp_game("index");
        seed_install(&game);

        // Corrupt the asset index: JSON is valid but sha1/size no longer match.
        write_file(&game.join("assets/indexes/1.0.json"), b"{ \"objects\": {} }");
        let report = check_installed(&game, "fabric-1.0");
        assert!(!report.ok);
        assert!(report
            .problems
            .iter()
            .any(|p| p.kind == "asset-index" && p.reason == "size"));
        // Index still parses as empty objects, so the original asset is not checked.
        assert!(!report.problems.iter().any(|p| p.kind == "asset"));

        // Invalid JSON index.
        write_file(&game.join("assets/indexes/1.0.json"), b"not json");
        let report = check_installed(&game, "fabric-1.0");
        assert!(report
            .problems
            .iter()
            .any(|p| p.kind == "asset-index" && p.reason == "corrupt"));

        // A library with disallowed OS rules is not required.
        let vjson = game.join("versions/fabric-1.0/fabric-1.0.json");
        let raw = fs::read_to_string(&vjson).unwrap();
        let with_rule = raw.replace(
            "\"libraries\": [",
            "\"libraries\": [{\"name\": \"only.other:os:1.0\", \"rules\": [{\"action\": \"allow\", \"os\": {\"name\": \"other-os\"}}], \"downloads\": {\"artifact\": {\"path\": \"only/other/os/1.0/os-1.0.jar\", \"url\": \"https://example.invalid/x.jar\"}}},",
        );
        write_file(&vjson, with_rule.as_bytes());
        let report = check_installed(&game, "fabric-1.0");
        assert!(!report
            .problems
            .iter()
            .any(|p| p.name.contains("only/other/os")));
        let _ = fs::remove_dir_all(&game);
    }
}
