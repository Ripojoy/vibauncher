//! Stage 9 (v0.11.0): hardware detection and curated optimized modpack builder.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::{self, ContentProgressPayload, MODRINTH_BASE};

// ---------------------------------------------------------------------------
// System specs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSpecs {
    pub total_ram_mb: u64,
    pub cpu_cores: u32,
    pub cpu_model: String,
    pub gpu_name: String,
    pub gpu_vendor: String,
    pub gpu_discrete: bool,
    /// `low`, `mid` or `high`.
    pub tier: String,
    pub recommended_ram_mb: u32,
    pub recommended_min_ram_mb: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    pub name: String,
    pub vendor: String,
}

pub fn hardware_tier(total_ram_mb: u64, cpu_cores: u32, discrete_gpu: bool) -> &'static str {
    let _ = cpu_cores;
    if total_ram_mb > 16 * 1024 && discrete_gpu {
        "high"
    } else if total_ram_mb >= 8 * 1024 {
        "mid"
    } else {
        "low"
    }
}

pub fn recommended_ram_mb(total_ram_mb: u64) -> (u32, u32) {
    let half = total_ram_mb / 2;
    let rounded = ((half + 256) / 512) * 512;
    let max = rounded.clamp(2048, 8192) as u32;
    let min = 1024u32.min(max);
    (min, max)
}

pub fn gpu_is_discrete(name: &str, vendor: &str) -> bool {
    let l = format!("{name} {vendor}").to_lowercase();
    if l.trim().is_empty() {
        return false;
    }
    if l.contains("microsoft basic")
        || l.contains("remote display")
        || l.contains("llvmpipe")
        || l.contains("swiftshader")
    {
        return false;
    }
    if l.contains("nvidia")
        || l.contains("geforce")
        || l.contains("rtx")
        || l.contains("gtx")
        || l.contains("quadro")
        || l.contains("radeon rx")
        || l.contains("radeon pro")
        || l.contains("intel arc")
        || l.contains("arc a")
        || l.contains("arc b")
    {
        return true;
    }
    if l.contains("intel")
        || l.contains("uhd")
        || l.contains("iris")
        || l.contains("hd graphics")
        || l.contains("vega")
        || l.contains("radeon(tm) graphics")
        || l.contains("amd radeon graphics")
    {
        return false;
    }
    false
}

#[cfg(windows)]
fn detect_gpu() -> GpuInfo {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let script = "$g = Get-CimInstance Win32_VideoController | Where-Object { $_.Name }; \
if (-not $g) { '' } else { \
  $d = $g | Where-Object { $_.Name -match 'NVIDIA|GeForce|RTX|GTX|Radeon RX|Radeon Pro|Quadro|Arc' } | Select-Object -First 1; \
  if (-not $d) { $d = $g | Select-Object -First 1 }; \
  $d | Select-Object Name, AdapterCompatibility | ConvertTo-Json -Compress \
}";
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(output) = output else {
        return GpuInfo {
            name: String::new(),
            vendor: String::new(),
        };
    };
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return GpuInfo {
            name: String::new(),
            vendor: String::new(),
        };
    }
    let value: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return GpuInfo {
            name: String::new(),
            vendor: String::new(),
        },
    };
    let name = value
        .get("Name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let vendor = value
        .get("AdapterCompatibility")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    GpuInfo { name, vendor }
}

#[cfg(not(windows))]
fn detect_gpu() -> GpuInfo {
    GpuInfo {
        name: String::new(),
        vendor: String::new(),
    }
}

pub fn detect_system_specs() -> SystemSpecs {
    let total_bytes = crate::system_total_memory_bytes().unwrap_or(0);
    let total_ram_mb = total_bytes / (1024 * 1024);
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1);
    let cpu_model = std::env::var("PROCESSOR_IDENTIFIER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Процессор".to_string());
    let gpu = detect_gpu();
    let gpu_discrete = gpu_is_discrete(&gpu.name, &gpu.vendor);
    let tier = hardware_tier(total_ram_mb, cpu_cores, gpu_discrete).to_string();
    let (min_ram, max_ram) = recommended_ram_mb(total_ram_mb);
    SystemSpecs {
        total_ram_mb,
        cpu_cores,
        cpu_model,
        gpu_name: if gpu.name.is_empty() {
            "Не определена".to_string()
        } else {
            gpu.name
        },
        gpu_vendor: gpu.vendor,
        gpu_discrete,
        tier,
        recommended_ram_mb: max_ram,
        recommended_min_ram_mb: min_ram,
    }
}

