use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::installer::{self, ensure_file, fetch_bytes};
use crate::models::ProgressPayload;

pub const FABRIC_META_BASE: &str = "https://meta.fabricmc.net/v2";
pub const FORGE_PROMOTIONS_URL: &str =
    "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
pub const FORGE_MAVEN_BASE: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge/";
pub const QUILT_META_BASE: &str = "https://meta.quiltmc.org/v3";
pub const NEOFORGE_MAVEN_BASE: &str = "https://maven.neoforged.net/releases/net/neoforged/";
pub const OPTIFINE_LIST_BASE: &str = "https://bmclapi2.bangbang93.com/optifine";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderVersion {
    pub version: String,
    pub stable: bool,
    pub recommended: bool,
}

#[derive(Debug, Deserialize)]
struct FabricLoaderEntry {
    loader: FabricLoaderInfo,
}

#[derive(Debug, Deserialize)]
struct FabricLoaderInfo {
    version: String,
    #[serde(default)]
    stable: bool,
}

fn emit(on_progress: &impl Fn(ProgressPayload), stage: &str, label: &str) {
    on_progress(ProgressPayload {
        stage: stage.to_string(),
        label: label.to_string(),
        progress: -1,
        total: -1,
    });
}

/// Lists Fabric loader versions available for a Minecraft version.
pub async fn list_fabric_loaders(
    client: &reqwest::Client,
    game_version: &str,
) -> Result<Vec<LoaderVersion>, String> {
    let url = format!("{FABRIC_META_BASE}/versions/loader/{game_version}");
    let bytes = fetch_bytes(client, &url).await.map_err(|e| {
        format!("Не удалось получить список версий Fabric для {game_version}: {e}")
    })?;
    let entries: Vec<FabricLoaderEntry> = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Ошибка разбора ответа Fabric Meta: {e}"))?;
    Ok(entries
        .into_iter()
        .map(|e| LoaderVersion {
            version: e.loader.version,
            stable: e.loader.stable,
            recommended: e.loader.stable,
        })
        .collect())
}

/// Reads "recommended" and "latest" promotions for a Minecraft version.
async fn forge_promotions(
    client: &reqwest::Client,
    game_version: &str,
) -> Result<(Option<String>, Option<String>), String> {
    let bytes = fetch_bytes(client, FORGE_PROMOTIONS_URL)
        .await
        .map_err(|e| format!("Не удалось получить список версий Forge: {e}"))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Ошибка разбора ответа Forge: {e}"))?;
    let promos = value
        .get("promos")
        .and_then(|p| p.as_object())
        .ok_or_else(|| "Некорректный ответ сервера Forge".to_string())?;
    let get = |key: String| -> Option<String> {
        promos
            .get(&key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    Ok((
        get(format!("{game_version}-recommended")),
        get(format!("{game_version}-latest")),
    ))
}

fn version_sort_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

/// Extracts Forge loader versions for `game_version` from maven-metadata.xml.
fn parse_forge_maven_versions(xml: &str, game_version: &str) -> Vec<String> {
    let prefix = format!("{game_version}-");
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        let after = &rest[start + "<version>".len()..];
        let Some(end) = after.find("</version>") else {
            break;
        };
        let raw = after[..end].trim();
        if let Some(ver) = raw.strip_prefix(&prefix) {
            let ver = ver.trim();
            if !ver.is_empty() && seen.insert(ver.to_string()) {
                out.push(ver.to_string());
            }
        }
        rest = &after[end + "</version>".len()..];
    }
    out.sort_by(|a, b| {
        version_sort_key(b)
            .cmp(&version_sort_key(a))
            .then_with(|| b.cmp(a))
    });
    out
}

/// Lists Forge versions for a Minecraft version (full maven list when available).
pub async fn list_forge_versions(
    client: &reqwest::Client,
    game_version: &str,
) -> Result<Vec<LoaderVersion>, String> {
    let maven_url = format!("{FORGE_MAVEN_BASE}maven-metadata.xml");
    let maven = match fetch_bytes(client, &maven_url).await {
        Ok(bytes) => Some(parse_forge_maven_versions(
            &String::from_utf8_lossy(&bytes),
            game_version,
        )),
        Err(_) => None,
    };
    let promos = forge_promotions(client, game_version).await;

    let mut versions = maven
        .as_ref()
        .filter(|list| !list.is_empty())
        .cloned()
        .unwrap_or_default();

    let (recommended, latest) = match promos {
        Ok(pair) => (pair.0, pair.1),
        Err(err) => {
            if versions.is_empty() {
                return Err(err);
            }
            (None, None)
        }
    };

    if versions.is_empty() {
        if let Some(r) = recommended.clone() {
            versions.push(r);
        }
        if let Some(l) = latest.clone() {
            if !versions.iter().any(|v| v == &l) {
                versions.push(l);
            }
        }
    } else {
        for v in [&recommended, &latest] {
            if let Some(v) = v {
                if !versions.iter().any(|x| x == v) {
                    versions.push(v.clone());
                }
            }
        }
    }

    if versions.is_empty() {
        return Ok(Vec::new());
    }

    let mut out: Vec<LoaderVersion> = versions
        .iter()
        .map(|v| {
            let is_recommended = recommended.as_deref() == Some(v.as_str());
            let is_latest = latest.as_deref() == Some(v.as_str());
            LoaderVersion {
                version: v.clone(),
                stable: is_recommended || (maven.is_none() && is_latest),
                recommended: is_recommended,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.recommended
            .cmp(&a.recommended)
            .then_with(|| {
                version_sort_key(&b.version).cmp(&version_sort_key(&a.version))
            })
            .then_with(|| b.version.cmp(&a.version))
    });
    Ok(out)
}

/// Downloads the Fabric loader profile JSON and stores it as
/// `versions/<loader id>/<loader id>.json`. Returns the loader version id.
pub async fn install_fabric<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    game_version: &str,
    loader_version: Option<&str>,
    on_progress: &F,
) -> Result<String, String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    emit(on_progress, "loader", "Получение профиля Fabric…");
    let loader = match loader_version.filter(|s| !s.trim().is_empty()) {
        Some(v) => v.trim().to_string(),
        None => {
            let list = list_fabric_loaders(client, game_version).await?;
            list.iter()
                .find(|l| l.stable)
                .or_else(|| list.first())
                .map(|l| l.version.clone())
                .ok_or_else(|| format!("Fabric не поддерживает версию Minecraft {game_version}."))?
        }
    };

    let url = format!("{FABRIC_META_BASE}/versions/loader/{game_version}/{loader}/profile/json");
    let bytes = fetch_bytes(client, &url).await.map_err(|e| {
        format!("Не удалось получить профиль Fabric {loader} для {game_version}: {e}")
    })?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Ошибка разбора профиля Fabric: {e}"))?;
    let id = value
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .ok_or_else(|| "В ответе Fabric нет id профиля".to_string())?;

    let dir = installer::version_dir(game_dir, &id);
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", dir.display()))?;
    let path = dir.join(format!("{id}.json"));
    let pretty = serde_json::to_string_pretty(&value)
        .map_err(|e| format!("Ошибка сериализации профиля Fabric: {e}"))?;
    fs::write(&path, pretty).map_err(|e| format!("Не удалось записать {}: {e}", path.display()))?;

    emit(
        on_progress,
        "loader",
        &format!("Fabric {loader} для {game_version} установлен"),
    );
    Ok(id)
}

