//! Zip backups of a build's instance folder (worlds, configs and optionally mods).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::profiles::Profile;

pub const MANIFEST_NAME: &str = "vibauncher-backup.json";
const MANIFEST_VERSION: u32 = 1;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_BACKUP_ENTRIES: usize = 50_000;
const MAX_BACKUP_ENTRY_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_BACKUP_TOTAL_BYTES: u64 = 20 * 1024 * 1024 * 1024;
const MAX_BACKUP_COMPRESSION_RATIO: u64 = 200;

const LIGHT_DIRS: &[&str] = &["saves", "config"];
const FULL_DIRS: &[&str] = &["mods", "resourcepacks", "shaderpacks"];
const LIGHT_FILES: &[&str] = &[
    "options.txt",
    "optionsof.txt",
    "optionsshaders.txt",
    "servers.dat",
    "iris.properties",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub version: u32,
    pub profile_id: String,
    pub profile_name: String,
    pub game_version: String,
    pub loader: String,
    pub scope: String,
    pub created_at_ms: u64,
    pub files: u64,
    pub total_bytes: u64,
    #[serde(default)]
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BackupEntry {
    pub name: String,
    pub size_bytes: u64,
    pub created_ms: u64,
    pub scope: String,
    pub files: u64,
    pub unpacked_bytes: u64,
    pub profile_name: String,
    pub game_version: String,
    pub loader: String,
    pub manifest_ok: bool,
    pub auto: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BackupRestoreResult {
    pub restored_files: u64,
    pub restored_bytes: u64,
    pub message: String,
}

fn now_ms() -> u64 {
    crate::stats::now_ms()
}

fn valid_profile_id(profile_id: &str) -> bool {
    let id = profile_id.trim();
    !id.is_empty()
        && id.len() <= 80
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn backups_dir(data_dir: &Path, profile_id: &str) -> Result<PathBuf, String> {
    if !valid_profile_id(profile_id) {
        return Err("Некорректный идентификатор сборки.".to_string());
    }
    Ok(data_dir.join("backups").join(profile_id.trim()))
}

pub fn normalize_scope(scope: &str) -> Result<&'static str, String> {
    match scope.trim().to_ascii_lowercase().as_str() {
        "light" | "quick" | "saves" => Ok("light"),
        "full" | "complete" => Ok("full"),
        _ => Err("Неизвестный тип резервной копии (доступны light и full).".to_string()),
    }
}

fn scope_dirs(scope: &str) -> Vec<&'static str> {
    let mut dirs: Vec<&'static str> = LIGHT_DIRS.to_vec();
    if scope == "full" {
        dirs.extend_from_slice(FULL_DIRS);
    }
    dirs
}

fn allowed_top(scope: &str, first: &str) -> bool {
    scope_dirs(scope).iter().any(|d| *d == first) || LIGHT_FILES.contains(&first)
}

fn skip_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".part")
        || lower.ends_with(".log")
        || lower.ends_with(".tmp")
        || lower == "session.lock"
        || lower.starts_with("hs_err_pid")
}

/// Splits a zip entry name into path components, rejecting anything unsafe.
fn safe_entry_components(name: &str) -> Result<Vec<String>, String> {
    if name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains(':')
    {
        return Err(format!("Небезопасный путь в архиве: «{name}»."));
    }
    let mut parts: Vec<String> = Vec::new();
    for component in Path::new(name).components() {
        match component {
            Component::Normal(value) => {
                let value = value
                    .to_str()
                    .ok_or_else(|| format!("Некорректный путь в архиве: «{name}»."))?;
                parts.push(value.to_string());
            }
            _ => return Err(format!("Небезопасный путь в архиве: «{name}».")),
        }
    }
    if parts.is_empty() {
        return Err(format!("Некорректный путь в архиве: «{name}»."));
    }
    Ok(parts)
}

fn collect_dir(dir: &Path, rel_prefix: &str, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("Не удалось прочитать папку {}: {e}", dir.display()))?
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(|s| s.to_string()) else {
            continue;
        };
        let rel = format!("{rel_prefix}/{name}");
        let path = entry.path();
        if kind.is_dir() {
            collect_dir(&path, &rel, out)?;
        } else if kind.is_file() && !skip_file_name(&name) {
            out.push((rel, path));
        }
    }
    Ok(())
}

