//! Worlds and screenshots stored inside a build's instance folder.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use serde::Serialize;

const MAX_WORLD_ICON_BYTES: u64 = 512 * 1024;
const MAX_SCREENSHOT_PREVIEW_BYTES: u64 = 12 * 1024 * 1024;
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorldEntry {
    pub folder: String,
    pub name: String,
    pub version: Option<String>,
    pub game_mode: String,
    pub hardcore: bool,
    pub last_played_ms: Option<i64>,
    pub size_bytes: u64,
    /// `data:image/png;base64,...` when the world has an `icon.png`.
    pub icon: Option<String>,
    pub has_level: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotEntry {
    pub name: String,
    pub size: u64,
    pub modified_ms: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// `data:image/png;base64,...` for files up to 12 МБ (for in-app preview).
    pub preview: Option<String>,
    pub too_large: bool,
}

struct LevelInfo {
    name: Option<String>,
    version: Option<String>,
    game_type: Option<i64>,
    hardcore: bool,
    last_played: Option<i64>,
}

fn validate_name(name: &str) -> Result<&str, String> {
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

fn game_mode_label(game_type: Option<i64>) -> String {
    match game_type {
        Some(0) => "Выживание".to_string(),
        Some(1) => "Творчество".to_string(),
        Some(2) => "Приключение".to_string(),
        Some(3) => "Наблюдатель".to_string(),
        _ => "Неизвестный режим".to_string(),
    }
}

fn nbt_i64(value: &fastnbt::Value) -> Option<i64> {
    match value {
        fastnbt::Value::Byte(v) => Some(*v as i64),
        fastnbt::Value::Short(v) => Some(*v as i64),
        fastnbt::Value::Int(v) => Some(*v as i64),
        fastnbt::Value::Long(v) => Some(*v),
        _ => None,
    }
}

fn nbt_compound(value: &fastnbt::Value) -> Option<&HashMap<String, fastnbt::Value>> {
    match value {
        fastnbt::Value::Compound(map) => Some(map),
        _ => None,
    }
}

fn nbt_string(value: &fastnbt::Value) -> Option<String> {
    match value {
        fastnbt::Value::String(text) => Some(text.clone()),
        _ => None,
    }
}

fn gunzip_if_needed(raw: &[u8]) -> Vec<u8> {
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut decoder = flate2::read::GzDecoder::new(raw);
        let mut out = Vec::new();
        if decoder.read_to_end(&mut out).is_ok() {
            return out;
        }
    }
    raw.to_vec()
}

fn read_level_info(world_dir: &Path) -> Option<LevelInfo> {
    let raw = fs::read(world_dir.join("level.dat")).ok()?;
    let unpacked = gunzip_if_needed(&raw);
    let root: fastnbt::Value = fastnbt::from_bytes(&unpacked).ok()?;
    let data = nbt_compound(&root).and_then(|m| m.get("Data")).and_then(nbt_compound)?;
    let name = data
        .get("LevelName")
        .and_then(nbt_string)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let version = data
        .get("Version")
        .and_then(nbt_compound)
        .and_then(|v| v.get("Name"))
        .and_then(nbt_string)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some(LevelInfo {
        name,
        version,
        game_type: data.get("GameType").and_then(nbt_i64),
        hardcore: data.get("hardcore").and_then(nbt_i64).unwrap_or(0) != 0,
        last_played: data
            .get("LastPlayed")
            .and_then(nbt_i64)
            .filter(|v| *v > 0),
    })
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total = total.saturating_add(dir_size(&path));
        } else if file_type.is_file() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn data_url_png(bytes: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn world_icon(world_dir: &Path) -> Option<String> {
    let path = world_dir.join("icon.png");
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_WORLD_ICON_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    Some(data_url_png(&bytes))
}

pub fn list_worlds(instance_dir: &Path) -> Vec<WorldEntry> {
    let saves = instance_dir.join("saves");
    let Ok(entries) = fs::read_dir(&saves) else {
        return Vec::new();
    };
    let mut worlds = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Some(folder) = entry.file_name().to_str().map(|s| s.to_string()) else {
            continue;
        };
        let info = read_level_info(&path);
        let name = info
            .as_ref()
            .and_then(|i| i.name.clone())
            .unwrap_or_else(|| folder.clone());
        worlds.push(WorldEntry {
            folder,
            name,
            version: info.as_ref().and_then(|i| i.version.clone()),
            game_mode: game_mode_label(info.as_ref().and_then(|i| i.game_type)),
            hardcore: info.as_ref().map(|i| i.hardcore).unwrap_or(false),
            last_played_ms: info.as_ref().and_then(|i| i.last_played),
            size_bytes: dir_size(&path),
            icon: world_icon(&path),
            has_level: info.is_some(),
        });
    }
    worlds.sort_by(|a, b| {
        b.last_played_ms
            .unwrap_or(0)
            .cmp(&a.last_played_ms.unwrap_or(0))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.folder.cmp(&b.folder))
    });
    worlds
}

