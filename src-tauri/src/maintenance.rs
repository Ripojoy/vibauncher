//! Storage usage report and safe folder opening for game / instance / data folders.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::profiles::{self, Profile};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SizeEntry {
    pub key: String,
    pub label: String,
    pub path: String,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StorageReport {
    pub game_dir: String,
    pub game_total: u64,
    pub game_items: Vec<SizeEntry>,
    pub instance_dir: String,
    pub instance_total: u64,
    pub instance_items: Vec<SizeEntry>,
    pub data_dir: String,
    pub data_total: u64,
    pub data_items: Vec<SizeEntry>,
}

/// Recursively sums file sizes and counts regular files. Symlinks are skipped.
pub fn dir_stats(path: &Path) -> (u64, u64) {
    let Ok(entries) = fs::read_dir(path) else {
        return (0, 0);
    };
    let mut bytes = 0u64;
    let mut files = 0u64;
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            let (b, f) = dir_stats(&entry.path());
            bytes = bytes.saturating_add(b);
            files = files.saturating_add(f);
        } else if kind.is_file() {
            if let Ok(meta) = entry.metadata() {
                bytes = bytes.saturating_add(meta.len());
                files = files.saturating_add(1);
            }
        }
    }
    (bytes, files)
}

fn file_stats(path: &Path) -> (u64, u64) {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => (meta.len(), 1),
        _ => (0, 0),
    }
}

fn entry_stats(path: &Path) -> (u64, u64) {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => (meta.len(), 1),
        Ok(meta) if meta.is_dir() => dir_stats(path),
        _ => (0, 0),
    }
}

struct KnownItem {
    name: &'static str,
    label: &'static str,
    sub: Option<&'static str>,
}

/// Measures the direct children of `base`: known entries get their own row
/// (directories are summed recursively), everything else is combined into «other».
fn measure_dir(
    base: &Path,
    key_prefix: &str,
    known: &[KnownItem],
    other_label: &str,
) -> (u64, u64, Vec<SizeEntry>) {
    let mut items: Vec<SizeEntry> = Vec::new();
    let mut total_bytes = 0u64;
    let mut total_files = 0u64;
    for item in known {
        let path = match item.sub {
            Some(sub) => base.join(item.name).join(sub),
            None => base.join(item.name),
        };
        let (bytes, files) = entry_stats(&path);
        total_bytes = total_bytes.saturating_add(bytes);
        total_files = total_files.saturating_add(files);
        items.push(SizeEntry {
            key: format!("{key_prefix}{}", item.name),
            label: item.label.to_string(),
            path: path.to_string_lossy().to_string(),
            bytes,
            files,
        });
    }

    let mut other_bytes = 0u64;
    let mut other_files = 0u64;
    let mut seen_known: Vec<&str> = known.iter().map(|k| k.name).collect();
    seen_known.sort_unstable();
    seen_known.dedup();
    if let Ok(entries) = fs::read_dir(base) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if seen_known.iter().any(|k| k.eq_ignore_ascii_case(name)) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let (b, f) = if kind.is_dir() {
                dir_stats(&entry.path())
            } else if kind.is_file() {
                file_stats(&entry.path())
            } else {
                (0, 0)
            };
            other_bytes = other_bytes.saturating_add(b);
            other_files = other_files.saturating_add(f);
        }
    }
    total_bytes = total_bytes.saturating_add(other_bytes);
    total_files = total_files.saturating_add(other_files);
    items.push(SizeEntry {
        key: format!("{key_prefix}other"),
        label: other_label.to_string(),
        path: base.to_string_lossy().to_string(),
        bytes: other_bytes,
        files: other_files,
    });
    (total_bytes, total_files, items)
}

pub fn storage_report(data_dir: &Path, game_dir: &Path, profile: &Profile) -> StorageReport {
    let instance_dir = profiles::instance_dir(game_dir, profile);

    let game_known = [
        KnownItem { name: "versions", label: "Версии игры", sub: None },
        KnownItem { name: "libraries", label: "Библиотеки", sub: None },
        KnownItem { name: "assets", label: "Ресурсы (assets)", sub: None },
        KnownItem { name: "instances", label: "Инстансы сборок", sub: None },
    ];
    let (game_total, _, game_items) = measure_dir(game_dir, "game:", &game_known, "Прочее в папке игры");

    let instance_known = [
        KnownItem { name: "saves", label: "Миры", sub: None },
        KnownItem { name: "mods", label: "Моды", sub: None },
        KnownItem { name: "resourcepacks", label: "Ресурспаки", sub: None },
        KnownItem { name: "shaderpacks", label: "Шейдерпаки", sub: None },
        KnownItem { name: "screenshots", label: "Скриншоты", sub: None },
        KnownItem { name: "logs", label: "Логи", sub: None },
        KnownItem { name: "crash-reports", label: "Краш-репорты", sub: None },
        KnownItem { name: "config", label: "Конфигурация (config)", sub: None },
    ];
    let (instance_total, _, instance_items) =
        measure_dir(&instance_dir, "instance:", &instance_known, "Прочее в папке сборки");

    let data_known = [
        KnownItem { name: "java", label: "Java", sub: None },
        KnownItem { name: "cache", label: "Кэш", sub: None },
        KnownItem { name: "authlib-injector", label: "authlib-injector", sub: None },
        KnownItem { name: "backups", label: "Бэкапы", sub: None },
    ];
    let (data_total, _, data_items) = measure_dir(data_dir, "data:", &data_known, "Прочее в данных лаунчера");

    StorageReport {
        game_dir: game_dir.to_string_lossy().to_string(),
        game_total,
        game_items,
        instance_dir: instance_dir.to_string_lossy().to_string(),
        instance_total,
        instance_items,
        data_dir: data_dir.to_string_lossy().to_string(),
        data_total,
        data_items,
    }
}