fn collect_backup_files(instance_dir: &Path, scope: &str) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for dir_name in scope_dirs(scope) {
        let dir = instance_dir.join(dir_name);
        if dir.is_dir() {
            collect_dir(&dir, dir_name, &mut out)?;
        }
    }
    for file_name in LIGHT_FILES {
        let path = instance_dir.join(file_name);
        if path.is_file() {
            out.push(((*file_name).to_string(), path));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn stamp(ms: u64) -> String {
    // "YYYY-MM-DD HH:MM:SS UTC" -> "YYYYMMDD-HHMMSS"
    let text = crate::stats::format_utc(ms);
    let date = text[..10].replace('-', "");
    let time = text[11..19].replace(':', "");
    format!("{date}-{time}")
}

fn unique_backup_name(dir: &Path, created_ms: u64) -> String {
    let base = format!("backup-{}", stamp(created_ms));
    let first = format!("{base}.zip");
    if !dir.join(&first).exists() {
        return first;
    }
    for n in 2..1000 {
        let candidate = format!("{base}-{n}.zip");
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{base}-{}.zip", now_ms())
}

fn valid_backup_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains(':')
        || !(lower.starts_with("backup-") && lower.ends_with(".zip"))
        || Path::new(name).components().count() != 1
    {
        return Err("Некорректное имя резервной копии.".to_string());
    }
    Ok(name)
}

fn entry_from_manifest(name: String, size_bytes: u64, fallback_ms: u64, manifest: Option<BackupManifest>) -> BackupEntry {
    match manifest {
        Some(m) => BackupEntry {
            name,
            size_bytes,
            created_ms: m.created_at_ms,
            scope: m.scope,
            files: m.files,
            unpacked_bytes: m.total_bytes,
            profile_name: m.profile_name,
            game_version: m.game_version,
            loader: m.loader,
            manifest_ok: true,
            auto: m.auto,
        },
        None => BackupEntry {
            name,
            size_bytes,
            created_ms: fallback_ms,
            scope: "unknown".to_string(),
            manifest_ok: false,
            ..Default::default()
        },
    }
}

fn read_manifest_from_zip(path: &Path) -> Option<BackupManifest> {
    let file = File::open(path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    let entry = archive.by_name(MANIFEST_NAME).ok()?;
    if entry.size() > MAX_MANIFEST_BYTES {
        return None;
    }
    let mut buf = Vec::new();
    entry.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_MANIFEST_BYTES {
        return None;
    }
    let raw = String::from_utf8(buf).ok()?;
    let manifest: BackupManifest = serde_json::from_str(&raw).ok()?;
    if manifest.version != MANIFEST_VERSION {
        return None;
    }
    Some(manifest)
}

pub fn create_backup(
    data_dir: &Path,
    instance_dir: &Path,
    profile: &Profile,
    scope: &str,
) -> Result<BackupEntry, String> {
    create_backup_inner(data_dir, instance_dir, profile, scope, false)
}

/// Creates a pre-launch backup and keeps only the newest `keep` automatic
/// backups for this profile (manual backups are never touched).
pub fn create_auto_backup(
    data_dir: &Path,
    instance_dir: &Path,
    profile: &Profile,
    scope: &str,
    keep: u8,
) -> Result<BackupEntry, String> {
    let entry = create_backup_inner(data_dir, instance_dir, profile, scope, true)?;
    let keep = keep.clamp(1, 20) as usize;
    if let Ok(entries) = list_backups(data_dir, &profile.id) {
        let dir = backups_dir(data_dir, &profile.id)?;
        let mut seen = 0usize;
        for item in entries {
            if !item.auto {
                continue;
            }
            seen += 1;
            if seen > keep {
                let _ = fs::remove_file(dir.join(&item.name));
            }
        }
    }
    Ok(entry)
}

fn create_backup_inner(
    data_dir: &Path,
    instance_dir: &Path,
    profile: &Profile,
    scope: &str,
    auto: bool,
) -> Result<BackupEntry, String> {
    let scope = normalize_scope(scope)?;
    if !instance_dir.is_dir() {
        return Err("Папка сборки не найдена — создавать бэкап не из чего.".to_string());
    }
    let files = collect_backup_files(instance_dir, scope)?;
    if files.is_empty() {
        return Err(
            "В папке сборки нет файлов для резервной копии (нужны миры, настройки или моды)."
                .to_string(),
        );
    }
    let dir = backups_dir(data_dir, &profile.id)?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать папку бэкапов {}: {e}", dir.display()))?;

    let created_ms = now_ms();
    let name = unique_backup_name(&dir, created_ms);
    let final_path = dir.join(&name);
    let tmp_path = dir.join(format!("{name}.part"));

    let mut total_bytes = 0u64;
    let mut file_sizes: Vec<u64> = Vec::with_capacity(files.len());
    for (_, path) in &files {
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        file_sizes.push(size);
        total_bytes = total_bytes.saturating_add(size);
    }
    let manifest = BackupManifest {
        version: MANIFEST_VERSION,
        profile_id: profile.id.clone(),
        profile_name: profile.name.clone(),
        game_version: profile.game_version.clone(),
        loader: profile.loader.clone(),
        scope: scope.to_string(),
        created_at_ms: created_ms,
        files: files.len() as u64,
        total_bytes,
        auto,
    };

    let write_result = (|| -> Result<(), String> {
        let file = File::create(&tmp_path)
            .map_err(|e| format!("Не удалось создать архив {}: {e}", tmp_path.display()))?;
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o644);
        let manifest_json = serde_json::to_string_pretty(&manifest)
            .map_err(|e| format!("Не удалось сериализовать манифест бэкапа: {e}"))?;
        zip.start_file(MANIFEST_NAME, options)
            .map_err(|e| format!("Ошибка записи архива: {e}"))?;
        zip.write_all(manifest_json.as_bytes())
            .map_err(|e| format!("Ошибка записи архива: {e}"))?;
        for (rel, path) in &files {
            let mut src = File::open(path)
                .map_err(|e| format!("Не удалось открыть {}: {e}", path.display()))?;
            zip.start_file(rel.as_str(), options)
                .map_err(|e| format!("Ошибка записи архива: {e}"))?;
            // The file may change size while being archived; the zip stays valid.
            io::copy(&mut src, &mut zip)
                .map_err(|e| format!("Не удалось добавить {} в архив: {e}", rel))?;
        }
        let file = zip
            .finish()
            .map_err(|e| format!("Не удалось завершить архив: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("Не удалось сохранить архив: {e}"))?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(e) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Не удалось сохранить бэкап: {e}"));
    }
    let size_bytes = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
    Ok(entry_from_manifest(name, size_bytes, created_ms, Some(manifest)))
}

fn zip_mtime_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

pub fn list_backups(data_dir: &Path, profile_id: &str) -> Result<Vec<BackupEntry>, String> {
    let dir = backups_dir(data_dir, profile_id)?;
    let Ok(read) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut entries: Vec<BackupEntry> = Vec::new();
    for entry in read.flatten() {
        let Some(name) = entry.file_name().to_str().map(|s| s.to_string()) else {
            continue;
        };
        if valid_backup_name(&name).is_err() {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let manifest = read_manifest_from_zip(&path);
        entries.push(entry_from_manifest(
            name,
            meta.len(),
            zip_mtime_ms(&path),
            manifest,
        ));
    }
    entries.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.name.cmp(&a.name)));
    Ok(entries)
}

struct RestoreItem {
    index: usize,
    parts: Vec<String>,
    size: u64,
}

fn check_backup_entry_limits(
    label: &str,
    size: u64,
    compressed: u64,
    declared_total: u64,
) -> Result<(), String> {
    if size > MAX_BACKUP_ENTRY_BYTES {
        return Err(format!(
            "Файл «{label}» в бэкапе слишком большой ({size} байт, лимит {MAX_BACKUP_ENTRY_BYTES})."
        ));
    }
    if declared_total.saturating_add(size) > MAX_BACKUP_TOTAL_BYTES {
        return Err(format!(
            "Бэкап превышает допустимый суммарный размер распаковки ({} байт).",
            MAX_BACKUP_TOTAL_BYTES
        ));
    }
    if size > 1024 * 1024 {
        let ratio = if compressed == 0 {
            u64::MAX
        } else {
            size / compressed.max(1)
        };
        if ratio > MAX_BACKUP_COMPRESSION_RATIO {
            return Err(format!(
                "Файл «{label}» в бэкапе подозрительно сильно сжат (похоже на zip-бомбу)."
            ));
        }
    }
    Ok(())
}

fn copy_backup_entry_limited<R: Read, W: Write>(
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
            .map_err(|e| format!("Не удалось восстановить «{label}»: {e}"))?;
        if n == 0 {
            break;
        }
        written = written.saturating_add(n as u64);
        if written > limit {
            return Err(format!(
                "Файл «{label}» превысил допустимый размер при восстановлении."
            ));
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("Не удалось восстановить «{label}»: {e}"))?;
    }
    Ok(written)
}

fn rollback_restored(committed: &[(PathBuf, Option<PathBuf>)]) -> bool {
    let mut ok = true;
    for (dest, backup) in committed.iter().rev() {
        if dest.symlink_metadata().is_ok() && fs::remove_file(dest).is_err() {
            ok = false;
        }
        if let Some(backup) = backup {
            if fs::rename(backup, dest).is_err() {
                ok = false;
            }
        }
    }
    ok
}

pub fn restore_backup(
    data_dir: &Path,
    instance_dir: &Path,
    profile_id: &str,
    name: &str,
) -> Result<BackupRestoreResult, String> {
    let name = valid_backup_name(name)?;
    let dir = backups_dir(data_dir, profile_id)?;
    let path = dir.join(name);
    if !path.is_file() {
        return Err(format!("Резервная копия «{name}» не найдена."));
    }
    let file = File::open(&path)
        .map_err(|e| format!("Не удалось открыть архив «{name}»: {e}"))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("Архив «{name}» повреждён: {e}"))?;

    if archive.len() > MAX_BACKUP_ENTRIES {
        return Err(format!(
            "В бэкапе слишком много файлов ({} при лимите {MAX_BACKUP_ENTRIES}).",
            archive.len()
        ));
    }
    let manifest: BackupManifest = {
        let entry = archive
            .by_name(MANIFEST_NAME)
            .map_err(|_| "В архиве нет манифеста Vibauncher — это не бэкап лаунчера.".to_string())?;
        if entry.size() > MAX_MANIFEST_BYTES {
            return Err("Манифест бэкапа слишком большой.".to_string());
        }
        let mut buf = Vec::new();
        entry
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("Не удалось прочитать манифест бэкапа: {e}"))?;
        if buf.len() as u64 > MAX_MANIFEST_BYTES {
            return Err("Манифест бэкапа слишком большой.".to_string());
        }
        let raw = String::from_utf8(buf)
            .map_err(|_| "Манифест бэкапа повреждён.".to_string())?;
        let manifest: BackupManifest = serde_json::from_str(&raw)
            .map_err(|e| format!("Некорректный манифест бэкапа: {e}"))?;
        if manifest.version != MANIFEST_VERSION {
            return Err("Бэкап создан несовместимой версией Vibauncher.".to_string());
        }
        manifest
    };
    if manifest.profile_id != profile_id.trim() {
        return Err("Этот бэкап относится к другой сборке.".to_string());
    }
    let scope = normalize_scope(&manifest.scope)?;

    // First pass: validate every entry before touching the instance folder.
    let mut items: Vec<RestoreItem> = Vec::new();
    let mut declared_total: u64 = 0;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|e| format!("Не удалось прочитать архив: {e}"))?;
        let raw_name = entry.name().to_string();
        if raw_name == MANIFEST_NAME {
            continue;
        }
        if raw_name.ends_with('/') {
            continue;
        }
        let parts = safe_entry_components(&raw_name)?;
        if !allowed_top(scope, &parts[0]) {
            return Err(format!(
                "Архив содержит файл вне разрешённых папок: «{raw_name}»."
            ));
        }
        check_backup_entry_limits(&raw_name, entry.size(), entry.compressed_size(), declared_total)?;
        declared_total = declared_total.saturating_add(entry.size());
        items.push(RestoreItem {
            index,
            parts,
            size: entry.size(),
        });
    }

    if items.is_empty() {
        return Ok(BackupRestoreResult {
            restored_files: 0,
            restored_bytes: 0,
            message: "В бэкапе не было файлов — восстановление не потребовалось.".to_string(),
        });
    }

    fs::create_dir_all(instance_dir)
        .map_err(|e| format!("Не удалось создать папку сборки {}: {e}", instance_dir.display()))?;

    // Stage every file first so a failed extraction never leaves the instance
    // half-overwritten. The staging folder is on the same volume, so commit
    // uses cheap atomic renames and keeps originals until the very end.
    let staging = instance_dir.join(format!(
        ".vibauncher-restore-{}-{}",
        std::process::id(),
        now_ms()
    ));
    fs::create_dir_all(&staging)
        .map_err(|e| format!("Не удалось создать временную папку восстановления: {e}"))?;

    let mut staged: Vec<(Vec<String>, u64)> = Vec::with_capacity(items.len());
    let mut staged_bytes = 0u64;
    for item in &items {
        let mut entry = match archive.by_index(item.index) {
            Ok(entry) => entry,
            Err(e) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(format!("Не удалось прочитать архив: {e}"));
            }
        };
        let mut dest = staging.clone();
        for part in &item.parts {
            dest.push(part);
        }
        if let Some(parent) = dest.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                let _ = fs::remove_dir_all(&staging);
                return Err(format!("Не удалось создать папку {}: {e}", parent.display()));
            }
        }
        let mut out = match File::create(&dest) {
            Ok(out) => out,
            Err(e) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(format!("Не удалось записать {}: {e}", dest.display()));
            }
        };
        let label = item.parts.join("/");
        let remaining = MAX_BACKUP_TOTAL_BYTES.saturating_sub(staged_bytes);
        // Enforce caps on the actual streamed bytes, not only declared headers.
        let copy_limit = remaining.min(MAX_BACKUP_ENTRY_BYTES);
        let copied = match copy_backup_entry_limited(&mut entry, &mut out, copy_limit, &label) {
            Ok(copied) => copied,
            Err(err) => {
                drop(out);
                let _ = fs::remove_dir_all(&staging);
                return Err(err);
            }
        };
        drop(out);
        if copied != item.size {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "Размер файла «{label}» в бэкапе не совпал с заголовком архива."
            ));
        }
        staged_bytes = staged_bytes.saturating_add(copied);
        staged.push((item.parts.clone(), copied));
    }

    let rollback_root = staging.join(".rollback");
    let mut committed: Vec<(PathBuf, Option<PathBuf>)> = Vec::with_capacity(staged.len());
    let mut restored_files = 0u64;
    let mut restored_bytes = 0u64;
    for (parts, copied) in &staged {
        let mut staged_file = staging.clone();
        let mut dest = instance_dir.to_path_buf();
        for part in parts {
            staged_file.push(part);
            dest.push(part);
        }
        if let Some(parent) = dest.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                let ok = rollback_restored(&committed);
                if ok {
                    let _ = fs::remove_dir_all(&staging);
                }
                return Err(format!("Не удалось создать папку {}: {e}", parent.display()));
            }
        }
        let backup = if dest.symlink_metadata().is_ok() {
            let mut backup_path = rollback_root.clone();
            for part in parts {
                backup_path.push(part);
            }
            if let Some(parent) = backup_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Err(e) = fs::rename(&dest, &backup_path) {
                let ok = rollback_restored(&committed);
                if ok {
                    let _ = fs::remove_dir_all(&staging);
                }
                return Err(format!(
                    "Не удалось заменить {}: {e}",
                    parts.join("/")
                ));
            }
            Some(backup_path)
        } else {
            None
        };
        if let Err(e) = fs::rename(&staged_file, &dest) {
            if let Some(backup) = &backup {
                let _ = fs::rename(backup, &dest);
            }
            let ok = rollback_restored(&committed);
            if ok {
                let _ = fs::remove_dir_all(&staging);
            }
            return Err(format!(
                "Не удалось восстановить {}: {e}",
                parts.join("/")
            ));
        }
        committed.push((dest, backup));
        restored_files += 1;
        restored_bytes = restored_bytes.saturating_add(*copied);
    }
    let _ = fs::remove_dir_all(&staging);

    Ok(BackupRestoreResult {
        restored_files,
        restored_bytes,
        message: format!("Восстановлено файлов: {restored_files}."),
    })
}