pub fn delete_world(instance_dir: &Path, folder: &str) -> Result<(), String> {
    let folder = validate_name(folder)?;
    let target = instance_dir.join("saves").join(folder);
    if !target.is_dir() {
        return Err(format!("Мир «{folder}» не найден."));
    }
    fs::remove_dir_all(&target)
        .map_err(|e| format!("Не удалось удалить мир «{folder}»: {e}"))?;
    Ok(())
}

fn png_dimensions(header: &[u8]) -> Option<(u32, u32)> {
    if header.len() < 24 || &header[..8] != PNG_SIGNATURE || &header[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(header[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(header[20..24].try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

fn screenshot_entry(path: &Path) -> Option<ScreenshotEntry> {
    let name = path.file_name()?.to_str()?.to_string();
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0);
    let size = meta.len();
    let mut header = [0u8; 24];
    let dims = fs::File::open(path)
        .ok()
        .and_then(|mut file| file.read_exact(&mut header).ok())
        .and_then(|_| png_dimensions(&header));
    let (preview, too_large) = if size <= MAX_SCREENSHOT_PREVIEW_BYTES {
        match fs::read(path) {
            Ok(bytes) if bytes.len() as u64 == size => {
                (Some(data_url_png(&bytes)), false)
            }
            _ => (None, false),
        }
    } else {
        (None, true)
    };
    Some(ScreenshotEntry {
        name,
        size,
        modified_ms,
        width: dims.map(|d| d.0),
        height: dims.map(|d| d.1),
        preview,
        too_large,
    })
}

pub fn list_screenshots(instance_dir: &Path) -> Vec<ScreenshotEntry> {
    let shots = instance_dir.join("screenshots");
    let Ok(entries) = fs::read_dir(&shots) else {
        return Vec::new();
    };
    let mut items: Vec<ScreenshotEntry> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            if !name.to_ascii_lowercase().ends_with(".png") {
                return None;
            }
            screenshot_entry(&path)
        })
        .collect();
    items.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| b.name.cmp(&a.name))
    });
    items
}