// ---------------------------------------------------------------------------
// Curated catalog
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogMod {
    pub slug: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub category: &'static str,
    pub purposes: &'static [&'static str],
    pub tiers: &'static [&'static str],
    pub loaders: &'static [&'static str],
    pub client_only: bool,
    pub recommended: bool,
    pub priority: u16,
}

pub const PURPOSES: &[&str] = &["solo", "server", "build", "adventure", "pvp"];
pub const TIERS: &[&str] = &["low", "mid", "high"];
pub const LOADERS: &[&str] = &["fabric", "quilt", "forge", "neoforge"];
const CATEGORIES: &[&str] = &["performance", "utility", "visual"];

const ALL_PURPOSES: &[&str] = &["solo", "server", "build", "adventure", "pvp"];
const ALL_TIERS: &[&str] = &["low", "mid", "high"];
const MID_HIGH: &[&str] = &["mid", "high"];
const HIGH: &[&str] = &["high"];
const FABRIC_LOADERS: &[&str] = &["fabric", "quilt"];
const FORGE_LOADERS: &[&str] = &["forge", "neoforge"];
const ALL_LOADERS: &[&str] = &["fabric", "quilt", "forge", "neoforge"];

pub const CATALOG: &[CatalogMod] = &[
    CatalogMod {
        slug: "sodium",
        title: "Sodium",
        description: "Оптимизация рендера: выше FPS и плавнее картинка даже на слабых ПК.",
        category: "performance",
        purposes: ALL_PURPOSES,
        tiers: ALL_TIERS,
        loaders: FABRIC_LOADERS,
        client_only: true,
        recommended: true,
        priority: 100,
    },
    CatalogMod {
        slug: "embeddium",
        title: "Embeddium",
        description: "Оптимизация рендера для Forge и NeoForge — аналог Sodium.",
        category: "performance",
        purposes: ALL_PURPOSES,
        tiers: ALL_TIERS,
        loaders: FORGE_LOADERS,
        client_only: true,
        recommended: true,
        priority: 100,
    },
    CatalogMod {
        slug: "lithium",
        title: "Lithium",
        description: "Оптимизация игровой логики и физики: меньше нагрузки на процессор.",
        category: "performance",
        purposes: &["solo", "build", "adventure", "pvp"],
        tiers: ALL_TIERS,
        loaders: &["fabric", "quilt", "neoforge"],
        client_only: false,
        recommended: true,
        priority: 95,
    },
    CatalogMod {
        slug: "radium",
        title: "Radium",
        description: "Оптимизация игровой логики для Forge (порт Lithium).",
        category: "performance",
        purposes: &["solo", "build", "adventure", "pvp"],
        tiers: ALL_TIERS,
        loaders: &["forge"],
        client_only: false,
        recommended: true,
        priority: 95,
    },
    CatalogMod {
        slug: "ferrite-core",
        title: "FerriteCore",
        description: "Снижает потребление ОЗУ за счёт оптимизации структур данных.",
        category: "performance",
        purposes: ALL_PURPOSES,
        tiers: ALL_TIERS,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: true,
        priority: 90,
    },
    CatalogMod {
        slug: "immediatelyfast",
        title: "ImmediatelyFast",
        description: "Ускоряет отрисовку интерфейса, текста и сущностей.",
        category: "performance",
        purposes: ALL_PURPOSES,
        tiers: ALL_TIERS,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: true,
        priority: 88,
    },
    CatalogMod {
        slug: "entityculling",
        title: "Entity Culling",
        description: "Не отрисовывает невидимые сущности и блок-сущности — меньше нагрузка.",
        category: "performance",
        purposes: ALL_PURPOSES,
        tiers: ALL_TIERS,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: true,
        priority: 86,
    },
    CatalogMod {
        slug: "modernfix",
        title: "ModernFix",
        description: "Динамическая оптимизация загрузки и памяти, ускоряет старт сборки.",
        category: "performance",
        purposes: &["solo", "build", "adventure", "pvp"],
        tiers: ALL_TIERS,
        loaders: ALL_LOADERS,
        client_only: false,
        recommended: true,
        priority: 84,
    },
    CatalogMod {
        slug: "sodium-extra",
        title: "Sodium Extra",
        description: "Дополнительные настройки графики для Sodium: туман, частицы, анимации.",
        category: "performance",
        purposes: ALL_PURPOSES,
        tiers: MID_HIGH,
        loaders: FABRIC_LOADERS,
        client_only: true,
        recommended: true,
        priority: 82,
    },
    CatalogMod {
        slug: "modmenu",
        title: "Mod Menu",
        description: "Удобный список модов и доступ к их настройкам.",
        category: "utility",
        purposes: &["solo", "build", "adventure"],
        tiers: MID_HIGH,
        loaders: FABRIC_LOADERS,
        client_only: true,
        recommended: true,
        priority: 72,
    },
    CatalogMod {
        slug: "appleskin",
        title: "AppleSkin",
        description: "Показывает сытость и насыщение еды в интерфейсе.",
        category: "utility",
        purposes: ALL_PURPOSES,
        tiers: MID_HIGH,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: true,
        priority: 68,
    },
    CatalogMod {
        slug: "jade",
        title: "Jade",
        description: "Подсказка о блоке или сущности под прицелом.",
        category: "utility",
        purposes: ALL_PURPOSES,
        tiers: MID_HIGH,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: true,
        priority: 66,
    },
    CatalogMod {
        slug: "betterf3",
        title: "BetterF3",
        description: "Более информативный и настраиваемый экран отладки F3.",
        category: "utility",
        purposes: &["solo", "build", "adventure", "pvp"],
        tiers: MID_HIGH,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: false,
        priority: 55,
    },
    CatalogMod {
        slug: "item-scroller",
        title: "Item Scroller",
        description: "Массовое перемещение предметов и удобный крафт (замена Mouse Tweaks).",
        category: "utility",
        purposes: &["solo", "build", "adventure"],
        tiers: MID_HIGH,
        loaders: FABRIC_LOADERS,
        client_only: true,
        recommended: false,
        priority: 52,
    },
    CatalogMod {
        slug: "inventory-profiles-next",
        title: "Inventory Profiles Next",
        description: "Сортировка инвентаря и автоматическое управление предметами.",
        category: "utility",
        purposes: &["solo", "build", "adventure"],
        tiers: MID_HIGH,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: false,
        priority: 50,
    },
    CatalogMod {
        slug: "zoomify",
        title: "Zoomify",
        description: "Плавное приближение камеры по отдельной клавише.",
        category: "utility",
        purposes: &["solo", "build", "adventure", "pvp"],
        tiers: MID_HIGH,
        loaders: ALL_LOADERS,
        client_only: true,
        recommended: false,
        priority: 48,
    },
    CatalogMod {
        slug: "iris",
        title: "Iris Shaders",
        description: "Поддержка шейдеров для Sodium — красивее освещение и вода.",
        category: "visual",
        purposes: &["solo", "build", "adventure"],
        tiers: HIGH,
        loaders: FABRIC_LOADERS,
        client_only: true,
        recommended: false,
        priority: 44,
    },
    CatalogMod {
        slug: "oculus",
        title: "Oculus",
        description: "Поддержка шейдеров для Embeddium на Forge и NeoForge.",
        category: "visual",
        purposes: &["solo", "build", "adventure"],
        tiers: HIGH,
        loaders: FORGE_LOADERS,
        client_only: true,
        recommended: false,
        priority: 44,
    },
    CatalogMod {
        slug: "continuity",
        title: "Continuity",
        description: "Соединённые текстуры (CTM) без OptiFine.",
        category: "visual",
        purposes: &["solo", "build", "adventure"],
        tiers: HIGH,
        loaders: FABRIC_LOADERS,
        client_only: true,
        recommended: false,
        priority: 42,
    },
    CatalogMod {
        slug: "lambdynamiclights",
        title: "LambDynamicLights",
        description: "Динамическое освещение от факела или светящихся предметов в руке.",
        category: "visual",
        purposes: &["solo", "build", "adventure"],
        tiers: HIGH,
        loaders: FABRIC_LOADERS,
        client_only: true,
        recommended: false,
        priority: 40,
    },
];

