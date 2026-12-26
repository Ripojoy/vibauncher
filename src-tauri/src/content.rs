use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use zip::ZipArchive;

use crate::installer;
use crate::java;
use crate::mods;
use crate::profiles::{self, Profile};

pub const MODRINTH_BASE: &str = "https://api.modrinth.com/v2";
pub const MINECRAFT_GAME_ID: u32 = 432;

const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 50_000;
const MAX_ZIP_ENTRY_UNCOMPRESSED: u64 = 512 * 1024 * 1024;
const MAX_ZIP_TOTAL_UNCOMPRESSED: u64 = 8 * 1024 * 1024 * 1024;
const MAX_ZIP_COMPRESSION_RATIO: u64 = 200;
const MAX_ZIP_JSON_BYTES: u64 = 32 * 1024 * 1024;

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentSearchQuery {
    pub kind: String,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    #[serde(default)]
    pub loader: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentProject {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub project_type: String,
    pub categories: Vec<String>,
    pub url: Option<String>,
    pub downloadable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentSearchResult {
    pub kind: String,
    pub projects: Vec<ContentProject>,
    pub total: u64,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentVersion {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub file_name: String,
    pub release_type: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub downloads: u64,
    pub date: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentProgressPayload {
    pub label: String,
    pub current: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentInstallResult {
    pub message: String,
    pub file_name: Option<String>,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledItem {
    pub name: String,
    pub size: Option<u64>,
    #[serde(skip_serializing)]
    pub sha1: Option<String>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub slug: Option<String>,
    pub title: Option<String>,
    pub icon_url: Option<String>,
    pub categories: Vec<String>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub project_type: Option<String>,
    pub url: Option<String>,
    pub from_modrinth: bool,
    /// True for a disabled mod on disk (`<name>.jar.disabled`).
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentUpdate {
    pub kind: String,
    pub name: String,
    pub title: String,
    pub project_id: String,
    pub current_version_id: Option<String>,
    pub latest_version_id: String,
    pub latest_version_number: String,
    pub latest_name: String,
    pub release_type: String,
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledContent {
    pub instance_dir: String,
    pub mods: Vec<InstalledItem>,
    pub resource_packs: Vec<InstalledItem>,
    pub shaders: Vec<InstalledItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedFile {
    pub file_name: String,
    pub added: bool,
    pub skipped: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentCategory {
    pub name: String,
    pub project_type: String,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mod,
    ResourcePack,
    Shader,
    Modpack,
}

impl Kind {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mod" | "mods" => Ok(Kind::Mod),
            "resourcepack" | "resourcepacks" | "resource_pack" => Ok(Kind::ResourcePack),
            "shader" | "shaders" | "shaderpack" | "shaderpacks" => Ok(Kind::Shader),
            "modpack" | "modpacks" => Ok(Kind::Modpack),
            other => Err(format!("Неизвестный тип контента: {other}")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Kind::Mod => "mod",
            Kind::ResourcePack => "resourcepack",
            Kind::Shader => "shader",
            Kind::Modpack => "modpack",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            Kind::Mod => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
            Kind::Modpack => "",
        }
    }

    fn modrinth_type(self) -> Option<&'static str> {
        match self {
            Kind::Mod => Some("mod"),
            Kind::ResourcePack => Some("resourcepack"),
            Kind::Shader => Some("shader"),
            Kind::Modpack => Some("modpack"),
        }
    }

    /// Only mods and modpacks are tied to a mod loader.
    fn uses_loader(self) -> bool {
        matches!(self, Kind::Mod | Kind::Modpack)
    }
}

fn progress(
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
    label: impl Into<String>,
    current: i64,
    total: i64,
) {
    on_progress(ContentProgressPayload {
        label: label.into(),
        current,
        total,
    });
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// HTTP helpers
// ---------------------------------------------------------------------------

fn response_snippet(text: &str) -> String {
    let mut snippet = text.trim().replace('\n', " ");
    if snippet.chars().count() > 240 {
        snippet = snippet.chars().take(240).collect::<String>() + "…";
    }
    snippet
}

async fn get_json_query(
    client: &reqwest::Client,
    url: &str,
    params: &[(&str, String)],
    api_key: Option<&str>,
) -> Result<serde_json::Value, String> {
    const ATTEMPTS: usize = 4;
    let mut last_err = String::new();
    for attempt in 1..=ATTEMPTS {
        let mut req = client.get(url).header("Accept", "application/json");
        if !params.is_empty() {
            req = req.query(params);
        }
        if let Some(key) = api_key {
            req = req.header("x-api-key", key);
        }

        let outcome = tokio::time::timeout(Duration::from_secs(30), async {
            let resp = req
                .send()
                .await
                .map_err(|e| format!("Сетевая ошибка при обращении к {url}: {e}"))?;
            let status = resp.status();
            let text = resp
                .text()
                .await
                .map_err(|e| format!("Ошибка чтения ответа {url}: {e}"))?;
            Ok::<(reqwest::StatusCode, String), String>((status, text))
        })
        .await;

        match outcome {
            Err(_) => {
                last_err = format!("Превышено время ожидания ответа от {url}");
            }
            Ok(Err(err)) => {
                last_err = err;
            }
            Ok(Ok((status, text))) => {
                if status.is_success() {
                    return serde_json::from_str(&text)
                        .map_err(|e| format!("Некорректный JSON-ответ сервера: {e}"));
                }
                let retryable = status.is_server_error() || status.as_u16() == 429;
                let message = format!("Сервер вернул HTTP {status}: {}", response_snippet(&text));
                if !retryable {
                    return Err(message);
                }
                last_err = message;
            }
        }

        if attempt < ATTEMPTS {
            tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
        }
    }
    Err(format!("{last_err} (попыток: {ATTEMPTS})"))
}

fn valid_modrinth_id(id: &str) -> Result<String, String> {
    let id = id.trim();
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Некорректный идентификатор проекта Modrinth.".to_string());
    }
    Ok(id.to_string())
}

fn loader_filter(loader: Option<&str>) -> Option<&'static str> {
    match loader.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("fabric") => Some("fabric"),
        Some("forge") => Some("forge"),
        Some("quilt") => Some("quilt"),
        Some("neoforge") => Some("neoforge"),
        _ => None,
    }
}

fn category_filter(category: Option<&str>) -> Option<String> {
    let value = category?.trim().to_ascii_lowercase();
    if value.is_empty()
        || value.len() > 64
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(value)
}

// ---------------------------------------------------------------------------
// Modrinth
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct MrSearchResponse {
    #[serde(default)]
    hits: Vec<MrHit>,
    #[serde(default)]
    total_hits: u64,
}

#[derive(Debug, Deserialize)]
struct MrHit {
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    project_type: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    display_categories: Vec<String>,
    #[serde(default)]
    categories: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct MrVersion {
    #[serde(default)]
    id: String,
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version_number: String,
    #[serde(default)]
    version_type: String,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    date_published: Option<String>,
    #[serde(default)]
    files: Vec<MrFile>,
}

#[derive(Debug, Clone, Deserialize)]
struct MrFile {
    #[serde(default)]
    url: String,
    #[serde(default)]
    filename: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    hashes: MrHashes,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct MrHashes {
    #[serde(default)]
    sha1: Option<String>,
}

impl MrVersion {
    fn main_file(&self) -> Option<&MrFile> {
        self.files
            .iter()
            .find(|f| f.primary && !f.url.is_empty())
            .or_else(|| self.files.iter().find(|f| !f.url.is_empty()))
    }
}

async fn modrinth_search(
    client: &reqwest::Client,
    kind: Kind,
    query: &str,
    game_version: Option<&str>,
    loader: Option<&str>,
    category: Option<&str>,
    offset: u32,
    limit: u32,
) -> Result<ContentSearchResult, String> {
    let project_type = match kind.modrinth_type() {
        Some(t) => t,
        None => return Err("Тип контента не поддерживается для поиска Modrinth.".to_string()),
    };

    let mut facets: Vec<Vec<String>> = vec![vec![format!("project_type:{project_type}")]];
    if let Some(gv) = non_empty(game_version) {
        facets.push(vec![format!("versions:{gv}")]);
    }
    if kind.uses_loader() {
        if let Some(loader) = loader_filter(loader) {
            facets.push(vec![format!("categories:{loader}")]);
        }
    }
    if let Some(cat) = category_filter(category) {
        facets.push(vec![format!("categories:{cat}")]);
    }
    let facets_json = serde_json::to_string(&facets)
        .map_err(|e| format!("Не удалось сформировать фильтр поиска: {e}"))?;

    let params = vec![
        ("query", query.to_string()),
        ("facets", facets_json),
        ("index", "relevance".to_string()),
        ("offset", offset.to_string()),
        ("limit", limit.to_string()),
    ];
    let value = get_json_query(
        client,
        &format!("{MODRINTH_BASE}/search"),
        &params,
        None,
    )
    .await?;
    let parsed: MrSearchResponse = serde_json::from_value(value)
        .map_err(|e| format!("Ошибка разбора результатов Modrinth: {e}"))?;

    let projects = parsed
        .hits
        .into_iter()
        .map(|h| {
            let slug = if h.slug.is_empty() {
                h.project_id.clone()
            } else {
                h.slug.clone()
            };
            let categories = if h.display_categories.is_empty() {
                h.categories
            } else {
                h.display_categories
            };
            let pt = if h.project_type.is_empty() {
                project_type.to_string()
            } else {
                h.project_type
            };
            ContentProject {
                id: h.project_id,
                url: Some(format!("https://modrinth.com/{pt}/{slug}")),
                slug,
                title: if h.title.is_empty() {
                    "Без названия".to_string()
                } else {
                    h.title
                },
                description: h.description,
                author: h.author,
                icon_url: h.icon_url.filter(|u| !u.is_empty()),
                downloads: h.downloads,
                project_type: pt,
                categories,
                downloadable: true,
            }
        })
        .collect();

    Ok(ContentSearchResult {
        kind: kind.as_str().to_string(),
        projects,
        total: parsed.total_hits,
        offset,
        limit,
    })
}

async fn modrinth_versions(
    client: &reqwest::Client,
    kind: Kind,
    project_id: &str,
    game_version: Option<&str>,
    loader: Option<&str>,
) -> Result<Vec<ContentVersion>, String> {
    let project_id = valid_modrinth_id(project_id)?;
    let mut params: Vec<(&str, String)> = vec![("limit", "100".to_string())];
    if let Some(gv) = non_empty(game_version) {
        let arr = serde_json::to_string(&vec![gv])
            .map_err(|e| format!("Не удалось сформировать фильтр версий: {e}"))?;
        params.push(("game_versions", arr));
    }
    if kind.uses_loader() {
        if let Some(loader) = loader_filter(loader) {
            let arr = serde_json::to_string(&vec![loader])
                .map_err(|e| format!("Не удалось сформировать фильтр загрузчика: {e}"))?;
            params.push(("loaders", arr));
        }
    }
    // Paginate through the full version list instead of stopping at the first 50.
    let mut all: Vec<MrVersion> = Vec::new();
    const PAGE: u32 = 100;
    for page in 0..10u32 {
        params.retain(|(k, _)| *k != "offset");
        params.push(("offset", (page * PAGE).to_string()));
        let value = get_json_query(
            client,
            &format!("{MODRINTH_BASE}/project/{project_id}/version"),
            &params,
            None,
        )
        .await?;
        let batch: Vec<MrVersion> = serde_json::from_value(value)
            .map_err(|e| format!("Ошибка разбора версий Modrinth: {e}"))?;
        let count = batch.len();
        all.extend(batch);
        if count < PAGE as usize {
            break;
        }
    }

    Ok(all
        .into_iter()
        .filter_map(|v| {
            let file = v.main_file()?.clone();
            Some(ContentVersion {
                id: v.id,
                project_id: if v.project_id.is_empty() {
                    project_id.clone()
                } else {
                    v.project_id
                },
                name: if v.name.is_empty() {
                    v.version_number.clone()
                } else {
                    v.name
                },
                version_number: v.version_number,
                file_name: file.filename,
                release_type: if v.version_type.is_empty() {
                    "release".to_string()
                } else {
                    v.version_type
                },
                game_versions: v.game_versions,
                loaders: v.loaders,
                downloads: v.downloads,
                date: v.date_published,
                size: file.size,
            })
        })
        .collect())
}

async fn modrinth_version(
    client: &reqwest::Client,
    version_id: &str,
) -> Result<MrVersion, String> {
    let version_id = valid_modrinth_id(version_id)?;
    let value = get_json_query(
        client,
        &format!("{MODRINTH_BASE}/version/{version_id}"),
        &[],
        None,
    )
    .await?;
    serde_json::from_value(value).map_err(|e| format!("Ошибка разбора версии Modrinth: {e}"))
}

// ---------------------------------------------------------------------------
// Search / versions entry points
// ---------------------------------------------------------------------------

pub async fn search_content(
    client: &reqwest::Client,
    query: ContentSearchQuery,
) -> Result<ContentSearchResult, String> {
    let kind = Kind::parse(&query.kind)?;
    let q = query.query.unwrap_or_default().trim().to_string();
    let game_version = non_empty(query.game_version.as_deref());
    let loader = non_empty(query.loader.as_deref());
    let category = non_empty(query.category.as_deref());
    let offset = query.offset.unwrap_or(0).min(10_000);
    let limit = query.limit.unwrap_or(20).clamp(1, 50);

    modrinth_search(
        client,
        kind,
        &q,
        game_version.as_deref(),
        loader.as_deref(),
        category.as_deref(),
        offset,
        limit,
    )
    .await
}

#[derive(Debug, Clone, Deserialize)]
struct MrCategory {
    #[serde(default)]
    name: String,
    #[serde(default)]
    project_type: String,
    #[serde(default)]
    icon: Option<String>,
}

/// Loads the Modrinth category ("theme") list for a content kind.
pub async fn list_content_categories(
    client: &reqwest::Client,
    kind: &str,
) -> Result<Vec<ContentCategory>, String> {
    let kind = Kind::parse(kind)?;
    let project_type = kind
        .modrinth_type()
        .ok_or_else(|| "Тип контента не поддерживается Modrinth.".to_string())?;
    let value = get_json_query(
        client,
        &format!("{MODRINTH_BASE}/tag/category"),
        &[],
        None,
    )
    .await?;
    let raw: Vec<MrCategory> = serde_json::from_value(value)
        .map_err(|e| format!("Ошибка разбора категорий Modrinth: {e}"))?;
    let mut seen = HashSet::new();
    let mut out: Vec<ContentCategory> = raw
        .into_iter()
        .filter(|c| c.project_type == project_type && !c.name.trim().is_empty())
        .filter_map(|c| {
            let name = c.name.trim().to_string();
            if !seen.insert(name.clone()) {
                return None;
            }
            Some(ContentCategory {
                name,
                project_type: c.project_type,
                icon: c.icon.filter(|i| !i.is_empty()),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

pub async fn list_content_versions(
    client: &reqwest::Client,
    kind: &str,
    project_id: &str,
    game_version: Option<&str>,
    loader: Option<&str>,
) -> Result<Vec<ContentVersion>, String> {
    let kind = Kind::parse(kind)?;
    modrinth_versions(client, kind, project_id, game_version, loader).await
}

// ---------------------------------------------------------------------------
// Filesystem helpers
// ---------------------------------------------------------------------------

fn sanitize_filename(input: &str, fallback: &str) -> String {
    let cleaned: String = input
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).trim();
    let result: String = if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.chars().take(120).collect()
    };
    let result = result.trim().trim_end_matches(['.', ' ']).trim().to_string();
    if result.is_empty() {
        fallback.to_string()
    } else {
        result
    }
}

fn file_name_from_url_or_path(raw: &str) -> Option<String> {
    let part = raw.rsplit(['/', '\\']).next()?.trim();
    if part.is_empty() {
        None
    } else {
        Some(part.to_string())
    }
}

fn safe_join(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let normalized = relative.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return Err(format!("Недопустимый абсолютный путь в архиве: {relative}"));
    }
    let mut out = root.to_path_buf();
    for component in rel.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return Err(format!("Недопустимый путь в архиве: {relative}")),
        }
    }
    Ok(out)
}

fn normalize_zip_name(name: &str) -> Option<String> {
    let cleaned = name.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in cleaned.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p => parts.push(p),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

async fn download_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_sha1: Option<&str>,
    expected_size: Option<u64>,
) -> Result<(), String> {
    installer::ensure_safe_public_url(url)?;
    let max_bytes = match expected_size {
        Some(size) if size > MAX_DOWNLOAD_BYTES => {
            return Err(format!(
                "Файл {url} слишком большой: {size} байт (лимит {MAX_DOWNLOAD_BYTES})."
            ));
        }
        Some(size) => size,
        None => MAX_DOWNLOAD_BYTES,
    };
    let parent = dest
        .parent()
        .ok_or_else(|| format!("Некорректный путь назначения: {}", dest.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?;
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download");
    let tmp = parent.join(format!("{file_name}.part"));
    let _ = fs::remove_file(&tmp);

    let result: Result<u64, String> = async {
        let mut resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Сетевая ошибка при скачивании {file_name}: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!(
                "Не удалось скачать {file_name}: сервер вернул HTTP {status}"
            ));
        }
        if let Some(len) = resp.content_length() {
            if len > max_bytes {
                return Err(format!(
                    "Файл {file_name} слишком большой: сервер сообщил {len} байт (лимит {max_bytes})."
                ));
            }
        }
        let mut file = File::create(&tmp)
            .map_err(|e| format!("Не удалось создать {}: {e}", tmp.display()))?;
        let mut hasher = Sha1::new();
        let mut total: u64 = 0;
        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    total = total.saturating_add(chunk.len() as u64);
                    if total > max_bytes {
                        return Err(format!(
                            "Файл {file_name} превысил допустимый размер ({max_bytes} байт)."
                        ));
                    }
                    file.write_all(&chunk)
                        .map_err(|e| format!("Не удалось записать {file_name}: {e}"))?;
                    hasher.update(&chunk);
                }
                Ok(None) => break,
                Err(e) => {
                    return Err(format!(
                        "Ошибка загрузки {file_name}: {e}"
                    ));
                }
            }
        }
        file.flush()
            .map_err(|e| format!("Не удалось записать {file_name}: {e}"))?;
        drop(file);

        if let Some(expected) = expected_sha1 {
            let actual = hex::encode(hasher.finalize());
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(format!(
                    "Контрольная сумма SHA1 файла {file_name} не совпала (ожидалось {expected}, получено {actual})."
                ));
            }
        }
        if let Some(size) = expected_size {
            if total != size {
                return Err(format!(
                    "Размер файла {file_name} не совпал: ожидалось {size} байт, получено {total}."
                ));
            }
        }
        Ok(total)
    }
    .await;

    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp, dest)
        .map_err(|e| format!("Не удалось сохранить {}: {e}", dest.display()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Installed content listing
// ---------------------------------------------------------------------------

fn sha1_of_installed_file(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hex::encode(hasher.finalize()))
}

fn read_installed_item(path: &Path) -> Option<InstalledItem> {
    let raw_name = path.file_name()?.to_str()?.to_string();
    // Disabled mods live on disk as `<name>.jar.disabled`; the launcher shows
    // them under their logical name with `disabled: true`.
    let (name, disabled) = match raw_name.strip_suffix(".disabled") {
        Some(base) if !base.is_empty() && base.to_ascii_lowercase().ends_with(".jar") => {
            (base.to_string(), true)
        }
        _ => (raw_name, false),
    };
    let meta = fs::metadata(path).ok()?;
    if meta.is_file() {
        if name.ends_with(".part") {
            return None;
        }
        Some(InstalledItem {
            name,
            size: Some(meta.len()),
            sha1: sha1_of_installed_file(path),
            project_id: None,
            version_id: None,
            slug: None,
            title: None,
            icon_url: None,
            categories: Vec::new(),
            game_versions: Vec::new(),
            loaders: Vec::new(),
            project_type: None,
            url: None,
            from_modrinth: false,
            disabled,
        })
    } else {
        Some(InstalledItem {
            name,
            size: None,
            sha1: None,
            project_id: None,
            version_id: None,
            slug: None,
            title: None,
            icon_url: None,
            categories: Vec::new(),
            game_versions: Vec::new(),
            loaders: Vec::new(),
            project_type: None,
            url: None,
            from_modrinth: false,
            disabled: false,
        })
    }
}

fn scan_files(dir: &Path, only_files: bool) -> Vec<InstalledItem> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<InstalledItem> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let meta = entry.metadata().ok()?;
            if only_files && !meta.is_file() {
                return None;
            }
            read_installed_item(&path)
        })
        .collect();
    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    items
}

pub fn scan_installed(instance_dir: &Path) -> InstalledContent {
    InstalledContent {
        instance_dir: instance_dir.to_string_lossy().into_owned(),
        mods: scan_files(&instance_dir.join("mods"), true),
        resource_packs: scan_files(&instance_dir.join("resourcepacks"), false),
        shaders: scan_files(&instance_dir.join("shaderpacks"), false),
    }
}

// ---------------------------------------------------------------------------
// Modrinth identification of already installed files (by SHA1)
// ---------------------------------------------------------------------------

const CACHE_FILE_NAME: &str = "content-cache.json";
/// Bump when the cached project shape changes so stale entries are refetched.
const CACHE_VERSION: u32 = 2;
const PROJECT_CACHE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const MISS_CACHE_TTL_MS: u64 = 12 * 60 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CachedProject {
    #[serde(default)]
    id: String,
    #[serde(default)]
    version_id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    project_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheEntry {
    #[serde(default)]
    checked_at_ms: u64,
    #[serde(default)]
    project: Option<CachedProject>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContentCache {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: HashMap<String, CacheEntry>,
}

#[derive(Debug, Default, Deserialize)]
struct MrProject {
    #[serde(default)]
    id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    project_type: String,
}

fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CACHE_FILE_NAME)
}

fn load_content_cache(data_dir: &Path) -> ContentCache {
    let parsed = fs::read_to_string(cache_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<ContentCache>(&raw).ok());
    match parsed {
        Some(cache) if cache.version == CACHE_VERSION => cache,
        _ => ContentCache {
            version: CACHE_VERSION,
            entries: HashMap::new(),
        },
    }
}

fn save_content_cache(data_dir: &Path, cache: &ContentCache) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку кэша: {e}"))?;
    let cache = ContentCache {
        version: CACHE_VERSION,
        entries: cache.entries.clone(),
    };
    let json = serde_json::to_string(&cache)
        .map_err(|e| format!("Ошибка сериализации кэша контента: {e}"))?;
    let tmp = cache_path(data_dir).with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось записать кэш: {e}"))?;
    fs::rename(&tmp, cache_path(data_dir)).map_err(|e| format!("Не удалось сохранить кэш: {e}"))
}

async fn post_json_body(
    client: &reqwest::Client,
    url: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let resp = client
        .post(url)
        .header("Accept", "application/json")
        .json(body)
        .send()
        .await
        .map_err(|e| format!("Сетевая ошибка при обращении к {url}: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let snippet: String = text.trim().chars().take(200).collect();
        return Err(format!("Сервер вернул HTTP {status}: {snippet}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("Некорректный JSON-ответ сервера: {e}"))
}

/// Looks up Modrinth projects for a batch of SHA1 file hashes.
async fn fetch_modrinth_meta(
    client: &reqwest::Client,
    hashes: &[String],
) -> Result<HashMap<String, CachedProject>, String> {
    let mut found: HashMap<String, CachedProject> = HashMap::new();
    for chunk in hashes.chunks(100) {
        let body = serde_json::json!({
            "hashes": chunk,
            "algorithm": "sha1",
        });
        let value = post_json_body(
            client,
            &format!("{MODRINTH_BASE}/version_files"),
            &body,
        )
        .await?;
        let versions: HashMap<String, MrVersion> = serde_json::from_value(value)
            .map_err(|e| format!("Ошибка разбора ответа Modrinth: {e}"))?;

        let mut project_ids: Vec<String> = versions
            .values()
            .map(|v| v.project_id.clone())
            .filter(|id| !id.is_empty())
            .collect();
        project_ids.sort();
        project_ids.dedup();
        if project_ids.is_empty() {
            continue;
        }
        let mut projects: HashMap<String, CachedProject> = HashMap::new();
        for ids_chunk in project_ids.chunks(100) {
            let ids_json = serde_json::to_string(ids_chunk)
                .map_err(|e| format!("Не удалось сформировать запрос проектов: {e}"))?;
            let value = get_json_query(
                client,
                &format!("{MODRINTH_BASE}/projects"),
                &[("ids", ids_json)],
                None,
            )
            .await?;
            let list: Vec<MrProject> = serde_json::from_value(value)
                .map_err(|e| format!("Ошибка разбора проектов Modrinth: {e}"))?;
            for p in list {
                if p.id.is_empty() {
                    continue;
                }
                projects.insert(
                    p.id.clone(),
                    CachedProject {
                        id: p.id,
                        version_id: String::new(),
                        slug: p.slug,
                        title: p.title,
                        icon_url: p.icon_url.filter(|u| !u.is_empty()),
                        categories: p.categories,
                        game_versions: Vec::new(),
                        loaders: Vec::new(),
                        project_type: p.project_type,
                    },
                );
            }
        }
        for (hash, version) in versions {
            if let Some(project) = projects.get(&version.project_id) {
                let mut meta = project.clone();
                meta.version_id = version.id.clone();
                meta.game_versions = version.game_versions.clone();
                meta.loaders = version.loaders.clone();
                found.insert(hash, meta);
            }
        }
    }
    Ok(found)
}

fn apply_project_meta(item: &mut InstalledItem, project: &CachedProject) {
    item.project_id = Some(project.id.clone());
    item.version_id = if project.version_id.is_empty() {
        None
    } else {
        Some(project.version_id.clone())
    };
    item.title = Some(project.title.clone());
    item.icon_url = project.icon_url.clone();
    item.categories = project.categories.clone();
    item.game_versions = project.game_versions.clone();
    item.loaders = project.loaders.clone();
    item.project_type = Some(project.project_type.clone());
    item.slug = Some(project.slug.clone());
    item.url = Some(format!(
        "https://modrinth.com/{}/{}",
        project.project_type,
        if project.slug.is_empty() {
            project.id.as_str()
        } else {
            project.slug.as_str()
        }
    ));
    item.from_modrinth = true;
}

/// Enriches scanned files with Modrinth project metadata looked up by SHA1.
/// Never fails: if the network or cache is unavailable, items stay «local».
pub async fn enrich_installed(
    client: &reqwest::Client,
    data_dir: &Path,
    mut content: InstalledContent,
) -> InstalledContent {
    let hashes: Vec<String> = content
        .mods
        .iter()
        .chain(content.resource_packs.iter())
        .chain(content.shaders.iter())
        .filter_map(|i| i.sha1.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if hashes.is_empty() {
        return content;
    }

    let mut cache = load_content_cache(data_dir);
    let now = now_ms() as u64;
    let stale: Vec<String> = hashes
        .iter()
        .filter(|hash| match cache.entries.get(*hash) {
            None => true,
            Some(entry) => {
                let ttl = if entry.project.is_some() {
                    PROJECT_CACHE_TTL_MS
                } else {
                    MISS_CACHE_TTL_MS
                };
                now.saturating_sub(entry.checked_at_ms) >= ttl
            }
        })
        .cloned()
        .collect();

    if !stale.is_empty() {
        if let Ok(found) = fetch_modrinth_meta(client, &stale).await {
            for hash in &stale {
                let entry = CacheEntry {
                    checked_at_ms: now,
                    project: found.get(hash).cloned(),
                };
                cache.entries.insert(hash.clone(), entry);
            }
            let _ = save_content_cache(data_dir, &cache);
        }
    }

    for item in content
        .mods
        .iter_mut()
        .chain(content.resource_packs.iter_mut())
        .chain(content.shaders.iter_mut())
    {
        if let Some(hash) = item.sha1.as_deref() {
            if let Some(project) = cache
                .entries
                .get(hash)
                .and_then(|entry| entry.project.as_ref())
            {
                apply_project_meta(item, project);
            }
        }
    }
    content
}

pub async fn scan_installed_enriched(
    client: &reqwest::Client,
    data_dir: &Path,
    instance_dir: &Path,
) -> InstalledContent {
    let content = scan_installed(instance_dir);
    enrich_installed(client, data_dir, content).await
}

/// Checks installed Modrinth-identified files for a newer compatible version
/// (same Minecraft version and, for mods, the profile's loader).
pub async fn check_content_updates(
    client: &reqwest::Client,
    data_dir: &Path,
    instance_dir: &Path,
    game_version: &str,
    loader: &str,
) -> Result<Vec<ContentUpdate>, String> {
    let game_version = game_version.trim();
    if game_version.is_empty() {
        return Err("У профиля не указана версия Minecraft.".to_string());
    }
    let content = scan_installed_enriched(client, data_dir, instance_dir).await;
    let sections: [(&str, &[InstalledItem]); 3] = [
        ("mod", &content.mods),
        ("resourcepack", &content.resource_packs),
        ("shader", &content.shaders),
    ];
    let mut cache: HashMap<(String, String), Vec<ContentVersion>> = HashMap::new();
    let mut updates = Vec::new();
    for (kind_str, items) in sections {
        let kind = Kind::parse(kind_str)?;
        let loader_arg = if kind == Kind::Mod {
            loader_filter(Some(loader))
        } else {
            None
        };
        for item in items {
            let Some(project_id) = item.project_id.as_deref() else {
                continue;
            };
            let key = (kind_str.to_string(), project_id.to_string());
            let versions = if let Some(cached) = cache.get(&key) {
                cached.clone()
            } else {
                let fetched = modrinth_versions(
                    client,
                    kind,
                    project_id,
                    Some(game_version),
                    loader_arg,
                )
                .await?;
                cache.insert(key, fetched.clone());
                fetched
            };
            let Some(latest) = versions.first() else {
                continue;
            };
            if item.version_id.as_deref() == Some(latest.id.as_str()) {
                continue;
            }
            updates.push(ContentUpdate {
                kind: kind_str.to_string(),
                name: item.name.clone(),
                title: item.title.clone().unwrap_or_else(|| item.name.clone()),
                project_id: project_id.to_string(),
                current_version_id: item.version_id.clone(),
                latest_version_id: latest.id.clone(),
                latest_version_number: latest.version_number.clone(),
                latest_name: latest.name.clone(),
                release_type: latest.release_type.clone(),
                date: latest.date.clone(),
            });
        }
    }
    Ok(updates)
}

// ---------------------------------------------------------------------------
// Importing files dragged into a build (drag & drop)
// ---------------------------------------------------------------------------

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Copies externally dragged files/folders into the instance content folder.
/// Mods must be `.jar` files; resource packs and shaders are `.zip` files or folders.
pub fn import_local_files(
    instance_dir: &Path,
    kind: &str,
    paths: &[String],
) -> Result<Vec<ImportedFile>, String> {
    let kind = Kind::parse(kind)?;
    if kind == Kind::Modpack {
        return Err("Модпаки устанавливаются через вкладку «Контент», а не перетаскиванием."
            .to_string());
    }
    let folder = instance_dir.join(kind.folder());
    let mut results = Vec::new();

    for raw in paths {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let source = PathBuf::from(raw);
        let source_name = source
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "file".to_string());
        let file_name = sanitize_filename(&source_name, "file");
        let mut finish = |added: bool, skipped: bool, message: Option<String>| {
            results.push(ImportedFile {
                file_name: file_name.clone(),
                added,
                skipped,
                message,
            });
        };

        let Ok(meta) = fs::metadata(&source) else {
            finish(false, false, Some("Файл или папка не найдены.".to_string()));
            continue;
        };
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_dir = meta.is_dir();
        let valid = match kind {
            Kind::Mod => meta.is_file() && ext == "jar",
            Kind::ResourcePack | Kind::Shader => (meta.is_file() && ext == "zip") || is_dir,
            Kind::Modpack => false,
        };
        if !valid {
            let expected = if kind == Kind::Mod {
                "Моды должны быть .jar-файлами."
            } else {
                "Ожидается .zip-файл или папка."
            };
            finish(false, false, Some(expected.to_string()));
            continue;
        }
        if fs::create_dir_all(&folder).is_err() {
            finish(false, false, Some("Не удалось создать папку сборки.".to_string()));
            continue;
        }
        let target = folder.join(&file_name);
        if target.exists() {
            finish(false, true, Some("Уже есть в этой сборке.".to_string()));
            continue;
        }
        let tmp = folder.join(format!("{file_name}.part"));
        let _ = fs::remove_file(&tmp);
        let _ = fs::remove_dir_all(&tmp);
        let copied = if meta.is_dir() {
            copy_dir_all(&source, &tmp).map_err(|e| e.to_string())
        } else {
            fs::copy(&source, &tmp).map(|_| ()).map_err(|e| e.to_string())
        };
        match copied.and_then(|_| fs::rename(&tmp, &target).map_err(|e| e.to_string())) {
            Ok(()) => finish(true, false, None),
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                let _ = fs::remove_dir_all(&tmp);
                finish(false, false, Some(format!("Не удалось скопировать: {err}")));
            }
        }
    }
    Ok(results)
}

fn simple_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || Path::new(name).components().count() != 1
    {
        return Err("Некорректное имя файла или папки.".to_string());
    }
    Ok(name)
}

pub fn remove_installed(instance_dir: &Path, kind: &str, name: &str) -> Result<(), String> {
    let kind = Kind::parse(kind)?;
    if kind == Kind::Modpack {
        return Err("Модпаки удаляются вместе с профилем, а не как отдельный файл.".to_string());
    }
    let name = simple_name(name)?;
    let dir = instance_dir.join(kind.folder());
    let mut target = dir.join(name);
    if kind == Kind::Mod && !target.exists() {
        // Disabled mods are stored with a `.disabled` suffix.
        let disabled = dir.join(format!("{name}.disabled"));
        if disabled.exists() {
            target = disabled;
        }
    }
    if !target.exists() {
        return Err(format!("«{name}» не найден(а) в папке {}.", kind.folder()));
    }
    let meta = fs::metadata(&target).map_err(|e| format!("Не удалось прочитать {}: {e}", target.display()))?;
    match (kind, meta.is_dir()) {
        (Kind::Mod, true) => {
            return Err(format!("«{name}» имеет неожиданный тип файла."));
        }
        (Kind::Mod, false) => {
            fs::remove_file(&target)
                .map_err(|e| format!("Не удалось удалить «{name}»: {e}"))?;
        }
        (_, true) => {
            fs::remove_dir_all(&target)
                .map_err(|e| format!("Не удалось удалить папку «{name}»: {e}"))?;
        }
        (_, false) => {
            fs::remove_file(&target)
                .map_err(|e| format!("Не удалось удалить «{name}»: {e}"))?;
        }
    }
    Ok(())
}

/// Enables/disables a mod by renaming `name.jar` ↔ `name.jar.disabled`.
pub fn toggle_installed(
    instance_dir: &Path,
    kind: &str,
    name: &str,
    enabled: bool,
) -> Result<(), String> {
    let kind = Kind::parse(kind)?;
    if kind != Kind::Mod {
        return Err("Включать и отключать можно только моды.".to_string());
    }
    let name = simple_name(name)?;
    if name.ends_with(".disabled") {
        return Err("Некорректное имя мода.".to_string());
    }
    let dir = instance_dir.join(kind.folder());
    let enabled_path = dir.join(name);
    let disabled_path = dir.join(format!("{name}.disabled"));
    if enabled {
        if enabled_path.exists() {
            return Err(format!("Мод «{name}» уже включён."));
        }
        if !disabled_path.is_file() {
            return Err(format!("Отключённый мод «{name}» не найден."));
        }
        fs::rename(&disabled_path, &enabled_path)
            .map_err(|e| format!("Не удалось включить мод «{name}»: {e}"))?;
    } else {
        if disabled_path.exists() {
            return Err(format!("Мод «{name}» уже отключён."));
        }
        if !enabled_path.is_file() {
            return Err(format!("Мод «{name}» не найден."));
        }
        fs::rename(&enabled_path, &disabled_path)
            .map_err(|e| format!("Не удалось отключить мод «{name}»: {e}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Overrides extraction
// ---------------------------------------------------------------------------

struct ZipBudget {
    used: u64,
}

impl ZipBudget {
    fn new() -> Self {
        Self { used: 0 }
    }

    fn remaining(&self) -> u64 {
        MAX_ZIP_TOTAL_UNCOMPRESSED.saturating_sub(self.used)
    }

    fn check_header(&self, label: &str, size: u64, compressed: u64) -> Result<(), String> {
        if size > MAX_ZIP_ENTRY_UNCOMPRESSED {
            return Err(format!(
                "Файл «{label}» в архиве слишком большой после распаковки ({size} байт)."
            ));
        }
        if size > self.remaining() {
            return Err(format!(
                "Архив превышает допустимый суммарный размер распаковки ({} байт).",
                MAX_ZIP_TOTAL_UNCOMPRESSED
            ));
        }
        if size > 1024 * 1024 {
            let ratio = if compressed == 0 {
                u64::MAX
            } else {
                size / compressed.max(1)
            };
            if ratio > MAX_ZIP_COMPRESSION_RATIO {
                return Err(format!(
                    "Файл «{label}» в архиве подозрительно сильно сжат (похоже на zip-бомбу)."
                ));
            }
        }
        Ok(())
    }

    fn consume(&mut self, bytes: u64) -> Result<(), String> {
        let next = self.used.checked_add(bytes).ok_or_else(|| {
            "Архив превышает допустимый суммарный размер распаковки.".to_string()
        })?;
        if next > MAX_ZIP_TOTAL_UNCOMPRESSED {
            return Err(format!(
                "Архив превышает допустимый суммарный размер распаковки ({} байт).",
                MAX_ZIP_TOTAL_UNCOMPRESSED
            ));
        }
        self.used = next;
        Ok(())
    }
}

fn copy_zip_entry_limited<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    limit: u64,
    label: &str,
) -> Result<u64, String> {
    let mut buf = [0u8; 64 * 1024];
    let mut written: u64 = 0;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Не удалось распаковать «{label}»: {e}"))?;
        if n == 0 {
            break;
        }
        written = written.saturating_add(n as u64);
        if written > limit {
            return Err(format!(
                "Файл «{label}» превысил допустимый размер при распаковке."
            ));
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("Не удалось записать «{label}»: {e}"))?;
    }
    Ok(written)
}

fn extract_overrides(
    archive: &mut ZipArchive<File>,
    prefix: &str,
    dest: &Path,
    stats: &mut (usize, usize),
    budget: &mut ZipBudget,
) -> Result<(), String> {
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "В архиве слишком много файлов ({} при лимите {MAX_ZIP_ENTRIES}).",
            archive.len()
        ));
    }
    let prefix = format!("{}/", prefix.trim_matches('/'));
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Ошибка чтения архива: {e}"))?;
        let Some(norm) = normalize_zip_name(entry.name()) else {
            continue;
        };
        let Some(rel) = norm.strip_prefix(&prefix) else {
            continue;
        };
        if rel.is_empty() || rel == "__MACOSX" || rel.starts_with("__MACOSX/") {
            continue;
        }
        let target = safe_join(dest, rel)?;
        if entry.is_dir() {
            fs::create_dir_all(&target)
                .map_err(|e| format!("Не удалось создать папку {}: {e}", target.display()))?;
            continue;
        }
        budget.check_header(rel, entry.size(), entry.compressed_size())?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?;
        }
        let mut out = File::create(&target)
            .map_err(|e| format!("Не удалось записать {}: {e}", target.display()))?;
        let limit = budget.remaining().min(MAX_ZIP_ENTRY_UNCOMPRESSED);
        let copied = match copy_zip_entry_limited(&mut entry, &mut out, limit, rel) {
            Ok(copied) => copied,
            Err(err) => {
                drop(out);
                let _ = fs::remove_file(&target);
                return Err(err);
            }
        };
        drop(out);
        if let Err(err) = budget.consume(copied) {
            let _ = fs::remove_file(&target);
            return Err(err);
        }
        stats.0 += 1;
        stats.1 = stats.1.saturating_add(copied as usize);
    }
    Ok(())
}