/// Extracts the loader version from a Fabric version id (`fabric-loader-<ver>-<mc>`).
pub fn loader_from_fabric_id(version_id: &str, game_version: &str) -> String {
    let prefix = "fabric-loader-";
    let suffix = format!("-{game_version}");
    let inner = version_id.strip_prefix(prefix).unwrap_or(version_id);
    inner.strip_suffix(&suffix).unwrap_or(inner).to_string()
}

fn tail(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        text.to_string()
    } else {
        chars[chars.len() - max_chars..].iter().collect()
    }
}

fn find_forge_version_id(game_dir: &Path, game_version: &str, forge_version: &str) -> Option<String> {
    let versions_dir = game_dir.join("versions");
    let modern = format!("{game_version}-forge-{forge_version}");
    if versions_dir.join(&modern).join(format!("{modern}.json")).is_file() {
        return Some(modern);
    }
    // Legacy naming schemes: scan version JSONs with a matching inheritsFrom.
    let entries = fs::read_dir(&versions_dir).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(name) = dir.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()) else {
            continue;
        };
        let json_path = dir.join(format!("{name}.json"));
        let Ok(raw) = fs::read_to_string(&json_path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let inherits = value.get("inheritsFrom").and_then(|v| v.as_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        if inherits == game_version
            && lower.contains("forge")
            && lower.contains(&forge_version.to_ascii_lowercase())
        {
            return Some(name);
        }
    }
    None
}

