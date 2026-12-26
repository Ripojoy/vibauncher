//! Stage 9 (v0.11.0): hardware detection and curated optimized modpack builder.

use std::path::Path;
use std::sync::OnceLock;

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
    if total_ram_mb > 16 * 1024 && discrete_gpu && cpu_cores >= 6 {
        "high"
    } else if total_ram_mb >= 8 * 1024 && cpu_cores >= 4 {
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

/// Turns raw CPU identification strings into a short human-friendly name.
/// Returns `None` for technical identifiers such as
/// `Intel64 Family 6 Model 60 Stepping 3, GenuineIntel`.
pub fn normalize_cpu_name(raw: &str) -> Option<String> {
    let mut text = raw.trim().replace('\0', " ");
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("family ")
        || lower.contains("stepping")
        || lower.contains("genuineintel")
        || lower.contains("authenticamd")
        || lower == "unknown"
        || lower.starts_with("armv")
    {
        return None;
    }
    for token in ["(R)", "(r)", "(TM)", "(tm)", " CPU", " Processor"] {
        text = text.replace(token, "");
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.trim_matches(|c: char| c == ',' || c == '@' || c.is_whitespace());
    if text.is_empty() {
        return None;
    }
    Some(text.to_string())
}

#[cfg(windows)]
fn detect_cpu_model() -> String {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let ps = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "(Get-CimInstance Win32_Processor | Select-Object -First 1 -ExpandProperty Name)",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            if let Ok(out) = ps {
                if let Some(name) = normalize_cpu_name(&String::from_utf8_lossy(&out.stdout)) {
                    return name;
                }
            }
            let reg = Command::new("reg")
                .args([
                    "query",
                    r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                    "/v",
                    "ProcessorNameString",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            if let Ok(out) = reg {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(value) = text.lines().find_map(|line| {
                    let idx = line.find("ProcessorNameString")?;
                    Some(line[idx + "ProcessorNameString".len()..].trim())
                }) {
                    if let Some(name) = normalize_cpu_name(value) {
                        return name;
                    }
                }
            }
            "Процессор".to_string()
        })
        .clone()
}

#[cfg(not(windows))]
fn detect_cpu_model() -> String {
    "Процессор".to_string()
}

pub fn detect_system_specs() -> SystemSpecs {
    let total_bytes = crate::system_total_memory_bytes().unwrap_or(0);
    let total_ram_mb = total_bytes / (1024 * 1024);
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1);
    let cpu_model = detect_cpu_model();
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
    /// Short human-readable explanation why this mod is picked by auto-build.
    pub reason: &'static str,
    /// Alternative mods sharing a family (only the highest-priority one is planned).
    pub family: &'static str,
}

pub const PURPOSES: &[&str] = &[
    "solo",
    "server",
    "build",
    "adventure",
    "pvp",
    "universal",
];
pub const TIERS: &[&str] = &["low", "mid", "high"];
pub const LOADERS: &[&str] = &["fabric", "quilt", "forge", "neoforge"];

const ALL_PURPOSES: &[&str] = &["solo", "server", "build", "adventure", "pvp"];
const ALL_TIERS: &[&str] = &["low", "mid", "high"];
const MID_HIGH: &[&str] = &["mid", "high"];
const HIGH: &[&str] = &["high"];
const FABRIC_LOADERS: &[&str] = &["fabric", "quilt"];
const FORGE_LOADERS: &[&str] = &["forge", "neoforge"];
const FABRIC_NEOFORGE: &[&str] = &["fabric", "quilt", "neoforge"];
const FABRIC_FORGE: &[&str] = &["fabric", "quilt", "forge"];
const ALL_LOADERS: &[&str] = &["fabric", "quilt", "forge", "neoforge"];

macro_rules! cat {
    ($slug:expr, $title:expr, $desc:expr, $category:expr, $purposes:expr, $tiers:expr, $loaders:expr, $client:expr, $rec:expr, $prio:expr, $family:expr, $reason:expr) => {
        CatalogMod {
            slug: $slug,
            title: $title,
            description: $desc,
            category: $category,
            purposes: $purposes,
            tiers: $tiers,
            loaders: $loaders,
            client_only: $client,
            recommended: $rec,
            priority: $prio,
            reason: $reason,
            family: $family,
        }
    };
}

/// Curated, loader-aware optimized mod catalog (Stage 10 expanded to 55+ mods).
/// Slugs are validated against Modrinth; helper libraries are resolved as
/// dependencies automatically and aren't listed here.
pub const CATALOG: &[CatalogMod] = &[
    // --- Performance -------------------------------------------------------
    cat!("sodium", "Sodium", "Оптимизация рендера: выше FPS и плавнее картинка даже на слабых ПК.", "performance", ALL_PURPOSES, ALL_TIERS, FABRIC_LOADERS, true, true, 100, "renderer", "Больше FPS на слабом ПК"),
    cat!("embeddium", "Embeddium", "Оптимизация рендера для Forge и NeoForge — аналог Sodium.", "performance", ALL_PURPOSES, ALL_TIERS, FORGE_LOADERS, true, true, 100, "renderer", "Рендер-оптимизация для Forge/NeoForge"),
    cat!("chloride", "Chloride", "Дополнительный рендер-оптимизатор для Fabric, Forge и NeoForge.", "performance", ALL_PURPOSES, ALL_TIERS, &["fabric", "forge", "neoforge"], true, false, 70, "renderer", "Запасной рендер-оптимизатор"),
    cat!("lithium", "Lithium", "Оптимизация игровой логики и физики: меньше нагрузки на процессор.", "performance", &["solo", "build", "adventure", "pvp"], ALL_TIERS, FABRIC_NEOFORGE, false, true, 95, "logic", "Меньше нагрузка на процессор"),
    cat!("radium", "Radium", "Оптимизация игровой логики для Forge (порт Lithium).", "performance", &["solo", "build", "adventure", "pvp"], ALL_TIERS, &["forge"], false, true, 95, "logic", "Аналог Lithium для Forge"),
    cat!("ferrite-core", "FerriteCore", "Снижает потребление ОЗУ за счёт оптимизации структур данных.", "performance", ALL_PURPOSES, ALL_TIERS, ALL_LOADERS, true, true, 90, "memory", "Экономит оперативную память"),
    cat!("immediatelyfast", "ImmediatelyFast", "Ускоряет отрисовку интерфейса, текста и сущностей.", "performance", ALL_PURPOSES, ALL_TIERS, ALL_LOADERS, true, true, 88, "ui_render", "Быстрее интерфейс и HUD"),
    cat!("entityculling", "Entity Culling", "Не отрисовывает невидимые сущности и блок-сущности — меньше нагрузка.", "performance", ALL_PURPOSES, ALL_TIERS, ALL_LOADERS, true, true, 86, "entity_culling", "Меньше лишней отрисовки"),
    cat!("modernfix", "ModernFix", "Динамическая оптимизация загрузки и памяти, ускоряет старт сборки.", "performance", &["solo", "build", "adventure", "pvp"], ALL_TIERS, ALL_LOADERS, false, true, 84, "startup", "Быстрее загрузка и меньше памяти"),
    cat!("sodium-extra", "Sodium Extra", "Дополнительные настройки графики для Sodium: туман, частицы, анимации.", "performance", ALL_PURPOSES, MID_HIGH, FABRIC_LOADERS, true, true, 82, "renderer_extras", "Тонкая настройка графики Sodium"),
    cat!("reeses-sodium-options", "Reese's Sodium Options", "Удобное меню настроек Sodium вместо стандартных ползунков.", "performance", &["solo", "build", "adventure", "pvp"], MID_HIGH, FABRIC_NEOFORGE, true, false, 80, "renderer_options", "Удобные настройки Sodium"),
    cat!("embeddium-plus", "Embeddium Plus", "Дополнительные настройки графики и производительности для Embeddium.", "performance", &["solo", "build", "adventure"], MID_HIGH, &["forge"], true, false, 78, "renderer_extras", "Больше настроек Embeddium"),
    cat!("c2me-fabric", "C2ME", "Ускоряет генерацию и загрузку чанков, снижая нагрузку на процессор.", "performance", &["solo", "build", "adventure", "pvp"], ALL_TIERS, &["fabric"], false, true, 76, "chunk", "Ускоряет генерацию чанков"),
    cat!("krypton", "Krypton", "Оптимизация сетевого стека: меньше задержек и нагрузки в мультиплеере.", "performance", &["solo", "build", "adventure", "pvp"], MID_HIGH, &["fabric"], true, false, 74, "network", "Стабильная сеть и меньше лагов"),
    cat!("dynamic-fps", "Dynamic FPS", "Снижает частоту кадров и нагрузку, когда окно игры не активно.", "performance", ALL_PURPOSES, ALL_TIERS, ALL_LOADERS, true, true, 73, "fps_idle", "Экономит ресурсы в фоне"),
    cat!("clumps", "Clumps", "Объединяет шарики опыта в один, снижая нагрузку на физику и рендер.", "performance", ALL_PURPOSES, ALL_TIERS, ALL_LOADERS, false, false, 71, "xp", "Объединяет шарики опыта"),
    cat!("moreculling", "More Culling", "Скрывает невидимые грани блоков и ускоряет отрисовку мира.", "performance", &["solo", "build", "adventure", "pvp"], MID_HIGH, &["fabric", "quilt", "neoforge"], true, true, 69, "block_culling", "Убирает невидимые грани блоков"),
    cat!("ebe", "Enhanced Block Entities", "Ускоряет сундуки, таблички и другие блок-сущности через запечённые модели.", "performance", &["solo", "build", "adventure"], MID_HIGH, FABRIC_LOADERS, true, false, 67, "block_entities", "Ускоряет сундуки и таблички"),
    cat!("indium", "Indium", "Слой совместимости для Fabric-рендера и модов, использующих Sodium API.", "performance", ALL_PURPOSES, MID_HIGH, FABRIC_LOADERS, true, false, 65, "renderer_compat", "Совместимость Fabric-рендера"),
    cat!("threadtweak", "ThreadTweak", "Гибкая настройка приоритетов и потоков, снижающая микролаги.", "performance", &["solo", "build", "adventure", "pvp"], MID_HIGH, FABRIC_LOADERS, false, false, 63, "threads", "Настройка потоков процессора"),
    cat!("badoptimizations", "BadOptimizations", "Набор небольших оптимизаций без заметной потери качества картинки.", "performance", ALL_PURPOSES, ALL_TIERS, ALL_LOADERS, true, false, 61, "micro_opt", "Небольшие оптимизации без потери качества"),
    cat!("memoryleakfix", "Memory Leak Fix", "Исправляет известные утечки памяти в коде Minecraft.", "performance", ALL_PURPOSES, ALL_TIERS, FABRIC_FORGE, false, false, 59, "memory_fix", "Чинит утечки памяти"),
    cat!("debugify", "Debugify", "Исправляет множество небольших багов ванильной игры.", "performance", &["solo", "build", "adventure"], MID_HIGH, FABRIC_FORGE, true, false, 57, "bugfix", "Исправляет мелкие баги Minecraft"),
    cat!("fastquit", "FastQuit", "Позволяет мгновенно выходить в меню без долгого сохранения.", "performance", &["solo", "build", "adventure"], MID_HIGH, FABRIC_LOADERS, true, false, 55, "quit", "Мгновенный выход в меню"),
    cat!("smooth-boot", "Smooth Boot", "Ускоряет и стабилизирует запуск игры, распределяя загрузку.", "performance", ALL_PURPOSES, MID_HIGH, ALL_LOADERS, false, false, 54, "boot", "Быстрее и плавнее старт"),
    cat!("canary", "Canary", "Оптимизация игровой логики и памяти для Forge.", "performance", &["solo", "build", "adventure", "pvp"], MID_HIGH, &["forge"], false, false, 53, "logic_alt", "Оптимизация логики для Forge"),
    cat!("pluto", "Pluto", "Оптимизация памяти и сущностей для Forge.", "performance", &["solo", "build", "adventure"], MID_HIGH, &["forge"], true, false, 52, "memory_alt", "Оптимизация памяти для Forge"),
    cat!("saturn", "Saturn", "Снижает потребление оперативной памяти на Forge и NeoForge.", "performance", ALL_PURPOSES, MID_HIGH, FORGE_LOADERS, true, false, 51, "memory_alt2", "Экономит ОЗУ на Forge/NeoForge"),

    // --- Utilities ---------------------------------------------------------
    cat!("modmenu", "Mod Menu", "Удобный список модов и доступ к их настройкам.", "utility", &["solo", "build", "adventure"], MID_HIGH, FABRIC_LOADERS, true, true, 72, "", "Удобный список и настройки модов"),
    cat!("appleskin", "AppleSkin", "Показывает сытость и насыщение еды в интерфейсе.", "utility", ALL_PURPOSES, MID_HIGH, ALL_LOADERS, true, true, 68, "", "Сытость и насыщение еды"),
    cat!("jade", "Jade", "Подсказка о блоке или сущности под прицелом.", "utility", ALL_PURPOSES, MID_HIGH, ALL_LOADERS, true, true, 66, "", "Подсказки о блоках и сущностях"),
    cat!("betterf3", "BetterF3", "Более информативный и настраиваемый экран отладки F3.", "utility", &["solo", "build", "adventure", "pvp"], MID_HIGH, ALL_LOADERS, true, false, 55, "", "Понятный экран отладки F3"),
    cat!("item-scroller", "Item Scroller", "Массовое перемещение предметов и удобный крафт.", "utility", &["solo", "build", "adventure"], MID_HIGH, FABRIC_LOADERS, true, false, 52, "inventory_mouse", "Массовое перемещение предметов"),
    cat!("mouse-tweaks", "Mouse Tweaks", "Удобные жесты мышью в инвентаре и крафте.", "utility", &["solo", "build", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 50, "inventory_mouse", "Удобные жесты мышью в инвентаре"),
    cat!("inventory-profiles-next", "Inventory Profiles Next", "Сортировка инвентаря и автоматическое управление предметами.", "utility", &["solo", "build", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 50, "", "Сортировка инвентаря"),
    cat!("zoomify", "Zoomify", "Плавное приближение камеры по отдельной клавише.", "utility", &["solo", "build", "adventure", "pvp"], MID_HIGH, ALL_LOADERS, true, false, 48, "", "Плавное приближение камеры"),
    cat!("emi", "EMI", "Быстрый поиск рецептов и предметов в интерфейсе.", "utility", &["solo", "build", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 62, "recipe_viewer", "Поиск рецептов и предметов"),
    cat!("jei", "Just Enough Items", "Классический просмотр рецептов и предметов.", "utility", &["solo", "build", "adventure"], MID_HIGH, &["fabric", "quilt", "forge", "neoforge"], true, false, 58, "recipe_viewer", "Классический просмотр рецептов"),
    cat!("xaeros-minimap", "Xaero's Minimap", "Мини-карта, метки и координаты во время игры.", "utility", &["solo", "build", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 60, "minimap", "Мини-карта и метки"),
    cat!("journeymap", "JourneyMap", "Подробная карта мира с ведением исследований.", "utility", &["solo", "build", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 53, "minimap", "Подробная карта мира"),
    cat!("xaeros-world-map", "Xaero's World Map", "Полноэкранная карта мира с удобными метками.", "utility", &["solo", "build", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 56, "worldmap", "Полноэкранная карта мира"),
    cat!("controlling", "Controlling", "Поиск и назначение клавиш в настройках управления.", "utility", &["solo", "build", "adventure", "pvp"], MID_HIGH, ALL_LOADERS, true, false, 46, "", "Поиск и назначение клавиш"),
    cat!("searchables", "Searchables", "Поиск по меню и настройкам модов.", "utility", &["solo", "build", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 44, "", "Поиск по настройкам и меню"),
    cat!("ping-wheel", "Ping Wheel", "Быстрые сигналы и метки для друзей в мультиплеере.", "utility", &["server", "solo", "adventure"], MID_HIGH, ALL_LOADERS, true, false, 42, "", "Быстрые сигналы в мультиплеере"),
    cat!("no-telemetry", "No Telemetry", "Отключает сбор телеметрии Mojang и лишние отчёты.", "utility", ALL_PURPOSES, MID_HIGH, ALL_LOADERS, true, false, 40, "", "Отключает телеметрию Mojang"),

    // --- Visual (high-tier / optional) ------------------------------------
    cat!("iris", "Iris Shaders", "Поддержка шейдеров для Sodium — красивее освещение и вода.", "visual", &["solo", "build", "adventure"], HIGH, FABRIC_NEOFORGE, true, false, 44, "shaders", "Шейдеры и красивое освещение"),
    cat!("oculus", "Oculus", "Поддержка шейдеров для Embeddium на Forge и NeoForge.", "visual", &["solo", "build", "adventure"], HIGH, FORGE_LOADERS, true, false, 44, "shaders", "Шейдеры для Embeddium"),
    cat!("continuity", "Continuity", "Соединённые текстуры (CTM) без OptiFine.", "visual", &["solo", "build", "adventure"], HIGH, ALL_LOADERS, true, false, 42, "", "Соединённые текстуры CTM"),
    cat!("lambdynamiclights", "LambDynamicLights", "Динамическое освещение от факела или светящихся предметов в руке.", "visual", &["solo", "build", "adventure"], HIGH, FABRIC_NEOFORGE, true, false, 40, "dynamic_lights", "Динамическое освещение"),
    cat!("sodium-dynamic-lights", "Sodium Dynamic Lights", "Динамический свет для сборок на Sodium и Embeddium.", "visual", &["solo", "build", "adventure"], HIGH, &["fabric", "quilt", "forge", "neoforge"], true, false, 39, "dynamic_lights", "Динамический свет для Sodium"),
    cat!("falling-leaves", "Falling Leaves", "Красиво падающие листья и частицы для атмосферы.", "visual", &["solo", "build", "adventure"], HIGH, FORGE_LOADERS, true, false, 38, "", "Атмосферные падающие листья"),
    cat!("3dskinlayers", "3D Skin Layers", "Объёмные слои скина: шляпы, куртки и рукава выглядят объёмнее.", "visual", &["solo", "build", "adventure"], HIGH, ALL_LOADERS, true, false, 36, "", "Объёмные слои скина"),
    cat!("distanthorizons", "Distant Horizons", "Дальняя прорисовка мира без сильной нагрузки на FPS.", "visual", &["solo", "build", "adventure"], HIGH, &["fabric", "forge", "neoforge"], true, false, 34, "", "Дальняя прорисовка мира"),
    cat!("animatica", "Animatica", "Поддержка анимированных текстур из ресурспаков.", "visual", &["solo", "build", "adventure"], HIGH, FABRIC_LOADERS, true, false, 33, "", "Анимированные текстуры"),
    cat!("entitytexturefeatures", "Entity Texture Features", "Случайные и эмоциональные текстуры сущностей как в OptiFine.", "visual", &["solo", "build", "adventure"], HIGH, ALL_LOADERS, true, false, 32, "", "Вариации сущностей как в OptiFine"),
    cat!("polytone", "Polytone", "Цвета, свечение и анимации из ресурспаков.", "visual", &["solo", "build", "adventure"], HIGH, &["fabric", "quilt", "forge", "neoforge"], true, false, 31, "", "Цвета и свечение из ресурспаков"),
    cat!("sound-physics-remastered", "Sound Physics Remastered", "Объёмный и реалистичный звук с эхом и затуханием.", "visual", &["solo", "build", "adventure"], HIGH, ALL_LOADERS, true, false, 30, "", "Объёмный реалистичный звук"),
    cat!("presence-footsteps", "Presence Footsteps", "Разные звуки шагов в зависимости от поверхности.", "visual", &["solo", "build", "adventure"], HIGH, FABRIC_LOADERS, true, false, 29, "", "Реалистичные звуки шагов"),
    cat!("cit-resewn", "CIT Resewn", "Поддержка предметов и брони из ресурспаков (CIT).", "visual", &["solo", "build", "adventure"], HIGH, FABRIC_LOADERS, true, false, 28, "", "Предметы и броня из ресурспаков"),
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

pub fn plan_modpack_for_hardware(
    goal: &str,
    tier: &str,
    loader: &str,
    total_ram_mb: Option<u64>,
    cpu_cores: Option<u32>,
    gpu_discrete: Option<bool>,
) -> Result<Vec<CatalogMod>, String> {
    let goal = goal.trim().to_lowercase();
    let mut tier = tier.trim().to_lowercase();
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

    // Hardware-aware constraints. Tier is the baseline, but real RAM, CPU
    // cores and the GPU type can lower it (never raise it above the user's
    // chosen tier).
    if total_ram_mb.is_some_and(|ram| ram < 8 * 1024)
        || cpu_cores.is_some_and(|cores| cores <= 2)
    {
        tier = "low".to_string();
    } else if tier == "high"
        && (total_ram_mb.is_some_and(|ram| ram < 12 * 1024)
            || cpu_cores.is_some_and(|cores| cores < 4)
            || gpu_discrete == Some(false))
    {
        tier = "mid".to_string();
    }
    let visual_allowed = tier == "high"
        && gpu_discrete != Some(false)
        && total_ram_mb.map_or(true, |ram| ram >= 12 * 1024);

    let mut mods: Vec<CatalogMod> = CATALOG
        .iter()
        .filter(|m| loader_supported(m.loaders, &loader))
        .filter(|m| {
            if goal == "universal" {
                // Universal: client-only mods that can be used both in solo and
                // on servers without anything server-side installed.
                m.client_only
                    && (m.purposes.contains(&"solo") || m.purposes.contains(&"server"))
            } else {
                m.purposes.contains(&goal.as_str())
            }
        })
        .filter(|m| m.tiers.contains(&tier.as_str()))
        .filter(|m| {
            let category_ok = match tier.as_str() {
                "low" => m.category == "performance",
                "mid" => m.category != "visual",
                _ => visual_allowed || m.category != "visual",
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
    // Drop conflicting alternatives: only the highest-priority entry per
    // non-empty family survives (e.g. Sodium vs Embeddium vs Chloride).
    let mut seen_families = std::collections::HashSet::new();
    mods.retain(|m| m.family.is_empty() || seen_families.insert(m.family));
    Ok(mods)
}

pub fn plan_modpack(goal: &str, tier: &str, loader: &str) -> Result<Vec<CatalogMod>, String> {
    plan_modpack_for_hardware(goal, tier, loader, None, None, None)
}

/// Read-only audit of a ready-made pack: lists performance optimizers from
/// the universal plan that are missing for this loader/hardware. It never
/// touches pack files, configs or options.
pub fn audit_optimizations(
    instance_dir: &Path,
    profile_id: &str,
    loader: &str,
    game_version: &str,
    tier: &str,
    total_ram_mb: Option<u64>,
    cpu_cores: Option<u32>,
    gpu_discrete: Option<bool>,
) -> Result<OptimizationAudit, String> {
    let plan = crate::modpack::plan_modpack_for_hardware(
        "universal",
        tier,
        loader,
        total_ram_mb,
        cpu_cores,
        gpu_discrete,
    )?;
    let (ids, file_titles) = crate::compat::active_mod_ids(instance_dir);
    let optimizers: Vec<CatalogMod> = plan
        .into_iter()
        .filter(|m| m.category == "performance")
        .collect();
    let mut installed_optimizers: Vec<String> = Vec::new();
    let mut missing: Vec<CatalogMod> = Vec::new();
    for m in optimizers {
        let canon = crate::compat::canonical_mod_id(m.slug);
        let slug_lower = m.slug.to_lowercase();
        let title_lower = m.title.to_lowercase();
        let installed = ids.contains(&canon)
            || file_titles.iter().any(|f| {
                f.contains(&slug_lower)
                    || f.contains(&title_lower.replace(' ', "-"))
                    || f.contains(&title_lower.replace(' ', ""))
            });
        if installed {
            installed_optimizers.push(m.title.to_string());
        } else {
            missing.push(m);
        }
    }
    let all_mods = file_titles.len();
    Ok(OptimizationAudit {
        profile_id: profile_id.to_string(),
        loader: loader.trim().to_lowercase(),
        game_version: game_version.to_string(),
        total_mods: all_mods,
        installed_optimizers,
        missing,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptimizationAudit {
    pub profile_id: String,
    pub loader: String,
    pub game_version: String,
    pub total_mods: usize,
    pub installed_optimizers: Vec<String>,
    /// Compatible optimizers that are not installed; only these should be offered.
    pub missing: Vec<CatalogMod>,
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

#[derive(Debug, Clone, Deserialize, Default)]
pub struct MrDependency {
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub dependency_type: String,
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
    #[serde(default)]
    pub dependencies: Vec<MrDependency>,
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

async fn fetch_version_exact(
    http: &reqwest::Client,
    version_id: &str,
) -> Result<MrVersion, String> {
    let url = format!("{MODRINTH_BASE}/version/{version_id}");
    let resp = http
        .get(&url)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("Modrinth недоступен: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth вернул HTTP {}", resp.status().as_u16()));
    }
    resp.json::<MrVersion>()
        .await
        .map_err(|e| format!("Некорректный ответ Modrinth: {e}"))
}

#[derive(Debug, Deserialize)]
struct MrSearchHit {
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Deserialize)]
struct MrSearchResponse {
    #[serde(default)]
    hits: Vec<MrSearchHit>,
}

fn dependency_alias(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    match lower.as_str() {
        "fabric_api" => "fabric-api".to_string(),
        "fabric-api" => "fabric-api".to_string(),
        "cloth_config" | "clothconfig" | "cloth-config2" => "cloth-config".to_string(),
        "architectury" => "architectury-api".to_string(),
        "mod_menu" => "modmenu".to_string(),
        "quilted_fabric_api" => "fabric-api".to_string(),
        _ => lower.replace('_', "-"),
    }
}

async fn search_project_ref(http: &reqwest::Client, query: &str) -> Result<String, String> {
    let url = format!("{MODRINTH_BASE}/search");
    let resp = http
        .get(&url)
        .query(&[("query", query), ("limit", "5")])
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("Modrinth недоступен: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth вернул HTTP {}", resp.status().as_u16()));
    }
    let data = resp
        .json::<MrSearchResponse>()
        .await
        .map_err(|e| format!("Некорректный ответ Modrinth: {e}"))?;
    let needle = query.trim().to_lowercase().replace('_', "-");
    let best = data.hits.iter().find(|h| {
        h.slug.trim().to_lowercase().replace('_', "-") == needle
            || h.title.trim().to_lowercase() == query.trim().to_lowercase()
    });
    best.map(|h| {
        if !h.project_id.is_empty() {
            h.project_id.clone()
        } else {
            h.slug.clone()
        }
    })
    .filter(|s| !s.trim().is_empty())
    .ok_or_else(|| format!("Мод «{query}» не найден на Modrinth."))
}

/// Resolves a local mod id (or slug/project id) to a Modrinth project id.
pub async fn resolve_project_ref(
    http: &reqwest::Client,
    mod_id: &str,
) -> Result<String, String> {
    let raw = mod_id.trim();
    if raw.is_empty() {
        return Err("Не указан идентификатор мода.".to_string());
    }
    let mut candidates: Vec<String> = vec![raw.to_lowercase()];
    let alias = dependency_alias(raw);
    if !candidates.contains(&alias) {
        candidates.push(alias);
    }
    for c in &candidates {
        if let Ok(project) = fetch_project(http, c).await {
            if !project.id.trim().is_empty() {
                return Ok(project.id);
            }
        }
    }
    let found = search_project_ref(http, raw).await?;
    Ok(found)
}

fn is_builtin_dep_id(id: &str) -> bool {
    matches!(
        id.trim().to_lowercase().as_str(),
        "minecraft"
            | "fabric-loader"
            | "fabricloader"
            | "quilt-loader"
            | "quilt_loader"
            | "forge"
            | "neoforge"
            | "java"
            | "fabric"
    )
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

fn version_compatible(version: &MrVersion, loader: &str, game_version: &str) -> bool {
    version.game_versions.iter().any(|g| g == game_version)
        && version_loader_matches(version, loader)
        && primary_file(version).is_some()
}

#[allow(clippy::too_many_arguments)]
async fn install_project_recursive(
    http: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    instance_dir: &Path,
    loader: &str,
    game_version: &str,
    project_ref: &str,
    slug: &str,
    fallback_title: &str,
    preferred_version_id: Option<&str>,
    depth: u8,
    idx: usize,
    total: &mut usize,
    started: &mut usize,
    visited: &mut std::collections::HashSet<String>,
    dep_budget: &mut usize,
    on_event: &(dyn Fn(ModpackProgressPayload) + Send + Sync),
    on_content_progress: &(dyn Fn(ContentProgressPayload) + Send + Sync),
) -> Vec<ModpackResultItem> {
    let slug_owned = slug.to_string();
    let base_title = if fallback_title.trim().is_empty() {
        slug_owned.clone()
    } else {
        fallback_title.trim().to_string()
    };
    macro_rules! emit {
        ($title:expr, $status:expr, $message:expr, $vid:expr, $file:expr) => {
            on_event(ModpackProgressPayload {
                index: idx,
                total: *total,
                slug: slug_owned.clone(),
                title: $title.to_string(),
                status: $status.to_string(),
                message: $message,
                version_id: $vid,
                file_name: $file,
            })
        };
    }
    macro_rules! finish_early {
        ($title:expr, $status:expr, $message:expr) => {{
            let message: String = $message;
            emit!($title, $status, message.clone(), None, None);
            return vec![ModpackResultItem {
                slug: slug_owned.clone(),
                title: $title.to_string(),
                status: $status.to_string(),
                message,
                version_id: None,
                file_name: None,
            }];
        }};
    }

    let key = project_ref.trim().to_lowercase();
    if !visited.insert(key.clone()) {
        finish_early!(
            base_title,
            "skipped",
            "Уже запланирован или установлен как зависимость.".to_string()
        );
    }

    emit!(
        base_title,
        "resolving",
        "Поиск подходящей версии на Modrinth…".to_string(),
        None,
        None
    );

    let project = match fetch_project(http, project_ref).await {
        Ok(p) => p,
        Err(err) => {
            finish_early!(
                base_title,
                "skipped",
                format!("Не удалось получить данные Modrinth: {err}")
            );
        }
    };
    let display_title = if project.title.trim().is_empty() {
        base_title.clone()
    } else {
        project.title.trim().to_string()
    };
    let project_key = project.id.trim().to_lowercase();
    if !project_key.is_empty() && project_key != key && !visited.insert(project_key) {
        finish_early!(
            display_title,
            "skipped",
            "Этот мод уже установлен как зависимость.".to_string()
        );
    }

    let mut chosen: Option<MrVersion> = None;
    if let Some(vid) = preferred_version_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(exact) = fetch_version_exact(http, vid).await {
            if version_compatible(&exact, loader, game_version) {
                chosen = Some(exact);
            }
        }
    }
    if chosen.is_none() {
        match fetch_versions(http, &project.id, loader, game_version).await {
            Ok(versions) => {
                chosen = pick_version(&versions, loader, game_version).cloned();
            }
            Err(err) => {
                finish_early!(
                    display_title,
                    "skipped",
                    format!("Не удалось получить список версий: {err}")
                );
            }
        }
    }
    let Some(version) = chosen else {
        finish_early!(
            display_title,
            "skipped",
            format!(
                "Нет версии для Minecraft {game_version} под {} — пропущен.",
                modpack_loader_label(loader)
            )
        );
    };

    let file_name = primary_file(&version)
        .map(|f| f.filename.clone())
        .unwrap_or_default();
    let version_id = version.id.clone();
    let version_label = if version.version_number.trim().is_empty() {
        version.name.clone()
    } else {
        version.version_number.clone()
    };
    emit!(
        display_title,
        "installing",
        format!("Установка {version_label}…"),
        Some(version_id.clone()),
        Some(file_name.clone())
    );

    let total_now = *total;
    let on_progress_slug = slug_owned.clone();
    let on_progress_title = display_title.clone();
    let on_progress_version = version_id.clone();
    let on_progress_file = file_name.clone();
    let wrapped = |payload: ContentProgressPayload| {
        on_event(ModpackProgressPayload {
            index: idx,
            total: total_now,
            slug: on_progress_slug.clone(),
            title: on_progress_title.clone(),
            status: "installing".to_string(),
            message: payload.label.clone(),
            version_id: Some(on_progress_version.clone()),
            file_name: Some(on_progress_file.clone()),
        });
        on_content_progress(payload);
    };

    let (installed_ok, result_item) = match content::install_content(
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
            emit!(
                display_title,
                "installed",
                message.clone(),
                Some(version_id.clone()),
                Some(file_name.clone())
            );
            (
                true,
                ModpackResultItem {
                    slug: slug_owned.clone(),
                    title: display_title.clone(),
                    status: "installed".to_string(),
                    message,
                    version_id: Some(version_id.clone()),
                    file_name: Some(file_name.clone()),
                },
            )
        }
        Err(err) => {
            let message = format!("Ошибка установки: {err}");
            emit!(
                display_title,
                "error",
                message.clone(),
                Some(version_id.clone()),
                Some(file_name.clone())
            );
            (
                false,
                ModpackResultItem {
                    slug: slug_owned.clone(),
                    title: display_title.clone(),
                    status: "error".to_string(),
                    message,
                    version_id: Some(version_id.clone()),
                    file_name: Some(file_name.clone()),
                },
            )
        }
    };

    let mut results = vec![result_item];
    if !installed_ok || depth >= 6 {
        return results;
    }

    for dep in &version.dependencies {
        if !dep.dependency_type.eq_ignore_ascii_case("required") {
            continue;
        }
        if *dep_budget == 0 {
            break;
        }
        let mut dep_ref: Option<String> = dep
            .project_id
            .as_ref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !is_builtin_dep_id(s));
        if dep_ref.is_none() {
            if let Some(vid) = dep
                .version_id
                .as_ref()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                if let Ok(dep_version) = fetch_version_exact(http, vid).await {
                    let pid = dep_version.project_id.trim();
                    if !pid.is_empty() && !is_builtin_dep_id(pid) {
                        dep_ref = Some(pid.to_string());
                    }
                }
            }
        }
        let Some(dep_ref) = dep_ref else {
            continue;
        };
        if visited.contains(&dep_ref.to_lowercase()) {
            continue;
        }
        *dep_budget -= 1;
        *total += 1;
        let didx = *started;
        *started += 1;
        if *started > *total {
            *total = *started;
        }
        let dep_items = Box::pin(install_project_recursive(
            http,
            game_dir,
            data_dir,
            instance_dir,
            loader,
            game_version,
            &dep_ref,
            &dep_ref,
            &dep_ref,
            dep.version_id.as_deref(),
            depth + 1,
            didx,
            total,
            started,
            visited,
            dep_budget,
            on_event,
            on_content_progress,
        ))
        .await;
        results.extend(dep_items);
    }
    results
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
    let loader = loader.trim().to_lowercase();
    let mut total = slugs.len();
    let mut started = 0usize;
    let mut items: Vec<ModpackResultItem> = Vec::new();
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut dep_budget = 48usize;

    for raw_slug in slugs {
        let slug = raw_slug.trim().to_lowercase();
        let idx = started;
        started += 1;
        if started > total {
            total = started;
        }
        let Some(entry) = catalog_entry(&slug) else {
            let message = "Мод отсутствует в каталоге Vibauncher — пропущен.".to_string();
            let title = entry_title_fallback(raw_slug);
            on_event(ModpackProgressPayload {
                index: idx,
                total,
                slug: slug.clone(),
                title: title.clone(),
                status: "skipped".to_string(),
                message: message.clone(),
                version_id: None,
                file_name: None,
            });
            items.push(ModpackResultItem {
                slug,
                title,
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
            on_event(ModpackProgressPayload {
                index: idx,
                total,
                slug: slug.clone(),
                title: title.clone(),
                status: "skipped".to_string(),
                message: message.clone(),
                version_id: None,
                file_name: None,
            });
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
        let installed = Box::pin(install_project_recursive(
            http,
            game_dir,
            data_dir,
            instance_dir,
            &loader,
            game_version,
            &slug,
            &slug,
            &title,
            None,
            0,
            idx,
            &mut total,
            &mut started,
            &mut visited,
            &mut dep_budget,
            on_event,
            on_content_progress,
        ))
        .await;
        items.extend(installed);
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

/// Installs a single missing mod (plus its required dependencies recursively).
#[allow(clippy::too_many_arguments)]
pub async fn install_missing_mod(
    http: &reqwest::Client,
    game_dir: &Path,
    data_dir: &Path,
    instance_dir: &Path,
    profile_id: &str,
    loader: &str,
    game_version: &str,
    mod_id: &str,
) -> ModpackInstallSummary {
    let loader = loader.trim().to_lowercase();
    let mod_id = mod_id.trim().to_string();
    let resolved = match resolve_project_ref(http, &mod_id).await {
        Ok(id) => id,
        Err(_) => mod_id.to_lowercase(),
    };
    let mut total = 1usize;
    let mut started = 1usize;
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut dep_budget = 32usize;
    let noop_event = |_payload: ModpackProgressPayload| {};
    let noop_content = |_payload: ContentProgressPayload| {};
    let items = install_project_recursive(
        http,
        game_dir,
        data_dir,
        instance_dir,
        &loader,
        game_version,
        &resolved,
        &mod_id,
        &mod_id,
        None,
        0,
        0,
        &mut total,
        &mut started,
        &mut visited,
        &mut dep_budget,
        &noop_event,
        &noop_content,
    )
    .await;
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
            assert!(
                ["performance", "utility", "visual"].contains(&m.category),
                "{} bad category",
                m.slug
            );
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
            dependencies: Vec::new(),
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

    #[test]
    fn cpu_name_becomes_friendly() {
        assert_eq!(
            normalize_cpu_name("Intel64 Family 6 Model 60 Stepping 3, GenuineIntel"),
            None
        );
        assert_eq!(
            normalize_cpu_name("AuthenticAMD Family 25 Model 80 Stepping 0"),
            None
        );
        assert_eq!(
            normalize_cpu_name("12th Gen Intel(R) Core(TM) i5-12400F"),
            Some("12th Gen Intel Core i5-12400F".to_string())
        );
        assert_eq!(
            normalize_cpu_name("AMD Ryzen 5 5600X 6-Core Processor"),
            Some("AMD Ryzen 5 5600X 6-Core".to_string())
        );
        assert_eq!(normalize_cpu_name(""), None);
    }

    #[test]
    fn catalog_is_expanded_and_excludes_conflicts() {
        assert!(CATALOG.len() >= 50, "catalog: {}", CATALOG.len());
        for loader in ["fabric", "forge", "neoforge", "quilt"] {
            let plan = plan_modpack("solo", "high", loader).unwrap();
            let slugs: HashSet<&str> = plan.iter().map(|m| m.slug).collect();
            let families: Vec<&str> = plan
                .iter()
                .map(|m| m.family)
                .filter(|f| !f.is_empty())
                .collect();
            let unique: HashSet<&str> = families.iter().copied().collect();
            assert_eq!(families.len(), unique.len(), "conflicts for {loader}: {:?}", slugs);
            let renderers: Vec<_> = plan
                .iter()
                .filter(|m| m.family == "renderer")
                .map(|m| m.slug)
                .collect();
            assert_eq!(renderers.len(), 1, "renderer family for {loader}: {:?}", renderers);
            let recipe: Vec<_> = plan
                .iter()
                .filter(|m| matches!(m.slug, "emi" | "jei"))
                .map(|m| m.slug)
                .collect();
            assert!(recipe.len() <= 1, "recipe viewers for {loader}: {:?}", recipe);
            let maps: Vec<_> = plan
                .iter()
                .filter(|m| matches!(m.slug, "xaeros-minimap" | "journeymap"))
                .map(|m| m.slug)
                .collect();
            assert!(maps.len() <= 1, "minimaps for {loader}: {:?}", maps);
            let mouse: Vec<_> = plan
                .iter()
                .filter(|m| matches!(m.slug, "item-scroller" | "mouse-tweaks"))
                .map(|m| m.slug)
                .collect();
            assert!(mouse.len() <= 1, "mouse alternatives for {loader}: {:?}", mouse);
        }
    }

    #[test]
    fn hardware_aware_plan_adapts_to_weak_pc() {
        let low_ram = plan_modpack_for_hardware(
            "solo",
            "high",
            "fabric",
            Some(4096),
            Some(4),
            Some(true),
        )
        .unwrap();
        assert!(low_ram.iter().all(|m| m.category == "performance"));
        assert!(!low_ram.iter().any(|m| m.category == "visual"));
        assert!(low_ram.iter().any(|m| m.slug == "sodium"));

        let weak_cpu = plan_modpack_for_hardware(
            "build",
            "high",
            "fabric",
            Some(32 * 1024),
            Some(2),
            Some(true),
        )
        .unwrap();
        assert!(weak_cpu.iter().all(|m| m.category == "performance"));
        assert!(weak_cpu.iter().any(|m| m.slug == "ferrite-core"));

        let integrated = plan_modpack_for_hardware(
            "solo",
            "high",
            "fabric",
            Some(32 * 1024),
            Some(8),
            Some(false),
        )
        .unwrap();
        assert!(!integrated.iter().any(|m| m.category == "visual"));
        assert!(integrated.iter().any(|m| m.slug == "sodium"));
        assert!(integrated.iter().any(|m| m.slug == "modmenu"));

        let high = plan_modpack_for_hardware(
            "solo",
            "high",
            "fabric",
            Some(32 * 1024),
            Some(8),
            Some(true),
        )
        .unwrap();
        assert!(high.iter().any(|m| m.category == "visual"));
        assert!(high.iter().any(|m| m.slug == "iris"));
        assert!(!high.iter().any(|m| m.slug == "oculus"));
        assert!(high.iter().all(|m| !m.reason.is_empty()));
    }

    #[test]
    fn dependency_aliases_cover_common_libraries() {
        assert_eq!(dependency_alias("cloth_config"), "cloth-config");
        assert_eq!(dependency_alias("fabric_api"), "fabric-api");
        assert!(is_builtin_dep_id("minecraft"));
        assert!(is_builtin_dep_id("fabric-loader"));
        assert!(is_builtin_dep_id("neoforge"));
        assert!(!is_builtin_dep_id("fabric-api"));
        assert_eq!(dependency_alias("fabric-api"), "fabric-api");
        assert_eq!(dependency_alias("cloth-config"), "cloth-config");
        assert_eq!(dependency_alias("architectury"), "architectury-api");
    }

    #[test]
    fn universal_goal_is_client_only_and_safe_for_solo_and_servers() {
        for loader in ["fabric", "forge", "quilt", "neoforge"] {
            for tier in TIERS {
                let plan = plan_modpack("universal", tier, loader).unwrap();
                assert!(
                    !plan.is_empty(),
                    "universal plan for {loader}/{tier} should not be empty"
                );
                assert!(plan.iter().all(|m| m.client_only), "non-client mod in universal plan");
                assert!(!plan.iter().any(|m| m.slug == "lithium"));
                if *tier != "low" {
                    assert!(plan.iter().any(|m| m.slug == "modmenu" || m.slug == "appleskin"));
                }
                let families: HashSet<&str> = plan
                    .iter()
                    .map(|m| m.family)
                    .filter(|f| !f.is_empty())
                    .collect();
                let family_count = plan.iter().filter(|m| !m.family.is_empty()).count();
                assert_eq!(families.len(), family_count, "duplicate family in universal plan");
            }
        }
        let low = plan_modpack("universal", "low", "fabric").unwrap();
        assert!(low.iter().all(|m| m.category == "performance"));
        let weak = plan_modpack_for_hardware(
            "universal",
            "high",
            "fabric",
            Some(4096),
            Some(4),
            Some(true),
        )
        .unwrap();
        assert!(weak.iter().all(|m| m.category == "performance"));
        assert!(weak.iter().any(|m| m.slug == "sodium"));
    }

    #[test]
    fn optimization_audit_lists_only_missing_performance_mods() {
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-audit-test-{}-{}",
            std::process::id(),
            crate::auth::now_ms()
        ));
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        let audit = audit_optimizations(
            &dir,
            "p1",
            "fabric",
            "1.21.1",
            "mid",
            Some(16 * 1024),
            Some(8),
            Some(true),
        )
        .unwrap();
        assert_eq!(audit.profile_id, "p1");
        assert_eq!(audit.loader, "fabric");
        assert!(audit.total_mods == 0);
        assert!(audit.installed_optimizers.is_empty());
        assert!(!audit.missing.is_empty());
        assert!(audit.missing.iter().all(|m| m.category == "performance"));
        assert!(audit.missing.iter().any(|m| m.slug == "sodium"));
        assert!(!audit.missing.iter().any(|m| m.category == "visual"));
        let standalone = audit_optimizations(
            &dir,
            "p2",
            "fabric",
            "1.21.1",
            "low",
            Some(4096),
            Some(2),
            Some(false),
        )
        .unwrap();
        assert!(standalone.missing.iter().all(|m| m.category == "performance"));
        assert!(audit_optimizations(
            &dir,
            "p3",
            "optifine",
            "1.21.1",
            "mid",
            None,
            None,
            None
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