fn read_zip_text(archive: &mut ZipArchive<File>, name: &str) -> Option<String> {
    let entry = archive.by_name(name).ok()?;
    if entry.size() > MAX_ZIP_JSON_BYTES {
        return None;
    }
    let mut buf = Vec::new();
    entry
        .take(MAX_ZIP_JSON_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_ZIP_JSON_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

// ---------------------------------------------------------------------------
// Modpack formats
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackIndex {
    #[serde(default)]
    name: String,
    #[serde(default)]
    files: Vec<MrpackFile>,
    #[serde(default)]
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackFile {
    #[serde(default)]
    path: String,
    #[serde(default)]
    hashes: MrHashes,
    #[serde(default)]
    env: Option<MrpackEnv>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(default)]
    file_size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct MrpackEnv {
    #[serde(default)]
    client: Option<String>,
}

struct RemoteFile {
    url: String,
    filename: String,
    sha1: Option<String>,
    size: Option<u64>,
}

async fn resolve_remote_file(
    client: &reqwest::Client,
    version_id: &str,
) -> Result<RemoteFile, String> {
    let version = modrinth_version(client, version_id).await?;
    let file = version
        .main_file()
        .ok_or_else(|| "У выбранной версии Modrinth нет файлов для скачивания.".to_string())?;
    let filename = file_name_from_url_or_path(&file.filename)
        .or_else(|| file_name_from_url_or_path(&file.url))
        .unwrap_or_else(|| "download".to_string());
    Ok(RemoteFile {
        url: file.url.clone(),
        filename,
        sha1: file.hashes.sha1.clone(),
        size: file.size,
    })
}

fn pack_loader(raw: &str, game_version: &str) -> Result<(String, String, String), String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("vanilla") {
        return Ok((
            "vanilla".to_string(),
            String::new(),
            game_version.to_string(),
        ));
    }
    let lower = raw.to_ascii_lowercase();
    if let Some(version) = lower.strip_prefix("fabric-loader-") {
        let version = version.to_string();
        return Ok((
            "fabric".to_string(),
            version.clone(),
            format!("fabric-loader-{version}-{game_version}"),
        ));
    }
    if let Some(version) = raw.strip_prefix("forge-") {
        return Ok(("forge".to_string(), version.to_string(), String::new()));
    }
    if lower.starts_with("neoforge") {
        return Err(
            "Модпак требует NeoForge — этот загрузчик пока не поддерживается (доступны Fabric и Forge)."
                .to_string(),
        );
    }
    if lower.starts_with("quilt") {
        return Err(
            "Модпак требует Quilt — этот загрузчик пока не поддерживается (доступны Fabric и Forge)."
                .to_string(),
        );
    }
    Err(format!("Неизвестный загрузчик модпака: {raw}"))
}

#[derive(Debug)]
struct PackMeta {
    name: String,
    game_version: String,
    loader: String,
    loader_version: String,
    profile_name: Option<String>,
    max_memory_mb: Option<u32>,
}

fn mrpack_meta(index: &MrpackIndex, fallback_name: &str) -> Result<PackMeta, String> {
    let game_version = index
        .dependencies
        .get("minecraft")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "В modrinth.index.json не указана версия Minecraft.".to_string())?;
    let (loader, loader_version, _version_id) = if let Some(v) = index.dependencies.get("fabric-loader") {
        pack_loader(&format!("fabric-loader-{}", v.trim()), &game_version)?
    } else if let Some(v) = index.dependencies.get("forge") {
        pack_loader(&format!("forge-{}", v.trim()), &game_version)?
    } else if index.dependencies.contains_key("neoforge") {
        return Err("Модпак требует NeoForge — этот загрузчик пока не поддерживается (доступны Fabric и Forge).".to_string());
    } else if index.dependencies.contains_key("quilt-loader") {
        return Err("Модпак требует Quilt — этот загрузчик пока не поддерживается (доступны Fabric и Forge).".to_string());
    } else {
        ("vanilla".to_string(), String::new(), game_version.clone())
    };
    let name = if index.name.trim().is_empty() {
        fallback_name.trim().to_string()
    } else {
        index.name.trim().to_string()
    };
    Ok(PackMeta {
        name: if name.is_empty() {
            "Модпак".to_string()
        } else {
            name
        },
        game_version,
        loader,
        loader_version,
        profile_name: None,
        max_memory_mb: None,
    })
}


fn unique_profile_name(existing: &[Profile], wanted: &str) -> String {
    let base: String = wanted.trim().chars().take(48).collect();
    let base = if base.is_empty() {
        "Модпак".to_string()
    } else {
        base
    };
    let mut candidate = base.clone();
    let mut n = 2;
    while existing
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(&candidate))
    {
        candidate = format!("{base} ({n})");
        n += 1;
    }
    candidate
}