pub fn delete_backup(data_dir: &Path, profile_id: &str, name: &str) -> Result<Vec<BackupEntry>, String> {
    let name = valid_backup_name(name)?;
    let dir = backups_dir(data_dir, profile_id)?;
    let path = dir.join(name);
    if !path.is_file() {
        return Err(format!("Резервная копия «{name}» не найдена."));
    }
    fs::remove_file(&path)
        .map_err(|e| format!("Не удалось удалить резервную копию «{name}»: {e}"))?;
    list_backups(data_dir, profile_id)
}

/// Ensures the backups folder for the profile exists and returns its path.
pub fn ensure_backups_dir(data_dir: &Path, profile_id: &str) -> Result<PathBuf, String> {
    let dir = backups_dir(data_dir, profile_id)?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать папку бэкапов {}: {e}", dir.display()))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-backups-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn profile(id: &str, name: &str) -> Profile {
        Profile {
            id: id.to_string(),
            name: name.to_string(),
            loader: "fabric".to_string(),
            game_version: "1.21.1".to_string(),
            version_id: "fabric-1.21.1".to_string(),
            loader_version: "0.16".to_string(),
            separate_dir: true,
            instance_name: "test".to_string(),
            min_memory_mb: 512,
            max_memory_mb: 2048,
            width: 854,
            height: 480,
            jvm_args: String::new(),
            game_args: String::new(),
        }
    }

    fn zip_names(path: &Path) -> Vec<String> {
        let file = File::open(path).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect()
    }

    fn seed_instance(instance: &Path) {
        fs::create_dir_all(instance.join("saves/World/region")).unwrap();
        fs::create_dir_all(instance.join("config")).unwrap();
        fs::create_dir_all(instance.join("mods")).unwrap();
        fs::create_dir_all(instance.join("resourcepacks")).unwrap();
        fs::create_dir_all(instance.join("shaderpacks")).unwrap();
        fs::create_dir_all(instance.join("screenshots")).unwrap();
        fs::create_dir_all(instance.join("logs")).unwrap();
        fs::create_dir_all(instance.join("crash-reports")).unwrap();
        fs::write(instance.join("saves/World/level.dat"), b"level-data").unwrap();
        fs::write(instance.join("saves/World/region/r.0.0.mca"), b"region").unwrap();
        fs::write(instance.join("saves/World/session.lock"), b"lock").unwrap();
        fs::write(instance.join("config/a.toml"), b"a=1").unwrap();
        fs::write(instance.join("config/b.log"), b"log").unwrap();
        fs::write(instance.join("config/c.part"), b"part").unwrap();
        fs::write(instance.join("options.txt"), b"fov:90").unwrap();
        fs::write(instance.join("servers.dat"), b"servers").unwrap();
        fs::write(instance.join("mods/sodium.jar"), b"sodium").unwrap();
        fs::write(instance.join("resourcepacks/pack.zip"), b"pack").unwrap();
        fs::write(instance.join("shaderpacks/shader.zip"), b"shader").unwrap();
        fs::write(instance.join("screenshots/shot.png"), b"png").unwrap();
        fs::write(instance.join("logs/latest.log"), b"log").unwrap();
        fs::write(instance.join("crash-reports/crash.txt"), b"crash").unwrap();
        fs::write(instance.join("hs_err_pid1.log"), b"hs").unwrap();
    }

    #[test]
    fn create_list_restore_and_delete_backups() {
        let root = temp_dir("flow");
        let data = root.join("data");
        let instance = profiles::instance_dir(&root.join("game"), &profile("p1", "Fabric"));
        seed_instance(&instance);
        let p = profile("p1", "Fabric");

        let light = create_backup(&data, &instance, &p, "light").unwrap();
        assert!(light.name.starts_with("backup-") && light.name.ends_with(".zip"));
        assert_eq!(light.scope, "light");
        assert!(light.manifest_ok);
        assert_eq!(light.profile_name, "Fabric");
        assert_eq!(light.game_version, "1.21.1");
        assert_eq!(light.loader, "fabric");
        // saves/World/level.dat, saves/World/region/r.0.0.mca, config/a.toml, options.txt, servers.dat
        assert_eq!(light.files, 5);
        assert!(light.size_bytes > 0);
        assert_eq!(light.unpacked_bytes, 10 + 6 + 3 + 6 + 7);
        assert!(light.created_ms > 0);

        let light_zip = data.join("backups/p1").join(&light.name);
        let names = zip_names(&light_zip);
        assert!(names.contains(&MANIFEST_NAME.to_string()));
        assert!(names.contains(&"saves/World/level.dat".to_string()));
        assert!(names.contains(&"saves/World/region/r.0.0.mca".to_string()));
        assert!(names.contains(&"config/a.toml".to_string()));
        assert!(names.contains(&"options.txt".to_string()));
        assert!(names.contains(&"servers.dat".to_string()));
        for excluded in [
            "mods/sodium.jar",
            "resourcepacks/pack.zip",
            "shaderpacks/shader.zip",
            "screenshots/shot.png",
            "logs/latest.log",
            "crash-reports/crash.txt",
            "hs_err_pid1.log",
            "saves/World/session.lock",
            "config/b.log",
            "config/c.part",
        ] {
            assert!(!names.contains(&excluded.to_string()), "{excluded} must be excluded");
        }

        let full = create_backup(&data, &instance, &p, "full").unwrap();
        assert_ne!(full.name, light.name, "backups in the same second get unique names");
        assert_eq!(full.scope, "full");
        // light (5) + mods/sodium.jar, resourcepacks/pack.zip, shaderpacks/shader.zip
        assert_eq!(full.files, 8);
        let full_names = zip_names(&data.join("backups/p1").join(&full.name));
        assert!(full_names.contains(&"mods/sodium.jar".to_string()));
        assert!(full_names.contains(&"resourcepacks/pack.zip".to_string()));
        assert!(full_names.contains(&"shaderpacks/shader.zip".to_string()));
        assert!(!full_names.contains(&"screenshots/shot.png".to_string()));
        assert!(!full_names.contains(&"logs/latest.log".to_string()));

        let list = list_backups(&data, "p1").unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|b| b.manifest_ok));
        assert_eq!(list.iter().map(|b| b.files).sum::<u64>(), 13);

        // Unknown scope.
        assert!(create_backup(&data, &instance, &p, "everything").is_err());
        // Other profile sees no backups and cannot restore this one.
        assert!(list_backups(&data, "p2").unwrap().is_empty());
        assert!(restore_backup(&data, &instance, "p2", &light.name).is_err());
        // Invalid profile ids / names.
        assert!(list_backups(&data, "../x").is_err());
        assert!(create_backup(&data, &instance, &profile("../x", "Bad"), "light").is_err());
        assert!(restore_backup(&data, &instance, "p1", "../x.zip").is_err());
        assert!(delete_backup(&data, "p1", "not-a-backup.zip").is_err());

        // Damage the instance, then restore the light backup.
        fs::remove_file(instance.join("saves/World/level.dat")).unwrap();
        fs::write(instance.join("options.txt"), b"fov:30").unwrap();
        fs::remove_dir_all(instance.join("saves/World/region")).unwrap();
        let restored = restore_backup(&data, &instance, "p1", &light.name).unwrap();
        assert_eq!(restored.restored_files, 5);
        assert_eq!(restored.restored_bytes, 32);
        assert!(restored.message.contains("5"));
        assert_eq!(fs::read(instance.join("saves/World/level.dat")).unwrap(), b"level-data");
        assert_eq!(fs::read(instance.join("saves/World/region/r.0.0.mca")).unwrap(), b"region");
        assert_eq!(fs::read(instance.join("options.txt")).unwrap(), b"fov:90");
        // Files not in the backup stay untouched.
        assert!(instance.join("mods/sodium.jar").is_file());
        assert!(instance.join("screenshots/shot.png").is_file());

        // Restoring full backup also brings mods back.
        fs::remove_file(instance.join("mods/sodium.jar")).unwrap();
        let restored_full = restore_backup(&data, &instance, "p1", &full.name).unwrap();
        assert_eq!(restored_full.restored_files, 8);
        assert_eq!(fs::read(instance.join("mods/sodium.jar")).unwrap(), b"sodium");

        // Delete.
        let left = delete_backup(&data, "p1", &light.name).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, full.name);
        assert!(delete_backup(&data, "p1", &light.name).is_err());
        let left = delete_backup(&data, "p1", &full.name).unwrap();
        assert!(left.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_backup_fails_for_empty_or_missing_instance() {
        let root = temp_dir("empty");
        let data = root.join("data");
        let instance = root.join("instance");
        let p = profile("p1", "Empty");
        assert!(create_backup(&data, &instance, &p, "light").is_err());
        fs::create_dir_all(instance.join("screenshots")).unwrap();
        fs::write(instance.join("screenshots/x.png"), b"png").unwrap();
        assert!(create_backup(&data, &instance, &p, "full").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    fn write_raw_zip(path: &Path, entries: &[(&str, &[u8])]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let file = File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn manifest_json(profile_id: &str, scope: &str) -> String {
        serde_json::to_string(&BackupManifest {
            version: MANIFEST_VERSION,
            profile_id: profile_id.to_string(),
            profile_name: "Test".to_string(),
            game_version: "1.21.1".to_string(),
            loader: "fabric".to_string(),
            scope: scope.to_string(),
            created_at_ms: 1_700_000_000_000,
            files: 1,
            total_bytes: 4,
            auto: false,
        })
        .unwrap()
    }

    #[test]
    fn restore_rejects_zip_slip_disallowed_entries_and_bad_manifests() {
        let root = temp_dir("unsafe");
        let data = root.join("data");
        let instance = root.join("game/instances/inst");
        fs::create_dir_all(&instance).unwrap();
        let dir = data.join("backups/p1");
        let manifest = manifest_json("p1", "light");

        // Zip-slip entry.
        write_raw_zip(
            &dir.join("backup-20260101-000001.zip"),
            &[
                (MANIFEST_NAME, manifest.as_bytes()),
                ("../evil.txt", b"evil"),
            ],
        );
        assert!(restore_backup(&data, &instance, "p1", "backup-20260101-000001.zip").is_err());
        assert!(!root.join("game/instances/evil.txt").exists());
        assert!(!instance.join("evil.txt").exists());

        // Absolute / drive path.
        write_raw_zip(
            &dir.join("backup-20260101-000002.zip"),
            &[
                (MANIFEST_NAME, manifest.as_bytes()),
                ("C:/evil.txt", b"evil"),
            ],
        );
        assert!(restore_backup(&data, &instance, "p1", "backup-20260101-000002.zip").is_err());

        // Disallowed top-level entry for the light scope.
        write_raw_zip(
            &dir.join("backup-20260101-000003.zip"),
            &[
                (MANIFEST_NAME, manifest.as_bytes()),
                ("mods/sodium.jar", b"mod"),
            ],
        );
        assert!(restore_backup(&data, &instance, "p1", "backup-20260101-000003.zip").is_err());
        assert!(!instance.join("mods/sodium.jar").exists());

        // Missing manifest.
        write_raw_zip(
            &dir.join("backup-20260101-000004.zip"),
            &[("options.txt", b"fov:90")],
        );
        assert!(restore_backup(&data, &instance, "p1", "backup-20260101-000004.zip").is_err());
        assert!(!instance.join("options.txt").exists());
        let listed = list_backups(&data, "p1").unwrap();
        let no_manifest = listed.iter().find(|b| b.name.ends_with("000004.zip")).unwrap();
        assert!(!no_manifest.manifest_ok);
        assert_eq!(no_manifest.scope, "unknown");

        // Valid archive with a nested config file still restores.
        write_raw_zip(
            &dir.join("backup-20260101-000005.zip"),
            &[
                (MANIFEST_NAME, manifest.as_bytes()),
                ("config/nested/deep.toml", b"ok"),
                ("saves/", b""),
            ],
        );
        let res = restore_backup(&data, &instance, "p1", "backup-20260101-000005.zip").unwrap();
        assert_eq!(res.restored_files, 1);
        assert_eq!(fs::read(instance.join("config/nested/deep.toml")).unwrap(), b"ok");
        let _ = fs::remove_dir_all(&root);
    }
}