/// Installs Forge by downloading the official installer jar and running it in
/// headless client mode (`--installClient <game_dir>`). Returns the created version id.
pub async fn install_forge<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    java_path: &str,
    game_version: &str,
    forge_version: &str,
    on_progress: &F,
) -> Result<String, String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    let forge_version = forge_version.trim();
    if forge_version.is_empty() {
        return Err("Не выбрана версия Forge.".to_string());
    }
    let full = format!("{game_version}-{forge_version}");
    let installer_url = format!("{FORGE_MAVEN_BASE}{full}/forge-{full}-installer.jar");
    let jar_path = game_dir.join(format!("forge-{full}-installer.jar"));

    emit(
        on_progress,
        "loader",
        &format!("Скачивание установщика Forge {forge_version} для {game_version}…"),
    );
    // Always use a fresh installer jar: an existing file may be corrupt, and
    // ensure_file without a SHA1 would consider any file valid.
    let _ = fs::remove_file(&jar_path);
    ensure_file(client, &installer_url, &jar_path, None, None, false)
        .await
        .map_err(|e| format!("Не удалось скачать установщик Forge: {e}"))?;

    let result: Result<String, String> = async {
        fs::create_dir_all(game_dir)
            .map_err(|e| format!("Не удалось создать папку {}: {e}", game_dir.display()))?;
        let launcher_profiles = game_dir.join("launcher_profiles.json");
        if !launcher_profiles.is_file() {
            fs::write(&launcher_profiles, "{\"profiles\":{}}")
                .map_err(|e| format!("Не удалось создать launcher_profiles.json: {e}"))?;
        }

        emit(
            on_progress,
            "loader",
            "Запуск установщика Forge (может занять несколько минут)…",
        );
        let mut cmd = Command::new(java_path);
        cmd.arg("-jar")
            .arg(&jar_path)
            .arg("--installClient")
            .arg(game_dir)
            .current_dir(game_dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Не удалось запустить установщик Forge: {e}"))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let combined = format!("{}\n{}", stdout.trim(), stderr.trim());

        if !output.status.success() {
            return Err(format!(
                "Установщик Forge завершился с ошибкой ({}): {}",
                output.status,
                tail(combined.trim(), 900)
            ));
        }

        let Some(version_id) = find_forge_version_id(game_dir, game_version, forge_version) else {
            return Err(format!(
                "Установщик Forge завершился, но версия для {full} не найдена в папке versions. Лог установщика: {}",
                tail(combined.trim(), 700)
            ));
        };

        emit(
            on_progress,
            "loader",
            &format!("Forge {forge_version} для {game_version} установлен"),
        );
        Ok(version_id)
    }
    .await;

    // Remove the installer jar on both success and failure paths.
    let _ = fs::remove_file(&jar_path);
    result
}

// ---------------------------------------------------------------------------
// Quilt
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct QuiltLoaderEntry {
    loader: QuiltLoaderInfo,
}

#[derive(Debug, Deserialize)]
struct QuiltLoaderInfo {
    version: String,
}

fn is_stable_loader_version(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    !(lower.contains("beta")
        || lower.contains("alpha")
        || lower.contains("pre")
        || lower.contains("rc")
        || lower.contains("snapshot"))
}

/// Parses the Quilt loader list. Quilt does not flag stable builds, so builds
/// without beta/alpha/rc markers are treated as stable. Newest builds first.
pub fn parse_quilt_loaders(bytes: &[u8]) -> Result<Vec<LoaderVersion>, String> {
    let entries: Vec<QuiltLoaderEntry> = serde_json::from_slice(bytes)
        .map_err(|e| format!("Ошибка разбора ответа Quilt Meta: {e}"))?;
    let mut versions: Vec<String> = entries
        .into_iter()
        .map(|e| e.loader.version.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect();
    versions.sort_by(|a, b| {
        version_sort_key(b)
            .cmp(&version_sort_key(a))
            .then_with(|| b.cmp(a))
    });
    versions.dedup();
    let recommended_index = versions
        .iter()
        .position(|v| is_stable_loader_version(v))
        .or_else(|| if versions.is_empty() { None } else { Some(0) });
    Ok(versions
        .into_iter()
        .enumerate()
        .map(|(i, version)| {
            let stable = is_stable_loader_version(&version);
            LoaderVersion {
                recommended: Some(i) == recommended_index,
                stable,
                version,
            }
        })
        .collect())
}

pub async fn list_quilt_loaders(
    client: &reqwest::Client,
    game_version: &str,
) -> Result<Vec<LoaderVersion>, String> {
    let url = format!("{QUILT_META_BASE}/versions/loader/{game_version}");
    let bytes = fetch_bytes(client, &url).await.map_err(|e| {
        format!("Не удалось получить список версий Quilt для {game_version}: {e}")
    })?;
    parse_quilt_loaders(&bytes)
}

fn loader_version_from_id(version_id: &str, prefix: &str, game_version: &str) -> String {
    let suffix = format!("-{game_version}");
    let inner = version_id.strip_prefix(prefix).unwrap_or(version_id);
    inner.strip_suffix(&suffix).unwrap_or(inner).to_string()
}

/// Downloads the Quilt loader profile JSON and stores it as
/// `versions/<loader id>/<loader id>.json`. Returns the loader version id.
pub async fn install_quilt<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    game_version: &str,
    loader_version: Option<&str>,
    on_progress: &F,
) -> Result<String, String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    emit(on_progress, "loader", "Получение профиля Quilt…");
    let loader = match loader_version.filter(|s| !s.trim().is_empty()) {
        Some(v) => v.trim().to_string(),
        None => {
            let list = list_quilt_loaders(client, game_version).await?;
            list.iter()
                .find(|l| l.recommended)
                .or_else(|| list.iter().find(|l| l.stable))
                .or_else(|| list.first())
                .map(|l| l.version.clone())
                .ok_or_else(|| format!("Quilt не поддерживает версию Minecraft {game_version}."))?
        }
    };
    let url = format!("{QUILT_META_BASE}/versions/loader/{game_version}/{loader}/profile/json");
    let bytes = fetch_bytes(client, &url).await.map_err(|e| {
        format!("Не удалось получить профиль Quilt {loader} для {game_version}: {e}")
    })?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Ошибка разбора профиля Quilt: {e}"))?;
    let id = value
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .ok_or_else(|| "В ответе Quilt нет id профиля".to_string())?;
    let dir = installer::version_dir(game_dir, &id);
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", dir.display()))?;
    let path = dir.join(format!("{id}.json"));
    let pretty = serde_json::to_string_pretty(&value)
        .map_err(|e| format!("Ошибка сериализации профиля Quilt: {e}"))?;
    fs::write(&path, pretty)
        .map_err(|e| format!("Не удалось записать {}: {e}", path.display()))?;
    emit(
        on_progress,
        "loader",
        &format!("Quilt {loader} для {game_version} установлен"),
    );
    Ok(id)
}