async fn install_modpack(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    version_id: &str,
    project_title: Option<&str>,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    install_modpack_with_overrides(
        client,
        game_dir,
        data_dir,
        version_id,
        project_title,
        None,
        None,
        on_progress,
    )
    .await
}

/// Installs a ready-made Modrinth modpack. Only the new profile's name and
/// memory allocation can be customized; the pack's files, options and configs
/// are kept exactly as the author shipped them.
pub async fn install_ready_modpack(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    version_id: &str,
    project_title: Option<&str>,
    profile_name: Option<&str>,
    max_memory_mb: Option<u32>,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    install_modpack_with_overrides(
        client,
        game_dir,
        data_dir,
        version_id,
        project_title,
        profile_name,
        max_memory_mb,
        on_progress,
    )
    .await
}

async fn install_modpack_with_overrides(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    version_id: &str,
    project_title: Option<&str>,
    profile_name: Option<&str>,
    max_memory_mb: Option<u32>,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    progress(on_progress, "Получение файла модпака…", 0, 1);
    let remote =
        resolve_remote_file(client, version_id).await?;
    let downloads_dir = game_dir.join("downloads").join("vibauncher");
    fs::create_dir_all(&downloads_dir)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", downloads_dir.display()))?;
    let archive_name = sanitize_filename(&remote.filename, "modpack.zip");
    let archive_path = downloads_dir.join(&archive_name);
    progress(
        on_progress,
        format!("Скачивание модпака {archive_name}…"),
        0,
        1,
    );
    download_file(
        client,
        &remote.url,
        &archive_path,
        remote.sha1.as_deref(),
        remote.size,
    )
    .await?;
    progress(on_progress, "Скачивание модпака завершено", 1, 1);

    let fallback_name = non_empty(project_title).unwrap_or_else(|| "Модпак".to_string());
    let file = File::open(&archive_path)
        .map_err(|e| format!("Не удалось открыть архив модпака: {e}"))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("Скачанный файл не является zip-архивом модпака: {e}"))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "В архиве модпака слишком много файлов ({} при лимите {MAX_ZIP_ENTRIES}).",
            archive.len()
        ));
    }

    let result: Result<ContentInstallResult, String> = if archive.by_name("modrinth.index.json").is_ok() {
        let raw = read_zip_text(&mut archive, "modrinth.index.json")
            .ok_or_else(|| "Не удалось прочитать modrinth.index.json.".to_string())?;
        let index: MrpackIndex = serde_json::from_str(&raw)
            .map_err(|e| format!("Ошибка разбора modrinth.index.json: {e}"))?;
        let mut meta = mrpack_meta(&index, &fallback_name)?;
        meta.profile_name = profile_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        meta.max_memory_mb = max_memory_mb;
        let MrpackIndex {
            files, ..
        } = index;
        install_mrpack_body(client, game_dir, data_dir, &mut archive, meta, files, on_progress).await
    } else {
        Err(
            "В архиве нет modrinth.index.json — это не модпак Modrinth."
                .to_string(),
        )
    };

    drop(archive);
    let _ = fs::remove_file(&archive_path);
    result
}