fn is_plain_component(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value == "." || value == ".." || value.contains('\\') || value.contains('\0') {
        return false;
    }
    let mut comps = Path::new(value).components();
    matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None))
}

/// Maps a whitelisted storage target to an absolute folder path.
/// Unknown targets are rejected so the UI can never open arbitrary paths.
pub fn resolve_storage_target(
    data_dir: &Path,
    game_dir: &Path,
    profile: &Profile,
    target: &str,
) -> Result<PathBuf, String> {
    let target = target.trim();
    let instance_dir = profiles::instance_dir(game_dir, profile);
    let (base, sub) = if target == "game" {
        (game_dir.to_path_buf(), None)
    } else if let Some(sub) = target.strip_prefix("game:") {
        match sub {
            "versions" | "libraries" | "assets" | "logs" | "crash-reports" | "instances" => {
                (game_dir.to_path_buf(), Some(sub))
            }
            _ => return Err("Неизвестная папка в папке игры.".to_string()),
        }
    } else if target == "instance" {
        (instance_dir, None)
    } else if let Some(sub) = target.strip_prefix("instance:") {
        match sub {
            "saves" | "mods" | "resourcepacks" | "shaderpacks" | "screenshots" | "logs"
            | "crash-reports" | "config" => (instance_dir, Some(sub)),
            _ => return Err("Неизвестная папка сборки.".to_string()),
        }
    } else if target == "data" {
        (data_dir.to_path_buf(), None)
    } else if let Some(sub) = target.strip_prefix("data:") {
        match sub {
            "java" | "cache" | "authlib-injector" | "backups" => (data_dir.to_path_buf(), Some(sub)),
            _ => return Err("Неизвестная папка данных лаунчера.".to_string()),
        }
    } else if target == "backups" {
        if !is_plain_component(&profile.id) {
            return Err("Некорректный идентификатор сборки.".to_string());
        }
        (data_dir.join("backups").join(&profile.id), None)
    } else {
        return Err("Неизвестная папка.".to_string());
    };
    Ok(match sub {
        Some(sub) => base.join(sub),
        None => base,
    })
}

/// Creates the folder if needed and opens it in the system file manager.
pub fn open_folder(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", path.display()))?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку: {e}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку: {e}"))?;
        Ok(())
    }
}

