use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::models::DEFAULT_VERSION_ID;

pub const PROFILES_FILE_NAME: &str = "profiles.json";

fn default_loader() -> String {
    "vanilla".to_string()
}
fn default_min_mem() -> u32 {
    1024
}
fn default_max_mem() -> u32 {
    4096
}
fn default_width() -> u32 {
    854
}
fn default_height() -> u32 {
    480
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// `vanilla`, `fabric`, `forge`, `quilt`, `neoforge` or `optifine`.
    #[serde(default = "default_loader")]
    pub loader: String,
    /// Base Minecraft version (e.g. `26.3`).
    #[serde(default)]
    pub game_version: String,
    /// Version id used for launch: vanilla id or loader id (`fabric-loader-0.20.1-26.3`, ...).
    #[serde(default)]
    pub version_id: String,
    #[serde(default)]
    pub loader_version: String,
    #[serde(default)]
    pub separate_dir: bool,
    #[serde(default)]
    pub instance_name: String,
    #[serde(default = "default_min_mem")]
    pub min_memory_mb: u32,
    #[serde(default = "default_max_mem")]
    pub max_memory_mb: u32,
    /// 0 means "use the game's default window size".
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    /// Extra JVM arguments (space separated, quotes supported).
    #[serde(default)]
    pub jvm_args: String,
    /// Extra game arguments appended after the standard ones.
    #[serde(default)]
    pub game_args: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            loader: default_loader(),
            game_version: DEFAULT_VERSION_ID.to_string(),
            version_id: DEFAULT_VERSION_ID.to_string(),
            loader_version: String::new(),
            separate_dir: true,
            instance_name: String::new(),
            min_memory_mb: default_min_mem(),
            max_memory_mb: default_max_mem(),
            width: default_width(),
            height: default_height(),
            jvm_args: String::new(),
            game_args: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilesFile {
    #[serde(default)]
    pub active_id: String,
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

pub fn default_profile() -> Profile {
    Profile {
        id: "default".to_string(),
        name: "По умолчанию".to_string(),
        ..Profile::default()
    }
}

pub fn profiles_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PROFILES_FILE_NAME)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn ensure_loaded_profile(profile: &mut Profile) {
    profile.name = profile.name.trim().to_string();
    if profile.name.is_empty() {
        profile.name = "Профиль".to_string();
    }
    let loader = profile.loader.trim().to_ascii_lowercase();
    profile.loader = match loader.as_str() {
        "fabric" => "fabric".to_string(),
        "forge" => "forge".to_string(),
        "quilt" => "quilt".to_string(),
        "neoforge" => "neoforge".to_string(),
        "optifine" => "optifine".to_string(),
        _ => "vanilla".to_string(),
    };
    profile.game_version = profile.game_version.trim().to_string();
    profile.version_id = profile.version_id.trim().to_string();
    if profile.version_id.is_empty() {
        profile.version_id = if profile.game_version.is_empty() {
            DEFAULT_VERSION_ID.to_string()
        } else {
            profile.game_version.clone()
        };
    }
    if profile.game_version.is_empty() {
        profile.game_version = profile.version_id.clone();
    }
    if profile.id.is_empty() {
        profile.id = format!("p{}", now_ms());
    }
    if profile.min_memory_mb < 256 {
        profile.min_memory_mb = default_min_mem();
    }
    if profile.max_memory_mb < 256 {
        profile.max_memory_mb = default_max_mem();
    }
    if profile.min_memory_mb > profile.max_memory_mb {
        std::mem::swap(&mut profile.min_memory_mb, &mut profile.max_memory_mb);
    }
    if profile.max_memory_mb > 65536 {
        profile.max_memory_mb = 65536;
    }
    if profile.width > 0 && !(100..=7680).contains(&profile.width) {
        profile.width = default_width();
    }
    if profile.height > 0 && !(100..=7680).contains(&profile.height) {
        profile.height = default_height();
    }
}

fn preserve_corrupt_profiles(path: &Path) {
    let backup = path.with_extension(format!("json.corrupt-{}", now_ms()));
    if fs::rename(path, &backup).is_err() {
        let _ = fs::copy(path, &backup);
    }
}

/// Loads saved profiles. A missing file means first run (no builds yet); a
/// broken file is kept as `profiles.json.corrupt-<ms>` and the list starts empty.
pub fn load_profiles(data_dir: &Path) -> ProfilesFile {
    let path = profiles_path(data_dir);
    let parsed = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<ProfilesFile>(&raw).ok());
    let mut file = match parsed {
        Some(file) => file,
        None => {
            if path.is_file() {
                preserve_corrupt_profiles(&path);
            }
            ProfilesFile {
                active_id: String::new(),
                profiles: Vec::new(),
            }
        }
    };
    for p in &mut file.profiles {
        ensure_loaded_profile(p);
    }
    if !file.profiles.iter().any(|p| p.id == file.active_id) {
        file.active_id = file.profiles.first().map(|p| p.id.clone()).unwrap_or_default();
    }
    file
}