/// Creates a new profile + instance folder, installs the loader when needed,
/// and returns the reserved profile id, name and instance directory.
async fn prepare_pack_profile(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    meta: &PackMeta,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<(String, String, String, PathBuf, String, String, String), String> {
    let profiles_file = profiles::load_profiles(data_dir);
    let wanted_name = meta
        .profile_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(meta.name.as_str());
    let profile_name = unique_profile_name(&profiles_file.profiles, wanted_name);
    let id = format!("p{}", now_ms());
    let suffix: String = id.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    let instance_name = format!("{}-{}", profile_name, suffix);
    let temp_profile = Profile {
        id: id.clone(),
        name: profile_name.clone(),
        separate_dir: true,
        instance_name: instance_name.clone(),
        ..Profile::default()
    };
    let instance_dir = profiles::instance_dir(game_dir, &temp_profile);

    let mut loader = "vanilla".to_string();
    let mut loader_version = String::new();
    let mut version_id = meta.game_version.clone();

    match meta.loader.as_str() {
        "fabric" => {
            loader = "fabric".to_string();
            loader_version = meta.loader_version.clone();
            if loader_version.is_empty() {
                return Err("В модпаке не указана версия Fabric Loader.".to_string());
            }
            version_id = format!("fabric-loader-{loader_version}-{}", meta.game_version);
            progress(
                on_progress,
                format!("Подготовка Fabric {loader_version}…"),
                -1,
                -1,
            );
        }
        "forge" => {
            loader = "forge".to_string();
            loader_version = meta.loader_version.clone();
            if loader_version.is_empty() {
                return Err("В модпаке не указана версия Forge.".to_string());
            }
            let required = installer::required_java_major(client, game_dir, &meta.game_version)
                .await
                .ok()
                .flatten();
            let java_res = java::find_java(required);
            let Some(java_path) = java_res.path else {
                return Err(java_res
                    .hint
                    .unwrap_or_else(|| "Для установки Forge из модпака нужна Java.".to_string()));
            };
            progress(
                on_progress,
                format!("Установка Forge {loader_version} (может занять несколько минут)…"),
                -1,
                -1,
            );
            let noop = |_: crate::models::ProgressPayload| {};
            version_id = mods::install_forge(
                client,
                game_dir,
                &java_path,
                &meta.game_version,
                &loader_version,
                &noop,
            )
            .await?;
        }
        _ => {}
    }

    Ok((
        id,
        profile_name,
        instance_name,
        instance_dir,
        loader,
        loader_version,
        version_id,
    ))
}

fn finish_pack_profile(
    data_dir: &Path,
    id: &str,
    profile_name: &str,
    instance_name: &str,
    meta: &PackMeta,
    loader: &str,
    loader_version: &str,
    version_id: &str,
) -> Result<ContentInstallResult, String> {
    let profile = Profile {
        id: id.to_string(),
        name: profile_name.to_string(),
        loader: loader.to_string(),
        game_version: meta.game_version.clone(),
        version_id: version_id.to_string(),
        loader_version: loader_version.to_string(),
        separate_dir: true,
        instance_name: instance_name.to_string(),
        min_memory_mb: 1024,
        max_memory_mb: meta.max_memory_mb.unwrap_or(4096).clamp(512, 32768),
        ..Profile::default()
    };
    profiles::upsert_profile(data_dir, profile)?;
    profiles::set_active(data_dir, id)?;
    Ok(ContentInstallResult {
        message: format!("Модпак «{profile_name}» установлен — создан профиль."),
        file_name: None,
        profile_id: Some(id.to_string()),
        profile_name: Some(profile_name.to_string()),
    })
}

async fn install_mrpack_body(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    archive: &mut ZipArchive<File>,
    meta: PackMeta,
    files: Vec<MrpackFile>,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    let (id, profile_name, instance_name, instance_dir, loader, loader_version, version_id) =
        prepare_pack_profile(client, game_dir, data_dir, &meta, on_progress).await?;
    fs::create_dir_all(&instance_dir).map_err(|e| {
        format!(
            "Не удалось создать папку инстанса {}: {e}",
            instance_dir.display()
        )
    })?;

    let body: Result<(), String> = async {
        // 1. Overrides (applied first, files from the index win on conflicts).
        let mut stats = (0usize, 0usize);
        let mut zip_budget = ZipBudget::new();
        progress(on_progress, "Распаковка overrides…", -1, -1);
        extract_overrides(archive, "overrides", &instance_dir, &mut stats, &mut zip_budget)?;
        extract_overrides(
            archive,
            "client-overrides",
            &instance_dir,
            &mut stats,
            &mut zip_budget,
        )?;

        // 2. Files listed in modrinth.index.json.
        let client_files: Vec<&MrpackFile> = files
            .iter()
            .filter(|f| {
                f.env
                    .as_ref()
                    .and_then(|e| e.client.as_deref())
                    .map(|c| !c.eq_ignore_ascii_case("unsupported"))
                    .unwrap_or(true)
            })
            .collect();
        let total = client_files.len();
        for (i, file) in client_files.iter().enumerate() {
            if file.path.trim().is_empty() {
                continue;
            }
            let dest = safe_join(&instance_dir, &file.path)?;
            let label_name = dest
                .strip_prefix(&instance_dir)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| file.path.clone());
            progress(
                on_progress,
                format!("Установка файлов модпака ({}/{total}): {label_name}", i + 1),
                i as i64,
                total as i64,
            );
            let url = file
                .downloads
                .iter()
                .find(|u| !u.trim().is_empty())
                .ok_or_else(|| format!("Для файла {label_name} не указана ссылка для скачивания."))?;
            download_file(
                client,
                url,
                &dest,
                file.hashes.sha1.as_deref(),
                file.file_size,
            )
            .await?;
            progress(
                on_progress,
                format!("Установка файлов модпака ({}/{total}): {label_name}", i + 1),
                (i + 1) as i64,
                total as i64,
            );
        }
        Ok(())
    }
    .await;

    if let Err(err) = body {
        let _ = fs::remove_dir_all(&instance_dir);
        return Err(err);
    }

    match finish_pack_profile(
        data_dir,
        &id,
        &profile_name,
        &instance_name,
        &meta,
        &loader,
        &loader_version,
        &version_id,
    ) {
        Ok(result) => Ok(result),
        Err(err) => {
            let _ = fs::remove_dir_all(&instance_dir);
            Err(err)
        }
    }
}