pub fn catalog_entry(slug: &str) -> Option<&'static CatalogMod> {
    let needle = slug.trim().to_lowercase();
    CATALOG.iter().find(|m| m.slug == needle)
}

fn loader_supported(mod_loaders: &[&str], loader: &str) -> bool {
    match loader {
        "quilt" => mod_loaders.contains(&"quilt") || mod_loaders.contains(&"fabric"),
        other => mod_loaders.contains(&other),
    }
}

pub fn plan_modpack(goal: &str, tier: &str, loader: &str) -> Result<Vec<CatalogMod>, String> {
    let goal = goal.trim().to_lowercase();
    let tier = tier.trim().to_lowercase();
    let loader = loader.trim().to_lowercase();
    if !PURPOSES.contains(&goal.as_str()) {
        return Err(format!("Неизвестная цель сборки: {goal}"));
    }
    if !TIERS.contains(&tier.as_str()) {
        return Err(format!("Неизвестный уровень железа: {tier}"));
    }
    if !LOADERS.contains(&loader.as_str()) {
        return Err(format!("Неизвестный загрузчик: {loader}"));
    }
    let mut mods: Vec<CatalogMod> = CATALOG
        .iter()
        .filter(|m| loader_supported(m.loaders, &loader))
        .filter(|m| m.purposes.contains(&goal.as_str()))
        .filter(|m| m.tiers.contains(&tier.as_str()))
        .filter(|m| {
            let category_ok = match tier.as_str() {
                "low" => m.category == "performance",
                "mid" => m.category != "visual",
                _ => true,
            };
            category_ok
        })
        .filter(|m| goal != "server" || m.client_only)
        .cloned()
        .collect();
    mods.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| a.category.cmp(b.category))
            .then_with(|| a.title.cmp(b.title))
    });
    Ok(mods)
}