pub fn loader_from_quilt_id(version_id: &str, game_version: &str) -> String {
    loader_version_from_id(version_id, "quilt-loader-", game_version)
}

// ---------------------------------------------------------------------------
// NeoForge
// ---------------------------------------------------------------------------

fn parse_maven_versions(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<version>") {
        let after = &rest[start + "<version>".len()..];
        let Some(end) = after.find("</version>") else {
            break;
        };
        let raw = after[..end].trim();
        if !raw.is_empty() {
            out.push(raw.to_string());
        }
        rest = &after[end + "</version>".len()..];
    }
    out
}

/// NeoForge version prefix for modern (1.20.2+) Minecraft versions:
/// `1.21.1` → `21.1.`, `26.3` → `26.3.`.
pub fn neoforge_prefix(game_version: &str) -> String {
    let mc = game_version.trim();
    if let Some(rest) = mc.strip_prefix("1.") {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() >= 2 {
            return format!("{}.{}.", parts[0], parts[1]);
        }
    }
    format!("{mc}.")
}

fn sort_loader_versions(mut versions: Vec<String>) -> Vec<String> {
    versions.sort_by(|a, b| {
        version_sort_key(b)
            .cmp(&version_sort_key(a))
            .then_with(|| b.cmp(a))
    });
    versions.dedup();
    versions
}

fn parse_neoforge_metadata(xml: &str, game_version: &str, legacy: bool) -> Vec<String> {
    let mc = game_version.trim();
    let versions = parse_maven_versions(xml);
    let filtered: Vec<String> = if legacy {
        let prefix = format!("{mc}-");
        versions
            .into_iter()
            .filter_map(|v| v.strip_prefix(&prefix).map(|s| s.to_string()))
            .filter(|v| !v.is_empty())
            .collect()
    } else {
        let prefix = neoforge_prefix(mc);
        versions
            .into_iter()
            .filter(|v| v.starts_with(&prefix))
            .collect()
    };
    sort_loader_versions(filtered)
}

fn loader_versions_from_strings(versions: Vec<String>) -> Vec<LoaderVersion> {
    let recommended_index = versions
        .iter()
        .position(|v| is_stable_loader_version(v))
        .or_else(|| if versions.is_empty() { None } else { Some(0) });
    versions
        .into_iter()
        .enumerate()
        .map(|(i, version)| {
            let stable = is_stable_loader_version(&version);
            LoaderVersion {
                recommended: Some(i) == recommended_index,
                stable,
                version,
            }
        })
        .collect()
}

/// Lists NeoForge versions for a Minecraft version. Modern versions come from
/// `net.neoforged:neoforge`, legacy 1.20.1 builds from `net.neoforged:forge`.
pub async fn list_neoforge_versions(
    client: &reqwest::Client,
    game_version: &str,
) -> Result<Vec<LoaderVersion>, String> {
    let modern_url = format!("{NEOFORGE_MAVEN_BASE}neoforge/maven-metadata.xml");
    let legacy_url = format!("{NEOFORGE_MAVEN_BASE}forge/maven-metadata.xml");
    let modern = match fetch_bytes(client, &modern_url).await {
        Ok(bytes) => parse_neoforge_metadata(&String::from_utf8_lossy(&bytes), game_version, false),
        Err(_) => Vec::new(),
    };
    if !modern.is_empty() {
        return Ok(loader_versions_from_strings(modern));
    }
    let legacy = match fetch_bytes(client, &legacy_url).await {
        Ok(bytes) => parse_neoforge_metadata(&String::from_utf8_lossy(&bytes), game_version, true),
        Err(err) => {
            if modern.is_empty() {
                // Both lists are empty/failed: report a clear error unless the
                // modern metadata was fetched fine and simply has no builds.
                return match fetch_bytes(client, &modern_url).await {
                    Ok(_) => Ok(Vec::new()),
                    Err(_) => Err(format!(
                        "Не удалось получить список версий NeoForge: {err}"
                    )),
                };
            }
            Vec::new()
        }
    };
    Ok(loader_versions_from_strings(legacy))
}

fn version_ids(game_dir: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    if let Ok(entries) = fs::read_dir(game_dir.join("versions")) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    ids.insert(name.to_string());
                }
            }
        }
    }
    ids
}