// ---------------------------------------------------------------------------
// Importing a local modpack (.mrpack from Modrinth, .zip from CurseForge)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CfManifest {
    #[serde(default)]
    name: String,
    #[serde(default)]
    minecraft: CfMinecraft,
    #[serde(default)]
    files: Vec<CfFile>,
    #[serde(default)]
    overrides: String,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CfMinecraft {
    #[serde(default)]
    version: String,
    #[serde(default)]
    mod_loaders: Vec<CfModLoader>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CfModLoader {
    #[serde(default)]
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CfFile {
    #[serde(default)]
    project_id: u64,
    #[serde(default)]
    file_id: u64,
    #[serde(default = "default_true")]
    required: bool,
}

fn default_true() -> bool {
    true
}

fn cf_manifest_meta(manifest: &CfManifest, fallback_name: &str) -> Result<PackMeta, String> {
    let game_version = manifest.minecraft.version.trim().to_string();
    if game_version.is_empty() {
        return Err("В manifest.json не указана версия Minecraft.".to_string());
    }
    let mut loader = "vanilla".to_string();
    let mut loader_version = String::new();
    let chosen = manifest
        .minecraft
        .mod_loaders
        .iter()
        .find(|l| l.primary)
        .or_else(|| manifest.minecraft.mod_loaders.first());
    if let Some(entry) = chosen {
        let id = entry.id.trim();
        let lower = id.to_ascii_lowercase();
        if lower.starts_with("neoforge") {
            return Err("Модпак требует NeoForge — этот загрузчик пока не поддерживается (доступны Fabric и Forge).".to_string());
        }
        if lower.starts_with("quilt") {
            return Err("Модпак требует Quilt — этот загрузчик пока не поддерживается (доступны Fabric и Forge).".to_string());
        }
        if let Some(version) = lower.strip_prefix("fabric-") {
            let (l, lv, _) = pack_loader(&format!("fabric-loader-{version}"), &game_version)?;
            loader = l;
            loader_version = lv;
        } else if let Some(version) = id.strip_prefix("forge-") {
            let (l, lv, _) = pack_loader(&format!("forge-{version}"), &game_version)?;
            loader = l;
            loader_version = lv;
        } else if !id.is_empty() && !lower.starts_with("vanilla") {
            return Err(format!("Неизвестный загрузчик модпака: {id}"));
        }
    }
    let name = manifest.name.trim();
    Ok(PackMeta {
        name: if name.is_empty() {
            fallback_name.trim().to_string()
        } else {
            name.to_string()
        },
        game_version,
        loader,
        loader_version,
        profile_name: None,
        max_memory_mb: None,
    })
}

/// Resolves a CurseForge file download URL through public API mirrors.
async fn resolve_cf_download_url(
    client: &reqwest::Client,
    project_id: u64,
    file_id: u64,
) -> Result<String, String> {
    let endpoints = [
        format!("https://api.curse.tools/v1/cf/mods/{project_id}/files/{file_id}/download-url"),
        format!("https://www.curseforge.com/api/v1/mods/{project_id}/files/{file_id}/download-url"),
        format!("https://api.curseforge.com/v1/mods/{project_id}/files/{file_id}/download-url"),
    ];
    let mut last_error = String::new();
    for url in endpoints {
        let resp = match client
            .get(&url)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                last_error = format!("сетевая ошибка: {err}");
                continue;
            }
        };
        if !resp.status().is_success() {
            last_error = format!("HTTP {}", resp.status().as_u16());
            continue;
        }
        let value: serde_json::Value = match resp.json().await {
            Ok(value) => value,
            Err(_) => continue,
        };
        let from_data = match value.get("data") {
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(serde_json::Value::Object(obj)) => obj
                .get("downloadUrl")
                .or_else(|| obj.get("url"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            _ => None,
        };
        if let Some(dl) = from_data.or_else(|| {
            value
                .get("downloadUrl")
                .or_else(|| value.get("url"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
        }) {
            let dl = dl.trim();
            if !dl.is_empty() {
                return Ok(dl.to_string());
            }
        }
    }
    if last_error.is_empty() {
        last_error = "нет ссылки на скачивание".to_string();
    }
    Err(format!(
        "не удалось получить ссылку на файл CurseForge ({last_error})"
    ))
}

async fn import_curseforge_pack(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    archive: &mut ZipArchive<File>,
    manifest: CfManifest,
    fallback_name: &str,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    let meta = cf_manifest_meta(&manifest, fallback_name)?;
    let (id, profile_name, instance_name, instance_dir, loader, loader_version, version_id) =
        prepare_pack_profile(client, game_dir, data_dir, &meta, on_progress).await?;
    fs::create_dir_all(&instance_dir).map_err(|e| {
        format!(
            "Не удалось создать папку инстанса {}: {e}",
            instance_dir.display()
        )
    })?;

    let body: Result<usize, String> = async {
        // 1. Overrides (config, scripts, pre-bundled mods...).
        let overrides = if manifest.overrides.trim().is_empty() {
            "overrides"
        } else {
            manifest.overrides.trim()
        };
        let mut stats = (0usize, 0usize);
        let mut zip_budget = ZipBudget::new();
        progress(on_progress, "Распаковка overrides…", -1, -1);
        extract_overrides(
            archive,
            overrides,
            &instance_dir,
            &mut stats,
            &mut zip_budget,
        )?;

        // 2. Required files listed in manifest.json (best-effort through public CF mirrors).
        let required: Vec<&CfFile> = manifest
            .files
            .iter()
            .filter(|f| f.required && f.project_id != 0 && f.file_id != 0)
            .collect();
        let total = required.len();
        let mut failed = 0usize;
        for (i, file) in required.iter().enumerate() {
            progress(
                on_progress,
                format!("Скачивание файлов CurseForge ({}/{total})…", i + 1),
                i as i64,
                total as i64,
            );
            let url = match resolve_cf_download_url(client, file.project_id, file.file_id).await {
                Ok(url) => url,
                Err(_) => {
                    failed += 1;
                    continue;
                }
            };
            let raw_name = file_name_from_url_or_path(&url)
                .unwrap_or_else(|| format!("cf-{}-{}.jar", file.project_id, file.file_id));
            let file_name = sanitize_filename(&raw_name, "mod.jar");
            let lower = file_name.to_ascii_lowercase();
            let folder = if lower.ends_with(".jar") {
                "mods"
            } else if lower.ends_with(".zip") {
                "resourcepacks"
            } else {
                continue;
            };
            let dest = safe_join(&instance_dir, &format!("{folder}/{file_name}"))?;
            if download_file(client, &url, &dest, None, None).await.is_err() {
                failed += 1;
            }
        }
        Ok(failed)
    }
    .await;

    let failed = match body {
        Ok(failed) => failed,
        Err(err) => {
            let _ = fs::remove_dir_all(&instance_dir);
            return Err(err);
        }
    };

    match finish_pack_profile(
        data_dir,
        &id,
        &profile_name,
        &instance_name,
        &meta,
        &loader,
        &loader_version,
        &version_id,
    ) {
        Ok(mut result) => {
            if failed > 0 {
                result.message = format!(
                    "Модпак «{profile_name}» добавлен (overrides распакованы), но не удалось скачать файлов: {failed}. Установите их вручную из CurseForge и перетащите в сборку."
                );
            }
            Ok(result)
        }
        Err(err) => {
            let _ = fs::remove_dir_all(&instance_dir);
            Err(err)
        }
    }
}

/// Imports a local modpack archive (.mrpack from Modrinth or .zip from CurseForge)
/// into a brand-new profile with its own instance folder.
pub async fn import_local_modpack(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    archive_path: &Path,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    if !archive_path.is_file() {
        return Err("Файл модпака не найден.".to_string());
    }
    let fallback_name = archive_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Модпак")
        .to_string();
    let file = File::open(archive_path)
        .map_err(|e| format!("Не удалось открыть архив модпака: {e}"))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("Файл не является zip-архивом модпака: {e}"))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "В архиве модпака слишком много файлов ({} при лимите {MAX_ZIP_ENTRIES}).",
            archive.len()
        ));
    }

    let result = if archive.by_name("modrinth.index.json").is_ok() {
        let raw = read_zip_text(&mut archive, "modrinth.index.json")
            .ok_or_else(|| "Не удалось прочитать modrinth.index.json.".to_string())?;
        let index: MrpackIndex = serde_json::from_str(&raw)
            .map_err(|e| format!("Ошибка разбора modrinth.index.json: {e}"))?;
        let meta = mrpack_meta(&index, &fallback_name)?;
        let MrpackIndex { files, .. } = index;
        install_mrpack_body(
            client,
            game_dir,
            data_dir,
            &mut archive,
            meta,
            files,
            on_progress,
        )
        .await
    } else if archive.by_name("manifest.json").is_ok() {
        let raw = read_zip_text(&mut archive, "manifest.json")
            .ok_or_else(|| "Не удалось прочитать manifest.json.".to_string())?;
        let manifest: CfManifest = serde_json::from_str(&raw)
            .map_err(|e| format!("Ошибка разбора manifest.json: {e}"))?;
        import_curseforge_pack(
            client,
            game_dir,
            data_dir,
            &mut archive,
            manifest,
            &fallback_name,
            on_progress,
        )
        .await
    } else {
        Err(
            "В архиве нет modrinth.index.json или manifest.json — это не модпак Modrinth/CurseForge."
                .to_string(),
        )
    };
    result
}