pub fn delete_screenshot(instance_dir: &Path, name: &str) -> Result<(), String> {
    let name = validate_name(name)?;
    if !name.to_ascii_lowercase().ends_with(".png") {
        return Err("Можно удалять только скриншоты PNG.".to_string());
    }
    let target = instance_dir.join("screenshots").join(name);
    if !target.is_file() {
        return Err(format!("Скриншот «{name}» не найден."));
    }
    fs::remove_file(&target).map_err(|e| format!("Не удалось удалить скриншот «{name}»: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-worlds-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn level_dat(level_name: &str, game_type: i32, hardcore: bool, last_played: i64, version: &str) -> Vec<u8> {
        let mut version_map = HashMap::new();
        version_map.insert("Name".to_string(), fastnbt::Value::String(version.to_string()));
        let mut data = HashMap::new();
        data.insert("LevelName".to_string(), fastnbt::Value::String(level_name.to_string()));
        data.insert("GameType".to_string(), fastnbt::Value::Int(game_type));
        data.insert("hardcore".to_string(), fastnbt::Value::Byte(if hardcore { 1 } else { 0 }));
        data.insert("LastPlayed".to_string(), fastnbt::Value::Long(last_played));
        data.insert("Version".to_string(), fastnbt::Value::Compound(version_map));
        let mut root = HashMap::new();
        root.insert("Data".to_string(), fastnbt::Value::Compound(data));
        let raw = fastnbt::to_bytes(&fastnbt::Value::Compound(root)).unwrap();
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&raw).unwrap();
        encoder.finish().unwrap()
    }

    fn fake_png(width: u32, height: u32, extra: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(PNG_SIGNATURE);
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(extra);
        bytes
    }

    #[test]
    fn list_worlds_reads_level_dat_and_sorts_by_last_played() {
        let root = temp_dir("worlds");
        let old = root.join("saves/OldWorld");
        fs::create_dir_all(old.join("region")).unwrap();
        fs::write(old.join("level.dat"), level_dat("Старый мир", 0, true, 1_000, "1.20.1")).unwrap();
        fs::write(old.join("icon.png"), fake_png(64, 64, b"icon")).unwrap();
        fs::write(old.join("region/r.0.0.mca"), vec![0u8; 128]).unwrap();

        let fresh = root.join("saves/Fresh World");
        fs::create_dir_all(&fresh).unwrap();
        fs::write(fresh.join("level.dat"), level_dat("Новый мир", 1, false, 5_000, "1.21.1")).unwrap();

        let broken = root.join("saves/NoLevel");
        fs::create_dir_all(&broken).unwrap();

        let worlds = list_worlds(&root);
        assert_eq!(worlds.len(), 3);
        assert_eq!(worlds[0].folder, "Fresh World");
        assert_eq!(worlds[0].name, "Новый мир");
        assert_eq!(worlds[0].version.as_deref(), Some("1.21.1"));
        assert_eq!(worlds[0].game_mode, "Творчество");
        assert!(!worlds[0].hardcore);
        assert_eq!(worlds[0].last_played_ms, Some(5_000));
        assert!(worlds[0].icon.is_none());
        assert!(worlds[0].has_level);

        assert_eq!(worlds[1].folder, "OldWorld");
        assert_eq!(worlds[1].name, "Старый мир");
        assert_eq!(worlds[1].game_mode, "Выживание");
        assert!(worlds[1].hardcore);
        assert!(worlds[1].size_bytes >= 128);
        assert!(worlds[1].size_bytes > 128 + 20); // region + level.dat + icon.png
        assert!(worlds[1].icon.as_deref().unwrap().starts_with("data:image/png;base64,"));

        assert_eq!(worlds[2].folder, "NoLevel");
        assert_eq!(worlds[2].name, "NoLevel");
        assert!(!worlds[2].has_level);
        assert_eq!(worlds[2].game_mode, "Неизвестный режим");

        delete_world(&root, "NoLevel").unwrap();
        assert!(!broken.exists());
        assert!(delete_world(&root, "NoLevel").is_err());
        assert!(delete_world(&root, "../escape").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_and_delete_screenshots() {
        let root = temp_dir("shots");
        let shots = root.join("screenshots");
        fs::create_dir_all(&shots).unwrap();
        let first = fake_png(854, 480, b"one");
        let second = fake_png(1920, 1080, b"two");
        fs::write(shots.join("2024-01-01_12.00.00.png"), &first).unwrap();
        fs::write(shots.join("2024-02-02_13.00.00.png"), &second).unwrap();
        fs::write(shots.join("notes.txt"), b"ignore me").unwrap();

        let list = list_screenshots(&root);
        assert_eq!(list.len(), 2);
        let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"2024-01-01_12.00.00.png"));
        assert!(names.contains(&"2024-02-02_13.00.00.png"));
        let item = list
            .iter()
            .find(|s| s.name == "2024-02-02_13.00.00.png")
            .unwrap();
        assert_eq!((item.width, item.height), (Some(1920), Some(1080)));
        assert_eq!(item.size, second.len() as u64);
        assert!(!item.too_large);
        assert!(item.preview.as_deref().unwrap().starts_with("data:image/png;base64,"));
        assert!(item.modified_ms > 0);

        delete_screenshot(&root, "2024-01-01_12.00.00.png").unwrap();
        assert!(!shots.join("2024-01-01_12.00.00.png").exists());
        assert!(delete_screenshot(&root, "2024-01-01_12.00.00.png").is_err());
        assert!(delete_screenshot(&root, "../x.png").is_err());
        assert!(delete_screenshot(&root, "notes.txt").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
