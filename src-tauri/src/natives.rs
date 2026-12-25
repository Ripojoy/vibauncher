use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use zip::ZipArchive;

use crate::models::{current_arch, current_os_name, Library};

const MARKER_NAME: &str = ".launcher-natives.json";

#[derive(Debug, Serialize, Deserialize)]
struct NativesMarker {
    libraries: Vec<String>,
    files: BTreeMap<String, String>,
}

fn sha1_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn should_extract_entry(entry_name: &str, excludes: &[String]) -> bool {
    if excludes.iter().any(|prefix| entry_name.starts_with(prefix)) {
        return false;
    }
    if entry_name.contains("META-INF/") {
        return false;
    }
    if entry_name.ends_with('/') || entry_name.ends_with(".sha1") || entry_name.ends_with(".git") {
        return false;
    }
    if !entry_name.contains('/') {
        return true;
    }
    let mut parts = entry_name.split('/');
    let os_name = parts.next().unwrap_or("");
    let arch_raw = parts.next().unwrap_or("");
    let arch = if arch_raw == "ia32" { "x86" } else { arch_raw };
    os_name == current_os_name() && arch == current_arch()
}

fn is_marker_valid(native_root: &Path, included_libs: &[String]) -> bool {
    let marker_path = native_root.join(MARKER_NAME);
    let Ok(raw) = fs::read_to_string(marker_path) else {
        return false;
    };
    let Ok(marker) = serde_json::from_str::<NativesMarker>(&raw) else {
        return false;
    };
    let mut saved_libs = marker.libraries;
    saved_libs.sort();
    if saved_libs != included_libs {
        return false;
    }
    for (file, expected_sha1) in &marker.files {
        let full = native_root.join(file);
        if !full.is_file() {
            return false;
        }
        let Ok(actual) = sha1_file(&full) else {
            return false;
        };
        if actual != *expected_sha1 {
            return false;
        }
    }
    true
}

fn extract_jar(jar_path: &Path, dest_dir: &Path, excludes: &[String]) -> Result<Vec<String>, String> {
    let file = File::open(jar_path)
        .map_err(|e| format!("Не удалось открыть native jar {}: {e}", jar_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("Не удалось прочитать zip {}: {e}", jar_path.display()))?;

    let mut copied = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Ошибка чтения записи архива {}: {e}", jar_path.display()))?;
        let name = entry.name().to_string();
        if !should_extract_entry(&name, excludes) {
            continue;
        }
        let Some(base) = Path::new(&name).file_name() else {
            continue;
        };
        let base_str = base.to_string_lossy().into_owned();
        let target = dest_dir.join(&base_str);
        let mut out = File::create(&target)
            .map_err(|e| format!("Не удалось записать native-файл {}: {e}", target.display()))?;
        io::copy(&mut entry, &mut out)
            .map_err(|e| format!("Не удалось распаковать native-файл {}: {e}", target.display()))?;
        copied.push(base_str);
    }
    Ok(copied)
}

/// Ensures all required native libraries for the current platform are extracted
/// into `native_root`. Uses `.launcher-natives.json` cache to skip repeat work.
pub fn ensure_natives(
    libraries_dir: &Path,
    native_root: &Path,
    native_libs: &[(&Library, String)],
) -> Result<(), String> {
    fs::create_dir_all(native_root)
        .map_err(|e| format!("Не удалось создать папку нативов: {e}"))?;

    let mut included_libs: Vec<String> = native_libs.iter().map(|(l, _)| l.name.clone()).collect();
    included_libs.sort();

    if is_marker_valid(native_root, &included_libs) {
        return Ok(());
    }

    let mut extracted = HashSet::new();
    for (lib, rel_path) in native_libs {
        let jar_path = libraries_dir.join(rel_path);
        if !jar_path.is_file() {
            return Err(format!(
                "Отсутствует native-библиотека {}: {}",
                lib.name,
                jar_path.display()
            ));
        }
        let excludes = lib
            .extract
            .as_ref()
            .map(|e| e.exclude.as_slice())
            .unwrap_or(&[]);
        for file in extract_jar(&jar_path, native_root, excludes)? {
            extracted.insert(file);
        }
    }

    let mut files = BTreeMap::new();
    for file in extracted {
        let hash = sha1_file(&native_root.join(&file))
            .map_err(|e| format!("Не удалось посчитать SHA1 для {file}: {e}"))?;
        files.insert(file, hash);
    }

    let marker = NativesMarker {
        libraries: included_libs,
        files,
    };
    let json = serde_json::to_string_pretty(&marker)
        .map_err(|e| format!("Ошибка сериализации маркера нативов: {e}"))?;
    fs::write(native_root.join(MARKER_NAME), json)
        .map_err(|e| format!("Не удалось сохранить маркер нативов: {e}"))?;

    Ok(())
}