// ---------------------------------------------------------------------------
// Modrinth resolution + sequential install
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackProgressPayload {
    pub index: usize,
    pub total: usize,
    pub slug: String,
    pub title: String,
    /// `resolving`, `installing`, `installed`, `skipped` or `error`.
    pub status: String,
    pub message: String,
    pub version_id: Option<String>,
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackResultItem {
    pub slug: String,
    pub title: String,
    pub status: String,
    pub message: String,
    pub version_id: Option<String>,
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackInstallSummary {
    pub profile_id: String,
    pub installed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub items: Vec<ModpackResultItem>,
}

#[derive(Debug, Deserialize)]
struct MrProject {
    id: String,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MrFile {
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MrVersion {
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version_number: String,
    #[serde(default)]
    pub release_type: String,
    #[serde(default)]
    pub date_published: String,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub files: Vec<MrFile>,
}

fn primary_file(version: &MrVersion) -> Option<&MrFile> {
    version
        .files
        .iter()
        .find(|f| f.primary && f.filename.to_lowercase().ends_with(".jar"))
        .or_else(|| {
            version
                .files
                .iter()
                .find(|f| f.filename.to_lowercase().ends_with(".jar"))
        })
}

fn version_loader_matches(version: &MrVersion, loader: &str) -> bool {
    let has = |name: &str| version.loaders.iter().any(|l| l.eq_ignore_ascii_case(name));
    match loader {
        "quilt" => has("quilt") || has("fabric"),
        "fabric" => has("fabric"),
        "forge" => has("forge"),
        "neoforge" => has("neoforge"),
        _ => false,
    }
}

/// Picks the first matching version preferring stable releases over betas/alphas.
pub fn pick_version<'a>(
    versions: &'a [MrVersion],
    loader: &str,
    game_version: &str,
) -> Option<&'a MrVersion> {
    let matches = |v: &MrVersion| {
        v.game_versions.iter().any(|g| g == game_version)
            && version_loader_matches(v, loader)
            && primary_file(v).is_some()
    };
    versions
        .iter()
        .find(|v| matches(v) && v.release_type.eq_ignore_ascii_case("release"))
        .or_else(|| versions.iter().find(|v| matches(v)))
}

async fn fetch_project(
    http: &reqwest::Client,
    slug: &str,
) -> Result<MrProject, String> {
    let url = format!("{MODRINTH_BASE}/project/{slug}");
    let resp = http
        .get(&url)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("Modrinth недоступен: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth вернул HTTP {}", resp.status().as_u16()));
    }
    resp.json::<MrProject>()
        .await
        .map_err(|e| format!("Некорректный ответ Modrinth: {e}"))
}