fn find_version_with_inherits(
    game_dir: &Path,
    game_version: &str,
    version_hint: &str,
    markers: &[&str],
) -> Option<String> {
    let versions_dir = game_dir.join("versions");
    let entries = fs::read_dir(&versions_dir).ok()?;
    let mut fallback: Option<String> = None;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(name) = dir.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()) else {
            continue;
        };
        let Ok(raw) = fs::read_to_string(dir.join(format!("{name}.json"))) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let inherits = value.get("inheritsFrom").and_then(|v| v.as_str()).unwrap_or("");
        if inherits != game_version {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let marker_ok = markers.iter().any(|m| lower.contains(&m.to_ascii_lowercase()));
        if !marker_ok {
            continue;
        }
        let hint = version_hint.to_ascii_lowercase();
        if !hint.is_empty() && lower.contains(&hint) {
            return Some(name);
        }
        if fallback.is_none() {
            fallback = Some(name);
        }
    }
    fallback
}

fn find_new_loader_version(
    game_dir: &Path,
    game_version: &str,
    version_hint: &str,
    markers: &[&str],
    before: &HashSet<String>,
) -> Option<String> {
    let versions_dir = game_dir.join("versions");
    let entries = fs::read_dir(&versions_dir).ok()?;
    let hint = version_hint.to_ascii_lowercase();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(name) = dir.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()) else {
            continue;
        };
        if before.contains(&name) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(dir.join(format!("{name}.json"))) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let inherits = value.get("inheritsFrom").and_then(|v| v.as_str()).unwrap_or("");
        if inherits != game_version {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if !markers.iter().any(|m| lower.contains(&m.to_ascii_lowercase())) {
            continue;
        }
        if hint.is_empty() || lower.contains(&hint) {
            return Some(name);
        }
    }
    None
}

/// Installs NeoForge via its official installer jar in headless client mode.
/// Handles both modern (`net.neoforged:neoforge`) and legacy 1.20.1
/// (`net.neoforged:forge`) artifacts. Returns the created version id.
pub async fn install_neoforge<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    java_path: &str,
    game_version: &str,
    neoforge_version: &str,
    on_progress: &F,
) -> Result<String, String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    let mc = game_version.trim();
    let ver = neoforge_version.trim();
    if ver.is_empty() {
        return Err("Не выбрана версия NeoForge.".to_string());
    }
    let modern = ver.starts_with(&neoforge_prefix(mc));
    let (installer_url, file_stem) = if modern {
        (
            format!("{NEOFORGE_MAVEN_BASE}neoforge/{ver}/neoforge-{ver}-installer.jar"),
            format!("neoforge-{ver}"),
        )
    } else {
        let full = format!("{mc}-{ver}");
        (
            format!("{NEOFORGE_MAVEN_BASE}forge/{full}/forge-{full}-installer.jar"),
            format!("forge-{full}"),
        )
    };
    let jar_path = game_dir.join(format!("{file_stem}-installer.jar"));
    emit(
        on_progress,
        "loader",
        &format!("Скачивание установщика NeoForge {ver} для {mc}…"),
    );
    let _ = fs::remove_file(&jar_path);
    ensure_file(client, &installer_url, &jar_path, None, None, false)
        .await
        .map_err(|e| format!("Не удалось скачать установщик NeoForge: {e}"))?;

    let before = version_ids(game_dir);
    let result: Result<String, String> = async {
        fs::create_dir_all(game_dir)
            .map_err(|e| format!("Не удалось создать папку {}: {e}", game_dir.display()))?;
        let launcher_profiles = game_dir.join("launcher_profiles.json");
        if !launcher_profiles.is_file() {
            fs::write(&launcher_profiles, "{\"profiles\":{}}")
                .map_err(|e| format!("Не удалось создать launcher_profiles.json: {e}"))?;
        }
        emit(
            on_progress,
            "loader",
            "Запуск установщика NeoForge (может занять несколько минут)…",
        );
        let mut cmd = Command::new(java_path);
        cmd.arg("-jar")
            .arg(&jar_path)
            .arg("--installClient")
            .arg(game_dir)
            .current_dir(game_dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Не удалось запустить установщик NeoForge: {e}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let combined = format!("{}\n{}", stdout.trim(), stderr.trim());
        if !output.status.success() {
            return Err(format!(
                "Установщик NeoForge завершился с ошибкой ({}): {}",
                output.status,
                tail(combined.trim(), 900)
            ));
        }
        let version_id = find_new_loader_version(
            game_dir,
            mc,
            ver,
            &["neoforge", "forge"],
            &before,
        )
        .or_else(|| find_version_with_inherits(game_dir, mc, ver, &["neoforge", "forge"]))
        .ok_or_else(|| {
            format!(
                "Установщик NeoForge завершился, но версия для {mc} / {ver} не найдена в папке versions. Лог установщика: {}",
                tail(combined.trim(), 700)
            )
        })?;
        emit(
            on_progress,
            "loader",
            &format!("NeoForge {ver} для {mc} установлен"),
        );
        Ok(version_id)
    }
    .await;

    let _ = fs::remove_file(&jar_path);
    result
}

// ---------------------------------------------------------------------------
// OptiFine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct OptiFineBuild {
    pub version: String,
    pub kind: String,
    pub patch: String,
}