pub fn save_profiles(data_dir: &Path, file: &ProfilesFile) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(file)
        .map_err(|e| format!("Ошибка сериализации профилей: {e}"))?;
    let path = profiles_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось сохранить профили: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Не удалось сохранить профили: {e}"))?;
    Ok(())
}

fn sanitize_slug(input: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in input.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_alphanumeric() {
            out.push(ch);
        } else if (ch == ' ' || ch == '.') && !out.ends_with('_') {
            out.push('_');
        }
        if out.chars().count() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        fallback.to_string()
    } else {
        trimmed
    }
}

/// Instance directory for a profile: shared game dir by default, or
/// `<game_dir>/instances/<name>` when `separateDir` is enabled.
pub fn instance_dir(game_dir: &Path, profile: &Profile) -> PathBuf {
    if profile.separate_dir {
        let base = if profile.instance_name.trim().is_empty() {
            profile.id.as_str()
        } else {
            profile.instance_name.trim()
        };
        let slug = sanitize_slug(base, &sanitize_slug(&profile.id, "profile"));
        game_dir.join("instances").join(slug)
    } else {
        game_dir.to_path_buf()
    }
}

/// Adds or updates a profile. Returns the normalized profile file.
pub fn upsert_profile(data_dir: &Path, mut profile: Profile) -> Result<ProfilesFile, String> {
    let mut file = load_profiles(data_dir);
    profile.name = profile.name.trim().to_string();
    if profile.name.is_empty() {
        return Err("Укажите название профиля.".to_string());
    }
    if profile.name.chars().count() > 60 {
        return Err("Название профиля слишком длинное (максимум 60 символов).".to_string());
    }
    let is_new = profile.id.trim().is_empty();
    if is_new {
        profile.id = format!("p{}", now_ms());
    } else {
        profile.id = sanitize_slug(&profile.id, &format!("p{}", now_ms()));
    }
    ensure_loaded_profile(&mut profile);
    if let Some(existing) = file.profiles.iter_mut().find(|p| p.id == profile.id) {
        *existing = profile;
    } else {
        file.profiles.push(profile);
    }
    if !file.profiles.iter().any(|p| p.id == file.active_id) {
        file.active_id = file.profiles.first().map(|p| p.id.clone()).unwrap_or_default();
    }
    save_profiles(data_dir, &file)?;
    Ok(file)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateProfileResult {
    pub profiles: ProfilesFile,
    pub profile: Profile,
    /// Whether the separate instance folder was copied as well.
    pub copied: bool,
}

fn copy_base_name(name: &str) -> String {
    let mut base = name.trim();
    if base.ends_with(')') {
        if let Some(pos) = base.rfind(" (копия") {
            let suffix = &base[pos..];
            // Only strip our own suffix: " (копия)" or " (копия N)".
            let inner = suffix
                .trim_start_matches(" (копия")
                .trim_end_matches(')')
                .trim();
            if inner.is_empty() || inner.chars().all(|c| c.is_ascii_digit()) {
                base = base[..pos].trim_end();
            }
        }
    }
    if base.is_empty() {
        "Сборка".to_string()
    } else {
        base.to_string()
    }
}

fn copy_candidate_name(base: &str, attempt: u32) -> String {
    let suffix = if attempt <= 1 {
        " (копия)".to_string()
    } else {
        format!(" (копия {attempt})")
    };
    let max_base = 60usize.saturating_sub(suffix.chars().count());
    let mut truncated: String = base.chars().take(max_base).collect();
    truncated = truncated.trim_end().to_string();
    if truncated.is_empty() {
        truncated = "Сборка".to_string();
    }
    format!("{truncated}{suffix}")
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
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
            copy_dir_recursive(&from, &to)?;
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

/// Creates a copy of a profile: a new tile «Название (копия)» with a unique id
/// and, when the source uses a separate instance folder, a full copy of that
/// folder (mods, resource packs, saves, configs, ...). Shared `versions/` and
/// `libraries/` in the game folder are not duplicated. The active profile stays
/// unchanged.
pub fn duplicate_profile(
    data_dir: &Path,
    game_dir: &Path,
    id: &str,
) -> Result<DuplicateProfileResult, String> {
    let mut file = load_profiles(data_dir);
    let source = file
        .profiles
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or_else(|| "Сборка не найдена.".to_string())?;

    let base_name = copy_base_name(&source.name);
    let source_dir = profiles_instance_dir_if_separate(game_dir, &source);
    let occupied: Vec<String> = file
        .profiles
        .iter()
        .map(|p| profiles_instance_dir_if_separate(game_dir, p))
        .flatten()
        .map(|p| p.to_string_lossy().to_lowercase())
        .collect();

    let mut chosen_name = String::new();
    let mut chosen_dir: Option<PathBuf> = None;
    for attempt in 1..=1000u32 {
        let candidate = copy_candidate_name(&base_name, attempt);
        let lower = candidate.to_lowercase();
        if file
            .profiles
            .iter()
            .any(|p| p.name.trim().to_lowercase() == lower)
        {
            continue;
        }
        if source.separate_dir {
            let mut probe = source.clone();
            probe.instance_name = candidate.clone();
            let dest = instance_dir(game_dir, &probe);
            let dest_key = dest.to_string_lossy().to_lowercase();
            if occupied.iter().any(|p| p == &dest_key) || dest.exists() {
                continue;
            }
            chosen_dir = Some(dest);
        }
        chosen_name = candidate;
        break;
    }
    if chosen_name.is_empty() {
        return Err("Не удалось подобрать свободное имя для копии сборки.".to_string());
    }

    let stamp = now_ms();
    let mut new_id = format!("p{stamp}");
    let mut n = 1u32;
    while file.profiles.iter().any(|p| p.id == new_id) || new_id == source.id {
        n += 1;
        new_id = format!("p{stamp}_{n}");
    }

    let mut copy = source.clone();
    copy.id = new_id;
    copy.name = chosen_name.clone();
    copy.instance_name = chosen_name;

    let mut copied = false;
    if let (Some(src_dir), Some(dst_dir)) = (source_dir, chosen_dir) {
        if src_dir.is_dir() {
            if let Err(err) = copy_dir_recursive(&src_dir, &dst_dir) {
                let _ = fs::remove_dir_all(&dst_dir);
                return Err(err);
            }
            copied = true;
        }
    }

    file.profiles.push(copy.clone());
    if let Err(err) = save_profiles(data_dir, &file) {
        if copied {
            if let Some(dst_dir) = file
                .profiles
                .iter()
                .find(|p| p.id == copy.id)
                .and_then(|p| profiles_instance_dir_if_separate(game_dir, p))
            {
                let _ = fs::remove_dir_all(&dst_dir);
            }
        }
        return Err(err);
    }
    Ok(DuplicateProfileResult {
        profiles: file,
        profile: copy,
        copied,
    })
}

/// Returns the instance folder only for profiles with `separateDir` enabled.
fn profiles_instance_dir_if_separate(game_dir: &Path, profile: &Profile) -> Option<PathBuf> {
    if profile.separate_dir {
        Some(instance_dir(game_dir, profile))
    } else {
        None
    }
}

pub fn delete_profile(data_dir: &Path, id: &str) -> Result<ProfilesFile, String> {
    let mut file = load_profiles(data_dir);
    file.profiles.retain(|p| p.id != id);
    if !file.profiles.iter().any(|p| p.id == file.active_id) {
        file.active_id = file.profiles.first().map(|p| p.id.clone()).unwrap_or_default();
    }
    save_profiles(data_dir, &file)?;
    Ok(file)
}

pub fn set_active(data_dir: &Path, id: &str) -> Result<ProfilesFile, String> {
    let mut file = load_profiles(data_dir);
    if !file.profiles.iter().any(|p| p.id == id) {
        return Err("Профиль не найден.".to_string());
    }
    file.active_id = id.to_string();
    save_profiles(data_dir, &file)?;
    Ok(file)
}

/// Splits a command-line string into arguments, honoring single/double quotes.
pub fn split_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quote: Option<char> = None;
    let mut has_token = false;
    for ch in input.chars() {
        match in_quote {
            Some(q) => {
                if ch == q {
                    in_quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    in_quote = Some(ch);
                    has_token = true;
                } else if ch.is_whitespace() {
                    if has_token || !current.is_empty() {
                        args.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                } else {
                    current.push(ch);
                    has_token = true;
                }
            }
        }
    }
    if has_token || !current.is_empty() {
        args.push(current);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("vibauncher-profiles-{}-{stamp}", std::process::id()))
    }

    #[test]
    fn last_profile_can_be_deleted_and_recreated() {
        let dir = temp_dir();
        let _ = fs::remove_dir_all(&dir);
        // First run: no saved profiles, so no «По умолчанию» build appears.
        let initial = load_profiles(&dir);
        assert!(initial.profiles.is_empty());

        let new_profile = Profile {
            id: String::new(),
            name: "Первая сборка".to_string(),
            ..default_profile()
        };
        let added = upsert_profile(&dir, new_profile).unwrap();
        assert_eq!(added.profiles.len(), 1);
        let only_id = added.profiles[0].id.clone();

        let after = delete_profile(&dir, &only_id).unwrap();
        assert!(after.profiles.is_empty());
        assert!(after.active_id.is_empty());

        // An empty saved list stays empty on the next load (no silent re-creation).
        let reloaded = load_profiles(&dir);
        assert!(reloaded.profiles.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_profiles_file_is_preserved() {
        let dir = temp_dir();
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = profiles_path(&dir);
        fs::write(&path, "{not json").unwrap();

        let loaded = load_profiles(&dir);
        assert!(loaded.profiles.is_empty());
        assert!(!path.exists());
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().starts_with("profiles.json.corrupt-"))
                    .unwrap_or(false)
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), "{not json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_profile_copies_instance_folder_and_picks_unique_names() {
        let dir = temp_dir();
        let game_dir = temp_dir();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&game_dir);

        let added = upsert_profile(
            &dir,
            Profile {
                id: String::new(),
                name: "Моя сборка".to_string(),
                separate_dir: true,
                instance_name: "Моя сборка".to_string(),
                ..default_profile()
            },
        )
        .unwrap();
        let source = added
            .profiles
            .iter()
            .find(|p| p.name == "Моя сборка")
            .unwrap()
            .clone();
        let source_dir = instance_dir(&game_dir, &source);
        fs::create_dir_all(source_dir.join("mods")).unwrap();
        fs::create_dir_all(source_dir.join("saves\\world")).unwrap();
        fs::write(source_dir.join("mods\\example.jar"), b"mod").unwrap();
        fs::write(source_dir.join("saves\\world\\level.dat"), b"level").unwrap();
        fs::write(source_dir.join("options.txt"), b"opt").unwrap();

        let first = duplicate_profile(&dir, &game_dir, &source.id).unwrap();
        assert!(first.copied);
        assert_eq!(first.profile.name, "Моя сборка (копия)");
        assert_eq!(first.profile.instance_name, "Моя сборка (копия)");
        assert_ne!(first.profile.id, source.id);
        // Active profile stays unchanged.
        assert_eq!(first.profiles.active_id, added.active_id);
        let first_dir = instance_dir(&game_dir, &first.profile);
        assert_eq!(first_dir, game_dir.join("instances").join("Моя_сборка_копия"));
        assert!(first_dir.join("mods\\example.jar").is_file());
        assert!(first_dir.join("saves\\world\\level.dat").is_file());
        assert!(first_dir.join("options.txt").is_file());
        // Source stays intact.
        assert!(source_dir.join("mods\\example.jar").is_file());

        let second = duplicate_profile(&dir, &game_dir, &source.id).unwrap();
        assert!(second.copied);
        assert_eq!(second.profile.name, "Моя сборка (копия 2)");
        let second_dir = instance_dir(&game_dir, &second.profile);
        assert_eq!(
            second_dir,
            game_dir.join("instances").join("Моя_сборка_копия_2")
        );
        assert!(second_dir.join("mods\\example.jar").is_file());

        // Duplicating a copy keeps a single suffix and increments it.
        let third = duplicate_profile(&dir, &game_dir, &first.profile.id).unwrap();
        assert_eq!(third.profile.name, "Моя сборка (копия 3)");
        assert_eq!(third.profiles.profiles.len(), 4);

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&game_dir);
    }

    #[test]
    fn duplicate_profile_without_separate_dir_does_not_copy_files() {
        let dir = temp_dir();
        let game_dir = temp_dir();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&game_dir);
        let added = upsert_profile(
            &dir,
            Profile {
                id: String::new(),
                name: "Общая".to_string(),
                separate_dir: false,
                ..default_profile()
            },
        )
        .unwrap();
        let source = added
            .profiles
            .iter()
            .find(|p| p.name == "Общая")
            .unwrap()
            .clone();
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("marker.txt"), b"x").unwrap();
        let res = duplicate_profile(&dir, &game_dir, &source.id).unwrap();
        assert!(!res.copied);
        assert_eq!(res.profile.name, "Общая (копия)");
        assert!(res.profiles.profiles.iter().any(|p| p.id == res.profile.id));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&game_dir);
    }
}