async fn fetch_versions(
    http: &reqwest::Client,
    project_id: &str,
    loader: &str,
    game_version: &str,
) -> Result<Vec<MrVersion>, String> {
    let url = format!("{MODRINTH_BASE}/project/{project_id}/version");
    let loaders: Vec<&str> = if loader == "quilt" {
        vec!["quilt", "fabric"]
    } else {
        vec![loader]
    };
    let loaders_json = serde_json::to_string(&loaders).unwrap_or_else(|_| "[]".to_string());
    let versions_json =
        serde_json::to_string(&vec![game_version]).unwrap_or_else(|_| "[]".to_string());
    let resp = http
        .get(&url)
        .query(&[
            ("loaders", loaders_json.as_str()),
            ("game_versions", versions_json.as_str()),
        ])
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| format!("Modrinth недоступен: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth вернул HTTP {}", resp.status().as_u16()));
    }
    resp.json::<Vec<MrVersion>>()
        .await
        .map_err(|e| format!("Некорректный ответ Modrinth: {e}"))
}

pub fn modpack_loader_label(loader: &str) -> &'static str {
    match loader {
        "fabric" => "Fabric",
        "quilt" => "Quilt",
        "forge" => "Forge",
        "neoforge" => "NeoForge",
        _ => "загрузчик",
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn install_mods(
    http: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    instance_dir: &Path,
    profile_id: &str,
    loader: &str,
    game_version: &str,
    slugs: &[String],
    on_event: &(dyn Fn(ModpackProgressPayload) + Send + Sync),
    on_content_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> ModpackInstallSummary {
    let total = slugs.len();
    let loader = loader.trim().to_lowercase();
    let mut items: Vec<ModpackResultItem> = Vec::new();
    let emit = |index: usize, slug: &str, title: &str, status: &str, message: String, version_id: Option<String>, file_name: Option<String>| {
        on_event(ModpackProgressPayload {
            index,
            total,
            slug: slug.to_string(),
            title: title.to_string(),
            status: status.to_string(),
            message,
            version_id,
            file_name,
        });
    };

    for (idx, raw_slug) in slugs.iter().enumerate() {
        let slug = raw_slug.trim().to_lowercase();
        let Some(entry) = catalog_entry(&slug) else {
            let message = "Мод отсутствует в каталоге Vibauncher — пропущен.".to_string();
            emit(idx, &slug, &slug, "skipped", message.clone(), None, None);
            items.push(ModpackResultItem {
                slug,
                title: entry_title_fallback(raw_slug),
                status: "skipped".to_string(),
                message,
                version_id: None,
                file_name: None,
            });
            continue;
        };
        let title = entry.title.to_string();
        if !loader_supported(entry.loaders, &loader) {
            let message = format!(
                "«{title}» не поддерживает загрузчик {} — пропущен.",
                modpack_loader_label(&loader)
            );
            emit(idx, &slug, &title, "skipped", message.clone(), None, None);
            items.push(ModpackResultItem {
                slug,
                title,
                status: "skipped".to_string(),
                message,
                version_id: None,
                file_name: None,
            });
            continue;
        }

        emit(
            idx,
            &slug,
            &title,
            "resolving",
            "Поиск подходящей версии на Modrinth…".to_string(),
            None,
            None,
        );
        let project = match fetch_project(http, &slug).await {
            Ok(p) => p,
            Err(err) => {
                let message = format!("Не удалось получить данные Modrinth: {err}");
                emit(idx, &slug, &title, "skipped", message.clone(), None, None);
                items.push(ModpackResultItem {
                    slug,
                    title,
                    status: "skipped".to_string(),
                    message,
                    version_id: None,
                    file_name: None,
                });
                continue;
            }
        };
        let display_title = if project.title.trim().is_empty() {
            title.clone()
        } else {
            project.title.trim().to_string()
        };
        let versions = match fetch_versions(http, &project.id, &loader, game_version).await {
            Ok(v) => v,
            Err(err) => {
                let message = format!("Не удалось получить список версий: {err}");
                emit(
                    idx,
                    &slug,
                    &display_title,
                    "skipped",
                    message.clone(),
                    None,
                    None,
                );
                items.push(ModpackResultItem {
                    slug,
                    title: display_title,
                    status: "skipped".to_string(),
                    message,
                    version_id: None,
                    file_name: None,
                });
                continue;
            }
        };
        let Some(version) = pick_version(&versions, &loader, game_version) else {
            let message = format!(
                "Нет версии для Minecraft {game_version} под {} — пропущен.",
                modpack_loader_label(&loader)
            );
            emit(
                idx,
                &slug,
                &display_title,
                "skipped",
                message.clone(),
                None,
                None,
            );
            items.push(ModpackResultItem {
                slug,
                title: display_title,
                status: "skipped".to_string(),
                message,
                version_id: None,
                file_name: None,
            });
            continue;
        };
        let file_name = primary_file(version)
            .map(|f| f.filename.clone())
            .unwrap_or_default();
        let version_id = version.id.clone();
        let version_label = if version.version_number.trim().is_empty() {
            version.name.clone()
        } else {
            version.version_number.clone()
        };
        emit(
            idx,
            &slug,
            &display_title,
            "installing",
            format!("Установка {version_label}…"),
            Some(version_id.clone()),
            Some(file_name.clone()),
        );
        let on_progress_slug = slug.clone();
        let on_progress_title = display_title.clone();
        let on_progress_version = version_id.clone();
        let on_progress_file = file_name.clone();
        let wrapped = |payload: ContentProgressPayload| {
            on_event(ModpackProgressPayload {
                index: idx,
                total,
                slug: on_progress_slug.clone(),
                title: on_progress_title.clone(),
                status: "installing".to_string(),
                message: payload.label.clone(),
                version_id: Some(on_progress_version.clone()),
                file_name: Some(on_progress_file.clone()),
            });
            on_content_progress(payload);
        };
        match content::install_content(
            http,
            game_dir,
            data_dir,
            instance_dir,
            "mod",
            &version_id,
            Some(&display_title),
            &wrapped,
        )
        .await
        {
            Ok(result) => {
                let message = result.message;
                emit(
                    idx,
                    &slug,
                    &display_title,
                    "installed",
                    message.clone(),
                    Some(version_id.clone()),
                    Some(file_name.clone()),
                );
                items.push(ModpackResultItem {
                    slug,
                    title: display_title,
                    status: "installed".to_string(),
                    message,
                    version_id: Some(version_id),
                    file_name: Some(file_name),
                });
            }
            Err(err) => {
                let message = format!("Ошибка установки: {err}");
                emit(
                    idx,
                    &slug,
                    &display_title,
                    "error",
                    message.clone(),
                    Some(version_id.clone()),
                    Some(file_name.clone()),
                );
                items.push(ModpackResultItem {
                    slug,
                    title: display_title,
                    status: "error".to_string(),
                    message,
                    version_id: Some(version_id),
                    file_name: Some(file_name),
                });
            }
        }
    }

    let installed = items.iter().filter(|i| i.status == "installed").count();
    let skipped = items.iter().filter(|i| i.status == "skipped").count();
    let failed = items.iter().filter(|i| i.status == "error").count();
    ModpackInstallSummary {
        profile_id: profile_id.to_string(),
        installed,
        skipped,
        failed,
        items,
    }
}

fn entry_title_fallback(slug: &str) -> String {
    slug.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn hardware_tier_follows_ram_and_gpu() {
        assert_eq!(hardware_tier(4096, 4, false), "low");
        assert_eq!(hardware_tier(8192, 4, false), "mid");
        assert_eq!(hardware_tier(16 * 1024, 8, true), "mid");
        assert_eq!(hardware_tier(32 * 1024, 8, false), "mid");
        assert_eq!(hardware_tier(32 * 1024, 8, true), "high");
        let (min, max) = recommended_ram_mb(16 * 1024);
        assert_eq!((min, max), (1024, 8192));
        let (min, max) = recommended_ram_mb(4096);
        assert_eq!((min, max), (1024, 2048));
        let (_, max) = recommended_ram_mb(64 * 1024);
        assert_eq!(max, 8192);
    }

    #[test]
    fn gpu_heuristic_detects_discrete_and_ignores_integrated() {
        assert!(gpu_is_discrete("NVIDIA GeForce RTX 4060", "NVIDIA"));
        assert!(gpu_is_discrete("AMD Radeon RX 6700 XT", "Advanced Micro Devices, Inc."));
        assert!(!gpu_is_discrete("Intel(R) UHD Graphics 630", "Intel Corporation"));
        assert!(!gpu_is_discrete("Intel(R) Iris(R) Xe Graphics", "Intel Corporation"));
        assert!(!gpu_is_discrete("AMD Radeon(TM) Graphics", "Advanced Micro Devices, Inc."));
        assert!(!gpu_is_discrete("Microsoft Basic Display Adapter", "Microsoft"));
        assert!(!gpu_is_discrete("", ""));
    }

    #[test]
    fn catalog_entries_are_valid_and_unique() {
        let mut seen = HashSet::new();
        for m in CATALOG {
            assert!(!m.slug.trim().is_empty(), "empty slug");
            assert!(seen.insert(m.slug), "duplicate slug {}", m.slug);
            assert!(!m.title.trim().is_empty(), "{} has no title", m.slug);
            assert!(
                m.description.trim().len() >= 10,
                "{} has a short description",
                m.slug
            );
            assert!(CATEGORIES.contains(&m.category), "{} bad category", m.slug);
            assert!(!m.purposes.is_empty(), "{} has no purposes", m.slug);
            assert!(m.purposes.iter().all(|g| PURPOSES.contains(g)));
            assert!(!m.tiers.is_empty());
            assert!(m.tiers.iter().all(|t| TIERS.contains(t)));
            assert!(!m.loaders.is_empty());
            assert!(m.loaders.iter().all(|l| LOADERS.contains(l)));
        }
        for loader in ["fabric", "quilt", "forge", "neoforge"] {
            for tier in TIERS {
                let plan = plan_modpack("solo", tier, loader).unwrap();
                assert!(
                    !plan.is_empty(),
                    "plan for {loader}/{tier} should not be empty"
                );
            }
        }
    }

    #[test]
    fn plan_selection_respects_goal_tier_and_loader() {
        let low = plan_modpack("solo", "low", "fabric").unwrap();
        assert!(low.iter().all(|m| m.category == "performance"));
        assert!(low.iter().any(|m| m.slug == "sodium"));
        assert!(!low.iter().any(|m| m.slug == "iris"));

        let mid = plan_modpack("solo", "mid", "fabric").unwrap();
        assert!(mid.iter().any(|m| m.slug == "item-scroller"));
        assert!(!mid.iter().any(|m| m.category == "visual"));

        let high = plan_modpack("solo", "high", "fabric").unwrap();
        assert!(high.iter().any(|m| m.slug == "iris"));
        assert!(!high.iter().any(|m| m.slug == "embeddium"));

        let forge_high = plan_modpack("build", "high", "forge").unwrap();
        assert!(forge_high.iter().any(|m| m.slug == "embeddium"));
        assert!(forge_high.iter().any(|m| m.slug == "oculus"));
        assert!(!forge_high.iter().any(|m| m.slug == "sodium"));

        let server = plan_modpack("server", "high", "fabric").unwrap();
        assert!(server.iter().all(|m| m.client_only));
        assert!(!server.iter().any(|m| m.slug == "lithium"));
        assert!(!server.iter().any(|m| m.category == "visual"));

        assert!(plan_modpack("unknown", "low", "fabric").is_err());
        assert!(plan_modpack("solo", "ultra", "fabric").is_err());
        assert!(plan_modpack("solo", "low", "optifine").is_err());
    }

    #[test]
    fn pick_version_prefers_release_and_matches_loader_and_mc() {
        let mk = |id: &str, rt: &str, loaders: &[&str], gv: &[&str], file: &str| MrVersion {
            id: id.to_string(),
            project_id: "p".to_string(),
            name: id.to_string(),
            version_number: "1.0".to_string(),
            release_type: rt.to_string(),
            date_published: String::new(),
            loaders: loaders.iter().map(|s| s.to_string()).collect(),
            game_versions: gv.iter().map(|s| s.to_string()).collect(),
            files: vec![MrFile {
                filename: file.to_string(),
                primary: true,
                size: 10,
            }],
        };
        let versions = vec![
            mk("beta", "beta", &["fabric"], &["1.20.1"], "a.jar"),
            mk("wrong-mc", "release", &["fabric"], &["1.20.4"], "b.jar"),
            mk("rel", "release", &["fabric"], &["1.20.1"], "c.jar"),
        ];
        assert_eq!(pick_version(&versions, "fabric", "1.20.1").unwrap().id, "rel");
        assert_eq!(pick_version(&versions, "quilt", "1.20.1").unwrap().id, "rel");
        assert!(pick_version(&versions, "forge", "1.20.1").is_none());
        let only_beta = versions[..1].to_vec();
        assert_eq!(pick_version(&only_beta, "fabric", "1.20.1").unwrap().id, "beta");
        let bad_file = vec![mk("zip", "release", &["fabric"], &["1.20.1"], "d.zip")];
        assert!(pick_version(&bad_file, "fabric", "1.20.1").is_none());
    }
}