/// Parses the BMCLAPI OptiFine list (`/optifine/<mc>`), skipping preview and
/// Forge-only builds. Newest editions/patches come first, Ultra (HD_U) first.
/// Sort key for OptiFine patches: leading letters first (`I` < `J`), then the
/// trailing build number (`J2` < `J10`).
fn optifine_patch_key(patch: &str) -> (String, u64, String) {
    let mut letters = String::new();
    let mut rest = "";
    for (idx, ch) in patch.char_indices() {
        if ch.is_ascii_alphabetic() {
            letters.push(ch.to_ascii_uppercase());
        } else {
            rest = &patch[idx..];
            break;
        }
    }
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let number = digits.parse::<u64>().unwrap_or(0);
    (letters, number, patch.to_string())
}

pub fn parse_optifine_builds(json: &str, game_version: &str) -> Vec<OptiFineBuild> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mc = game_version.trim();
    let mut out: Vec<OptiFineBuild> = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        let Some(filename) = item.get("filename").and_then(|v| v.as_str()) else {
            continue;
        };
        if !filename.starts_with("OptiFine_") {
            continue;
        }
        if filename.to_ascii_lowercase().contains("preview") {
            continue;
        }
        let kind = item
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let patch = item
            .get("patch")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if kind.is_empty() || patch.is_empty() {
            continue;
        }
        let mcversion = item.get("mcversion").and_then(|v| v.as_str()).unwrap_or("");
        if !mcversion.is_empty() && mcversion != mc {
            continue;
        }
        let version = format!("{kind}/{patch}");
        if !seen.insert(version.clone()) {
            continue;
        }
        out.push(OptiFineBuild {
            version,
            kind,
            patch,
        });
    }
    let kind_rank = |kind: &str| -> u8 {
        match kind {
            "HD_U" => 3,
            "HD_S" => 2,
            "HD_L" => 1,
            _ => 0,
        }
    };
    out.sort_by(|a, b| {
        kind_rank(&b.kind)
            .cmp(&kind_rank(&a.kind))
            .then_with(|| optifine_patch_key(&b.patch).cmp(&optifine_patch_key(&a.patch)))
    });
    out
}

pub async fn list_optifine_versions(
    client: &reqwest::Client,
    game_version: &str,
) -> Result<Vec<LoaderVersion>, String> {
    let mc = game_version.trim();
    let url = format!("{OPTIFINE_LIST_BASE}/{mc}");
    let bytes = fetch_bytes(client, &url).await.map_err(|e| {
        format!("Не удалось получить список версий OptiFine для {mc}: {e}")
    })?;
    let json = String::from_utf8_lossy(&bytes);
    let builds = parse_optifine_builds(&json, mc);
    let recommended_index = builds
        .iter()
        .position(|b| is_stable_loader_version(&b.version))
        .or_else(|| if builds.is_empty() { None } else { Some(0) });
    Ok(builds
        .into_iter()
        .enumerate()
        .map(|(i, b)| LoaderVersion {
            stable: is_stable_loader_version(&b.version),
            recommended: Some(i) == recommended_index,
            version: b.version,
        })
        .collect())
}

/// Splits `"HD_U/J1"` into `("HD_U", "J1")` and validates the parts.
pub fn parse_optifine_version(spec: &str) -> Result<(String, String), String> {
    let clean = spec.trim();
    let Some((kind, patch)) = clean.split_once('/') else {
        return Err("Неверный формат версии OptiFine (ожидается тип/патч, например HD_U/J1).".to_string());
    };
    let kind = kind.trim();
    let patch = patch.trim();
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    if !valid(kind) || !valid(patch) {
        return Err("Неверный формат версии OptiFine.".to_string());
    }
    Ok((kind.to_string(), patch.to_string()))
}

fn merge_copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", dst.display()))?;
    let entries = fs::read_dir(src)
        .map_err(|e| format!("Не удалось прочитать папку {}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Ошибка чтения папки {}: {e}", src.display()))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|e| format!("Не удалось определить тип {}: {e}", from.display()))?;
        if file_type.is_dir() {
            merge_copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| {
                format!(
                    "Не удалось скопировать {} в {}: {e}",
                    from.display(),
                    to.display()
                )
            })?;
        }
    }
    Ok(())
}

async fn prepare_optifine_base(
    client: &reqwest::Client,
    mc_root: &Path,
    game_version: &str,
    on_progress: &impl Fn(ProgressPayload),
) -> Result<(), String> {
    emit(
        on_progress,
        "loader",
        &format!("Подготовка базовой версии {game_version} для установщика OptiFine…"),
    );
    let manifest = installer::fetch_manifest_cached(client, mc_root, false).await?;
    let info = manifest
        .versions
        .iter()
        .find(|v| v.id == game_version)
        .ok_or_else(|| format!("Версия Minecraft {game_version} не найдена в списке Mojang."))?;
    let json_path = installer::version_json_path(mc_root, game_version);
    ensure_file(
        client,
        &info.url,
        &json_path,
        info.sha1.as_deref(),
        None,
        true,
    )
    .await
    .map_err(|e| format!("Не удалось скачать {game_version}.json: {e}"))?;
    let raw = fs::read_to_string(&json_path)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", json_path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Ошибка разбора версии {game_version}: {e}"))?;
    let client_dl = value
        .get("downloads")
        .and_then(|d| d.get("client"))
        .ok_or_else(|| format!("В версии {game_version} нет данных client.jar."))?;
    let url = client_dl
        .get("url")
        .and_then(|u| u.as_str())
        .ok_or_else(|| "В version.json нет downloads.client.url".to_string())?;
    let sha1 = client_dl.get("sha1").and_then(|s| s.as_str());
    let size = client_dl.get("size").and_then(|s| s.as_u64());
    let jar_path = installer::version_dir(mc_root, game_version).join(format!("{game_version}.jar"));
    ensure_file(client, url, &jar_path, sha1, size, true)
        .await
        .map_err(|e| format!("Не удалось скачать client.jar для {game_version}: {e}"))?;
    Ok(())
}