/// Removes the Modrinth metadata cache and returns the number of freed bytes.
pub fn clear_content_cache(data_dir: &Path) -> u64 {
    let path = data_dir.join("content-cache.json");
    let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if fs::remove_file(&path).is_ok() {
        size
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-maintenance-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_profile(separate: bool) -> Profile {
        Profile {
            id: "p1".to_string(),
            name: "Test".to_string(),
            loader: "fabric".to_string(),
            game_version: "1.21.1".to_string(),
            version_id: "fabric-1.21.1".to_string(),
            loader_version: "0.16".to_string(),
            separate_dir: separate,
            instance_name: "test".to_string(),
            min_memory_mb: 512,
            max_memory_mb: 2048,
            width: 854,
            height: 480,
            jvm_args: String::new(),
            game_args: String::new(),
        }
    }

    #[test]
    fn storage_report_sums_sizes_and_groups_other() {
        let root = temp_dir("report");
        let data = root.join("data");
        let game = root.join("game");
        fs::create_dir_all(data.join("java/jre/bin")).unwrap();
        fs::create_dir_all(data.join("backups/p1")).unwrap();
        fs::write(data.join("java/jre/bin/java.exe"), vec![0u8; 1000]).unwrap();
        fs::write(data.join("backups/p1/b.zip"), vec![0u8; 300]).unwrap();
        fs::write(data.join("stats.json"), b"12345").unwrap();
        fs::write(data.join("accounts.json"), b"12").unwrap();
        fs::create_dir_all(game.join("versions/26.3")).unwrap();
        fs::create_dir_all(game.join("libraries")).unwrap();
        fs::write(game.join("versions/26.3/26.3.jar"), vec![0u8; 5000]).unwrap();
        fs::write(game.join("libraries/a.jar"), vec![0u8; 700]).unwrap();
        fs::write(game.join("launcher_profiles.json"), b"{}").unwrap();
        fs::create_dir_all(game.join("saves/World/region")).unwrap();
        fs::create_dir_all(game.join("mods")).unwrap();
        fs::create_dir_all(game.join("logs")).unwrap();
        fs::write(game.join("mods/a.jar"), vec![0u8; 100]).unwrap();
        fs::write(game.join("mods/b.jar"), vec![0u8; 200]).unwrap();
        fs::write(game.join("saves/World/level.dat"), vec![0u8; 400]).unwrap();
        fs::write(game.join("saves/World/region/r.0.0.mca"), vec![0u8; 50]).unwrap();
        fs::write(game.join("logs/latest.log"), vec![0u8; 70]).unwrap();
        fs::write(game.join("options.txt"), b"fov:90").unwrap();

        let profile = sample_profile(false);
        let report = storage_report(&data, &game, &profile);
        let find = |items: &[SizeEntry], key: &str| items.iter().find(|i| i.key == key).cloned().unwrap();

        assert_eq!(report.game_total, 5000 + 700 + 2 + 6 + 100 + 200 + 400 + 50 + 70);
        assert_eq!(find(&report.game_items, "game:versions").bytes, 5000);
        assert_eq!(find(&report.game_items, "game:versions").files, 1);
        assert_eq!(find(&report.game_items, "game:libraries").bytes, 700);
        assert_eq!(find(&report.game_items, "game:assets").bytes, 0);
        assert_eq!(find(&report.game_items, "game:instances").bytes, 0);
        assert_eq!(find(&report.game_items, "game:other").bytes, 2 + 6 + 100 + 200 + 400 + 50 + 70);
        assert_eq!(report.game_items.iter().map(|i| i.bytes).sum::<u64>(), report.game_total);

        // Non-separate profile: instance == game root.
        assert_eq!(report.instance_dir, game.to_string_lossy());
        assert_eq!(report.instance_total, report.game_total);
        assert_eq!(find(&report.instance_items, "instance:saves").bytes, 450);
        assert_eq!(find(&report.instance_items, "instance:saves").files, 2);
        assert_eq!(find(&report.instance_items, "instance:mods").bytes, 300);
        assert_eq!(find(&report.instance_items, "instance:logs").bytes, 70);
        assert_eq!(find(&report.instance_items, "instance:crash-reports").bytes, 0);
        assert_eq!(report.instance_items.iter().map(|i| i.bytes).sum::<u64>(), report.instance_total);

        assert_eq!(report.data_total, 1000 + 300 + 5 + 2);
        assert_eq!(find(&report.data_items, "data:java").bytes, 1000);
        assert_eq!(find(&report.data_items, "data:backups").bytes, 300);
        assert_eq!(find(&report.data_items, "data:other").bytes, 7);
        assert_eq!(find(&report.data_items, "data:java").path, data.join("java").to_string_lossy());
        assert_eq!(find(&report.instance_items, "instance:saves").path, game.join("saves").to_string_lossy());

        // Separate instance folder.
        let sep = sample_profile(true);
        let sep_report = storage_report(&data, &game, &sep);
        assert!(sep_report.instance_dir.contains("instances"));
        assert_eq!(sep_report.instance_total, 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_storage_target_whitelists_folders() {
        let root = temp_dir("targets");
        let data = root.join("data");
        let game = root.join("game");
        let profile = sample_profile(true);
        let instance = profiles::instance_dir(&game, &profile);

        assert_eq!(resolve_storage_target(&data, &game, &profile, "game").unwrap(), game);
        assert_eq!(resolve_storage_target(&data, &game, &profile, "game:versions").unwrap(), game.join("versions"));
        assert_eq!(resolve_storage_target(&data, &game, &profile, "instance").unwrap(), instance);
        assert_eq!(resolve_storage_target(&data, &game, &profile, "instance:mods").unwrap(), instance.join("mods"));
        assert_eq!(resolve_storage_target(&data, &game, &profile, "instance:saves").unwrap(), instance.join("saves"));
        assert_eq!(resolve_storage_target(&data, &game, &profile, "data").unwrap(), data);
        assert_eq!(resolve_storage_target(&data, &game, &profile, "data:java").unwrap(), data.join("java"));
        assert_eq!(resolve_storage_target(&data, &game, &profile, "data:backups").unwrap(), data.join("backups"));
        assert_eq!(resolve_storage_target(&data, &game, &profile, "backups").unwrap(), data.join("backups").join("p1"));

        for bad in [
            "",
            "unknown",
            "game:..",
            "game:../secret",
            "game:versions/../../x",
            "instance:.",
            "instance:saves/World",
            "data:authlib",
            "backups:../../evil",
            "game:versions\\x",
        ] {
            assert!(resolve_storage_target(&data, &game, &profile, bad).is_err(), "target should be rejected: {bad}");
        }

        let mut bad_profile = profile.clone();
        bad_profile.id = "../escape".to_string();
        assert!(resolve_storage_target(&data, &game, &bad_profile, "backups").is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