// ---------------------------------------------------------------------------
// Install entry point
// ---------------------------------------------------------------------------

async fn install_single(
    client: &reqwest::Client,
    instance_dir: &Path,
    kind: Kind,
    version_id: &str,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    let remote =
        resolve_remote_file(client, version_id).await?;
    let filename = sanitize_filename(
        &file_name_from_url_or_path(&remote.filename).unwrap_or_else(|| "download".to_string()),
        "download",
    );
    let folder = kind.folder();
    let dest = instance_dir.join(folder).join(&filename);
    progress(on_progress, format!("Скачивание {filename}…"), 0, 1);
    download_file(
        client,
        &remote.url,
        &dest,
        remote.sha1.as_deref(),
        remote.size,
    )
    .await?;
    if kind == Kind::Mod {
        // A previously disabled copy must not shadow the freshly installed mod.
        let stale_disabled = dest.with_file_name(format!("{filename}.disabled"));
        let _ = fs::remove_file(stale_disabled);
    }
    progress(on_progress, format!("{filename} установлен"), 1, 1);
    Ok(ContentInstallResult {
        message: format!("«{filename}» установлен в {folder}."),
        file_name: Some(filename),
        profile_id: None,
        profile_name: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn install_content(
    client: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    instance_dir: &Path,
    kind: &str,
    version_id: &str,
    project_title: Option<&str>,
    on_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Result<ContentInstallResult, String> {
    let kind = Kind::parse(kind)?;
    match kind {
        Kind::Modpack => {
            install_modpack(
                client,
                game_dir,
                data_dir,
                version_id,
                project_title,
                on_progress,
            )
            .await
        }
        _ => {
            install_single(
                client,
                instance_dir,
                kind,
                version_id,
                on_progress,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filename_strips_bad_chars_and_traversal() {
        assert_eq!(sanitize_filename("a/b\\c:d?.jar", "x"), "abcd.jar");
        assert_eq!(sanitize_filename("  ..  ", "fallback"), "fallback");
        assert_eq!(sanitize_filename("Мод (1).jar", "x"), "Мод (1).jar");
        assert!(sanitize_filename(&"x".repeat(300), "f").chars().count() <= 120);
    }

    #[test]
    fn normalize_zip_name_rejects_traversal() {
        assert_eq!(normalize_zip_name("./a//b\\c.txt"), Some("a/b/c.txt".to_string()));
        assert_eq!(normalize_zip_name("a/../b"), None);
        assert_eq!(normalize_zip_name(".../x"), Some(".../x".to_string()));
        assert_eq!(normalize_zip_name("/"), None);
    }

    #[test]
    fn safe_join_rejects_escaping_paths() {
        let root = Path::new(r"D:\game\instances\pack");
        assert!(safe_join(root, "mods/a.jar").is_ok());
        assert!(safe_join(root, "../evil.txt").is_err());
        assert!(safe_join(root, "mods/../../evil.txt").is_err());
        assert!(safe_join(root, "/abs/path").is_err());
        assert!(safe_join(root, r"..\evil.txt").is_err());
    }

    #[test]
    fn pack_loader_parses_supported_formats() {
        let (l, v, id) = pack_loader("fabric-loader-0.16.5", "1.20.1").unwrap();
        assert_eq!((l.as_str(), v.as_str(), id.as_str()), ("fabric", "0.16.5", "fabric-loader-0.16.5-1.20.1"));
        let (l, v, _) = pack_loader("forge-47.2.0", "1.20.1").unwrap();
        assert_eq!((l.as_str(), v.as_str()), ("forge", "47.2.0"));
        assert!(pack_loader("neoforge-21.1.0", "1.21.1").is_err());
        assert!(pack_loader("quilt-loader-0.26.0", "1.20.1").is_err());
        let (l, v, id) = pack_loader("", "26.3").unwrap();
        assert_eq!((l.as_str(), v.as_str(), id.as_str()), ("vanilla", "", "26.3"));
    }

    #[test]
    fn mrpack_index_parses_dependencies_and_files() {
        let raw = r#"{
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "1.0.0",
            "name": "Test Pack",
            "files": [
                {
                    "path": "mods/sodium.jar",
                    "hashes": { "sha1": "abc", "sha512": "def" },
                    "env": { "client": "required", "server": "optional" },
                    "downloads": ["https://cdn.modrinth.com/data/x/sodium.jar"],
                    "fileSize": 123
                }
            ],
            "dependencies": { "minecraft": "1.21.1", "fabric-loader": "0.16.5" }
        }"#;
        let index: MrpackIndex = serde_json::from_str(raw).unwrap();
        let meta = mrpack_meta(&index, "Fallback").unwrap();
        assert_eq!(meta.name, "Test Pack");
        assert_eq!(meta.game_version, "1.21.1");
        assert_eq!(meta.loader, "fabric");
        assert_eq!(meta.loader_version, "0.16.5");
        assert_eq!(index.files.len(), 1);
        assert_eq!(index.files[0].path, "mods/sodium.jar");
        assert_eq!(index.files[0].hashes.sha1.as_deref(), Some("abc"));
        assert_eq!(index.files[0].file_size, Some(123));
        assert_eq!(
            index.files[0].env.as_ref().and_then(|e| e.client.as_deref()),
            Some("required")
        );
    }

    #[test]
    fn mrpack_meta_rejects_unsupported_loaders() {
        let raw = r#"{
            "name": "Neo Pack",
            "files": [],
            "dependencies": { "minecraft": "1.21.1", "neoforge": "21.1.0" }
        }"#;
        let index: MrpackIndex = serde_json::from_str(raw).unwrap();
        let err = mrpack_meta(&index, "Fallback").unwrap_err();
        assert!(err.contains("NeoForge"));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-content-test-{}-{}-{}",
            std::process::id(),
            now_ms(),
            n
        ));
        fs::create_dir_all(&dir).unwrap();
        let _ = tag;
        dir
    }

    #[test]
    fn scan_and_remove_installed_content() {
        let root = temp_dir("installed");
        fs::create_dir_all(root.join("mods")).unwrap();
        fs::write(root.join("mods/sodium.jar"), b"jar").unwrap();
        fs::write(root.join("mods/leftover.part"), b"part").unwrap();
        fs::create_dir_all(root.join("resourcepacks/packdir")).unwrap();
        fs::write(root.join("resourcepacks/packdir/pack.mcmeta"), b"{}").unwrap();
        fs::write(root.join("resourcepacks/pack.zip"), b"zip").unwrap();
        fs::create_dir_all(root.join("shaderpacks")).unwrap();
        fs::write(root.join("shaderpacks/shader.zip"), b"shader").unwrap();

        let scan = scan_installed(&root);
        let mods: Vec<&str> = scan.mods.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(mods, vec!["sodium.jar"]);
        assert_eq!(scan.resource_packs.len(), 2);
        assert_eq!(scan.shaders.len(), 1);

        remove_installed(&root, "mod", "sodium.jar").unwrap();
        assert!(!root.join("mods/sodium.jar").exists());
        remove_installed(&root, "resourcepack", "packdir").unwrap();
        assert!(!root.join("resourcepacks/packdir").exists());
        remove_installed(&root, "resourcepack", "pack.zip").unwrap();
        assert!(!root.join("resourcepacks/pack.zip").exists());
        remove_installed(&root, "shader", "shader.zip").unwrap();
        assert!(!root.join("shaderpacks/shader.zip").exists());

        fs::create_dir_all(root.join("mods/weird.jar")).unwrap();
        assert!(remove_installed(&root, "mod", "weird.jar").is_err());
        assert!(remove_installed(&root, "mod", "../escape.jar").is_err());
        assert!(remove_installed(&root, "modpack", "anything").is_err());
        assert!(remove_installed(&root, "mod", "missing.jar").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_mods_scan_toggle_and_remove() {
        let root = temp_dir("disabled");
        fs::create_dir_all(root.join("mods")).unwrap();
        fs::write(root.join("mods/sodium.jar"), b"enabled-mod").unwrap();
        fs::write(root.join("mods/lithium.jar.disabled"), b"disabled-mod").unwrap();
        fs::write(root.join("mods/notes.txt.disabled"), b"other").unwrap();

        let scan = scan_installed(&root);
        let mods: Vec<(&str, bool, bool)> = scan
            .mods
            .iter()
            .map(|i| (i.name.as_str(), i.disabled, i.size.is_some()))
            .collect();
        assert_eq!(
            mods,
            vec![
                ("lithium.jar", true, true),
                ("notes.txt.disabled", false, true),
                ("sodium.jar", false, true),
            ]
        );
        let sodium = scan.mods.iter().find(|i| i.name == "sodium.jar").unwrap();
        assert_eq!(sodium.sha1.as_deref(), Some(sha1_of_installed_file(&root.join("mods/sodium.jar")).unwrap().as_str()));

        // Disable and re-enable.
        toggle_installed(&root, "mod", "sodium.jar", false).unwrap();
        assert!(!root.join("mods/sodium.jar").exists());
        assert!(root.join("mods/sodium.jar.disabled").is_file());
        assert!(toggle_installed(&root, "mod", "sodium.jar", false).is_err());
        toggle_installed(&root, "mod", "sodium.jar", true).unwrap();
        assert!(root.join("mods/sodium.jar").is_file());
        assert!(!root.join("mods/sodium.jar.disabled").exists());
        assert!(toggle_installed(&root, "mod", "sodium.jar", true).is_err());

        // Enable a previously disabled mod.
        toggle_installed(&root, "mod", "lithium.jar", true).unwrap();
        assert!(root.join("mods/lithium.jar").is_file());

        // Removing a disabled mod uses its logical name.
        toggle_installed(&root, "mod", "lithium.jar", false).unwrap();
        remove_installed(&root, "mod", "lithium.jar").unwrap();
        assert!(!root.join("mods/lithium.jar.disabled").exists());

        // Only mods can be toggled; unknown names are rejected.
        assert!(toggle_installed(&root, "resourcepack", "pack.zip", false).is_err());
        assert!(toggle_installed(&root, "mod", "missing.jar", false).is_err());
        assert!(toggle_installed(&root, "mod", "sodium.jar.disabled", false).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn loader_filter_supports_quilt_and_neoforge() {
        assert_eq!(loader_filter(Some("Fabric")), Some("fabric"));
        assert_eq!(loader_filter(Some("forge")), Some("forge"));
        assert_eq!(loader_filter(Some("Quilt")), Some("quilt"));
        assert_eq!(loader_filter(Some("NeoForge")), Some("neoforge"));
        assert_eq!(loader_filter(Some("optifine")), None);
        assert_eq!(loader_filter(None), None);
    }

    #[test]
    fn category_filter_normalizes_and_validates() {
        assert_eq!(category_filter(Some("  Optimization ")), Some("optimization".to_string()));
        assert_eq!(category_filter(Some("utility")), Some("utility".to_string()));
        assert_eq!(category_filter(Some("bad category")), None);
        assert_eq!(category_filter(Some("")), None);
        assert_eq!(category_filter(None), None);
        assert_eq!(category_filter(Some(&"a".repeat(80))), None);
    }

    #[test]
    fn import_local_files_copies_validates_and_skips_existing() {
        let base = temp_dir("import");
        let src = base.join("src");
        let inst = base.join("inst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&inst).unwrap();

        let jar = src.join("My Mod (1).jar");
        fs::write(&jar, b"jar").unwrap();
        let zip = src.join("pack.zip");
        fs::write(&zip, b"zip").unwrap();
        let bad = src.join("notes.txt");
        fs::write(&bad, b"text").unwrap();
        let shader_dir = src.join("ShaderDir");
        fs::create_dir_all(&shader_dir).unwrap();
        fs::write(shader_dir.join("a.frag"), b"frag").unwrap();

        let s = |p: &Path| p.to_string_lossy().to_string();
        let res = import_local_files(
            &inst,
            "mod",
            &[s(&jar), s(&bad), s(&base.join("missing.jar"))],
        )
        .unwrap();
        assert_eq!(res.len(), 3);
        assert!(res[0].added);
        assert_eq!(res[0].file_name, "My Mod (1).jar");
        assert!(!res[1].added && !res[1].skipped);
        assert!(res[1].message.is_some());
        assert!(!res[2].added && !res[2].skipped);
        assert!(inst.join("mods/My Mod (1).jar").is_file());
        assert!(!inst.join("mods/notes.txt").exists());

        let again = import_local_files(&inst, "mod", &[s(&jar)]).unwrap();
        assert!(again[0].skipped && !again[0].added);

        let rp = import_local_files(&inst, "resourcepack", &[s(&zip)]).unwrap();
        assert!(rp[0].added);
        assert!(inst.join("resourcepacks/pack.zip").is_file());

        let sh = import_local_files(&inst, "shader", &[s(&shader_dir)]).unwrap();
        assert!(sh[0].added);
        assert!(inst.join("shaderpacks/ShaderDir/a.frag").is_file());

        assert!(import_local_files(&inst, "modpack", &[s(&zip)]).is_err());
        assert!(import_local_files(&inst, "mod", &[s(&zip)]).unwrap()[0].message.is_some());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn cache_version_invalidates_old_entries_and_keeps_metadata() {
        let data = temp_dir("cache");
        // Old cache files (no version field / version 1) must be discarded.
        let legacy = r#"{"entries":{"hash":{"checkedAtMs":1,"project":{"id":"p","versionId":"v","gameVersions":["26.3"],"loaders":["fabric"]}}}}"#;
        fs::write(cache_path(&data), legacy).unwrap();
        let loaded = load_content_cache(&data);
        assert_eq!(loaded.version, CACHE_VERSION);
        assert!(loaded.entries.is_empty());

        let mut entries = HashMap::new();
        entries.insert(
            "hash".to_string(),
            CacheEntry {
                checked_at_ms: 42,
                project: Some(CachedProject {
                    id: "project-1".to_string(),
                    version_id: "version-1".to_string(),
                    slug: "sodium".to_string(),
                    title: "Sodium".to_string(),
                    icon_url: None,
                    categories: vec!["optimization".to_string()],
                    game_versions: vec!["26.3".to_string()],
                    loaders: vec!["fabric".to_string()],
                    project_type: "mod".to_string(),
                }),
            },
        );
        save_content_cache(&data, &ContentCache { version: 0, entries }).unwrap();
        let raw = fs::read_to_string(cache_path(&data)).unwrap();
        assert!(raw.contains(&format!("\"version\":{CACHE_VERSION}")));
        assert!(raw.contains("\"gameVersions\":[\"26.3\"]"));
        assert!(raw.contains("\"loaders\":[\"fabric\"]"));
        let loaded = load_content_cache(&data);
        let entry = loaded.entries.get("hash").unwrap();
        let project = entry.project.as_ref().unwrap();
        assert_eq!(project.game_versions, vec!["26.3".to_string()]);
        assert_eq!(project.loaders, vec!["fabric".to_string()]);

        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn cf_manifest_meta_parses_fabric_forge_and_rejects_unsupported() {
        let fabric: CfManifest = serde_json::from_str(
            r#"{"name":"My Pack","version":"1.0","minecraft":{"version":"1.21.1","modLoaders":[{"id":"fabric-0.16.5","primary":true}]},"files":[],"overrides":"overrides"}"#,
        )
        .unwrap();
        let meta = cf_manifest_meta(&fabric, "Fallback").unwrap();
        assert_eq!(meta.name, "My Pack");
        assert_eq!(meta.game_version, "1.21.1");
        assert_eq!(meta.loader, "fabric");
        assert_eq!(meta.loader_version, "0.16.5");

        let forge: CfManifest = serde_json::from_str(
            r#"{"name":"Forge Pack","minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.2.0","primary":true}]}}"#,
        )
        .unwrap();
        let meta = cf_manifest_meta(&forge, "Fallback").unwrap();
        assert_eq!(meta.name, "Forge Pack");
        assert_eq!(meta.loader, "forge");
        assert_eq!(meta.loader_version, "47.2.0");

        let neo: CfManifest = serde_json::from_str(
            r#"{"name":"Neo","minecraft":{"version":"1.21.1","modLoaders":[{"id":"neoforge-21.1.0","primary":true}]}}"#,
        )
        .unwrap();
        assert!(cf_manifest_meta(&neo, "Fallback").unwrap_err().contains("NeoForge"));

        let empty: CfManifest = serde_json::from_str(r#"{"name":"NoMC"}"#).unwrap();
        assert!(cf_manifest_meta(&empty, "Fallback").is_err());
    }

    #[tokio::test]
    async fn import_local_modpack_rejects_non_modpack_archives() {
        let base = temp_dir("modpack");
        let archive_path = base.join("not-a-pack.zip");
        let mut zw = zip::ZipWriter::new(fs::File::create(&archive_path).unwrap());
        zw.start_file("readme.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"hello").unwrap();
        zw.finish().unwrap();

        let client = reqwest::Client::new();
        let err = import_local_modpack(
            &client,
            &base.join("game"),
            &base.join("data"),
            &archive_path,
            &|_| {},
        )
        .await
        .unwrap_err();
        assert!(err.contains("modrinth.index.json") && err.contains("manifest.json"));

        let missing = base.join("missing.mrpack");
        let err = import_local_modpack(&client, &base.join("game"), &base.join("data"), &missing, &|_| {})
            .await
            .unwrap_err();
        assert!(err.contains("не найден"));

        let _ = fs::remove_dir_all(&base);
    }
}