/// Installs OptiFine headlessly: the official installer is run against a
/// temporary `%APPDATA%\\.minecraft` containing the base vanilla files, then the
/// generated version folder and `libraries/optifine` are copied into the real
/// game folder. Returns the created version id.
pub async fn install_optifine<F>(
    client: &reqwest::Client,
    game_dir: &Path,
    java_path: &str,
    game_version: &str,
    optifine_spec: &str,
    on_progress: &F,
) -> Result<String, String>
where
    F: Fn(ProgressPayload) + Send + Sync + 'static,
{
    let mc = game_version.trim();
    let (kind, patch) = parse_optifine_version(optifine_spec)?;
    let temp_root: PathBuf = std::env::temp_dir().join(format!(
        "vibauncher-optifine-{}-{}",
        std::process::id(),
        crate::auth::now_ms()
    ));
    let temp_mc = temp_root.join(".minecraft");
    let installer_jar = temp_root.join("optifine-installer.jar");

    let inner: Result<String, String> = async {
        fs::create_dir_all(&temp_mc)
            .map_err(|e| format!("Не удалось создать временную папку: {e}"))?;
        let url = format!("{OPTIFINE_LIST_BASE}/{mc}/{kind}/{patch}");
        emit(
            on_progress,
            "loader",
            &format!("Скачивание установщика OptiFine {kind} {patch} для {mc}…"),
        );
        let _ = fs::remove_file(&installer_jar);
        ensure_file(client, &url, &installer_jar, None, None, false)
            .await
            .map_err(|e| format!("Не удалось скачать установщик OptiFine: {e}"))?;

        prepare_optifine_base(client, &temp_mc, mc, on_progress).await?;

        let launcher_profiles = temp_mc.join("launcher_profiles.json");
        fs::write(&launcher_profiles, "{\"profiles\":{}}")
            .map_err(|e| format!("Не удалось создать launcher_profiles.json: {e}"))?;

        emit(
            on_progress,
            "loader",
            "Запуск установщика OptiFine (может занять несколько минут)…",
        );
        let mut cmd = Command::new(java_path);
        cmd.arg("-Djava.awt.headless=true")
            .arg("-cp")
            .arg(&installer_jar)
            .arg("optifine.Installer")
            .env("APPDATA", &temp_root)
            .current_dir(&temp_root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .await
            .map_err(|e| format!("Не удалось запустить установщик OptiFine: {e}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let combined = format!("{}\n{}", stdout.trim(), stderr.trim());
        if !output.status.success() {
            return Err(format!(
                "Установщик OptiFine завершился с ошибкой ({}): {}",
                output.status,
                tail(combined.trim(), 900)
            ));
        }

        // Find the generated version folder (anything besides the base MC folder).
        let versions_dir = temp_mc.join("versions");
        let mut generated: Option<(String, PathBuf)> = None;
        if let Ok(entries) = fs::read_dir(&versions_dir) {
            let mut names: Vec<String> = entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
                .collect();
            names.sort();
            for name in names {
                let dir = versions_dir.join(&name);
                let json = dir.join(format!("{name}.json"));
                if !json.is_file() {
                    continue;
                }
                if name == mc {
                    continue;
                }
                let raw = fs::read_to_string(&json).unwrap_or_default();
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
                    continue;
                };
                let inherits = value.get("inheritsFrom").and_then(|v| v.as_str()).unwrap_or("");
                if inherits == mc {
                    generated = Some((name, dir));
                    break;
                }
            }
        }
        let Some((version_id, generated_dir)) = generated else {
            return Err(format!(
                "Установщик OptiFine завершился, но новая версия не найдена. Лог установщика: {}",
                tail(combined.trim(), 700)
            ));
        };

        // Copy the generated version folder into the real game folder.
        let dst_version_dir = game_dir.join("versions").join(&version_id);
        if dst_version_dir.exists() {
            let _ = fs::remove_dir_all(&dst_version_dir);
        }
        merge_copy_dir(&generated_dir, &dst_version_dir)?;

        // Copy libraries (OptiFine + launchwrapper-of) into the real game folder.
        let temp_libs = temp_mc.join("libraries");
        if temp_libs.is_dir() {
            merge_copy_dir(&temp_libs, &game_dir.join("libraries"))?;
        }

        emit(
            on_progress,
            "loader",
            &format!("OptiFine {kind} {patch} для {mc} установлен"),
        );
        Ok(version_id)
    }
    .await;

    let _ = fs::remove_dir_all(&temp_root);
    inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quilt_loaders_are_parsed_sorted_and_marked() {
        let body = r#"[
            {"loader":{"version":"0.20.0-beta.9"}},
            {"loader":{"version":"0.20.0-beta.1"}},
            {"loader":{"version":"0.24.0"}},
            {"loader":{"version":"0.20.0-beta.9"}},
            {"loader":{"version":"0.23.1"}}
        ]"#;
        let list = parse_quilt_loaders(body.as_bytes()).unwrap();
        let versions: Vec<&str> = list.iter().map(|l| l.version.as_str()).collect();
        assert_eq!(versions, vec!["0.24.0", "0.23.1", "0.20.0-beta.9", "0.20.0-beta.1"]);
        assert!(list[0].stable);
        assert!(list[0].recommended);
        assert!(!list[2].stable);
        assert!(!list[2].recommended);
        assert!(parse_quilt_loaders(b"not json").is_err());
    }

    #[test]
    fn neoforge_metadata_supports_modern_and_legacy_schemes() {
        assert_eq!(neoforge_prefix("1.21.1"), "21.1.");
        assert_eq!(neoforge_prefix("26.3"), "26.3.");
        let modern = r#"<metadata><versioning><versions>
            <version>21.1.258</version>
            <version>21.11.48</version>
            <version>21.1.268</version>
            <version>21.1.259-beta</version>
            <version>26.3.0.119</version>
        </versions></versioning></metadata>"#;
        assert_eq!(
            parse_neoforge_metadata(modern, "1.21.1", false),
            vec!["21.1.268", "21.1.259-beta", "21.1.258"]
        );
        assert_eq!(
            parse_neoforge_metadata(modern, "26.3", false),
            vec!["26.3.0.119"]
        );
        assert!(parse_neoforge_metadata(modern, "1.20.1", false).is_empty());

        let legacy = r#"<metadata><versioning><versions>
            <version>1.20.1-47.1.99</version>
            <version>1.20.1-47.1.106</version>
            <version>1.19.4-45.1.0</version>
        </versions></versioning></metadata>"#;
        assert_eq!(
            parse_neoforge_metadata(legacy, "1.20.1", true),
            vec!["47.1.106", "47.1.99"]
        );
        let listed = loader_versions_from_strings(vec!["21.1.268".into(), "21.1.269-beta".into()]);
        assert!(listed[0].recommended);
        assert!(listed[0].stable);
        assert!(!listed[1].stable);
    }

    #[test]
    fn optifine_builds_filter_preview_and_forge_and_sort() {
        let json = r#"[
            {"type":"HD_U","patch":"I6","filename":"OptiFine_1.21.1_HD_U_I6.jar","mcversion":"1.21.1","forge":"Forge N/A"},
            {"type":"HD_U","patch":"J1","filename":"OptiFine_1.21.1_HD_U_J1.jar","mcversion":"1.21.1","forge":"Forge #58"},
            {"type":"HD_U","patch":"J2","filename":"preview_OptiFine_1.21.1_HD_U_J2.jar","mcversion":"1.21.1","forge":""},
            {"type":"HD_U","patch":"J3","filename":"OptiFine_1.21.1_HD_U_J3.jar","mcversion":"1.21.1","forge":"NeoForge #119"},
            {"type":"HD_S","patch":"K9","filename":"OptiFine_1.21.1_HD_S_K9.jar","mcversion":"1.21.1","forge":""},
            {"type":"HD_U","patch":"A1","filename":"OptiFine_1.20.1_HD_U_A1.jar","mcversion":"1.20.1","forge":""}
        ]"#;
        let builds = parse_optifine_builds(json, "1.21.1");
        let versions: Vec<&str> = builds.iter().map(|b| b.version.as_str()).collect();
        assert_eq!(versions, vec!["HD_U/J3", "HD_U/J1", "HD_U/I6", "HD_S/K9"]);
        assert_eq!(parse_optifine_version(" HD_U/J1 ").unwrap(), ("HD_U".to_string(), "J1".to_string()));
        assert!(parse_optifine_version("J1").is_err());
        assert!(parse_optifine_version("HD_U/..").is_err());
    }

    #[test]
    fn forge_maven_metadata_filters_and_sorts_versions() {
        let xml = r#"<metadata><versioning><versions>
            <version>26.3-66.1.0</version>
            <version>26.3-66.1.13</version>
            <version>26.2-65.0.1</version>
            <version>26.3-66.1.13</version>
            <version>26.3-66.1.2</version>
            <version>26.3-66.1.10</version>
        </versions></versioning></metadata>"#;
        assert_eq!(
            parse_forge_maven_versions(xml, "26.3"),
            vec!["66.1.13", "66.1.10", "66.1.2", "66.1.0"]
        );
        assert!(parse_forge_maven_versions(xml, "1.20.1").is_empty());
        assert!(parse_forge_maven_versions("<broken>", "26.3").is_empty());
    }
}
