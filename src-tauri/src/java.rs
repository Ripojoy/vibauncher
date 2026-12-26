use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use zip::ZipArchive;

use crate::models::{
    DownloadUrlEntry, JavaInfo, JavaSearchResult, ProgressPayload, REQUIRED_JAVA_MAJOR_DEFAULT,
};

pub const ORACLE_DOWNLOAD_URL: &str = "https://www.oracle.com/java/technologies/downloads/";

const MAX_JRE_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 50_000;
const MAX_ZIP_ENTRY_UNCOMPRESSED: u64 = 512 * 1024 * 1024;
const MAX_ZIP_TOTAL_UNCOMPRESSED: u64 = 8 * 1024 * 1024 * 1024;
const MAX_ZIP_COMPRESSION_RATIO: u64 = 200;

pub fn reference_download_urls(required_major: u32) -> Vec<DownloadUrlEntry> {
    vec![
        DownloadUrlEntry {
            name: format!("Eclipse Temurin {required_major} (adoptium.net)"),
            url: format!(
                "https://adoptium.net/temurin/releases/?version={required_major}&os=windows&arch=x64"
            ),
        },
        DownloadUrlEntry {
            name: format!("Oracle JDK {required_major}"),
            url: ORACLE_DOWNLOAD_URL.to_string(),
        },
    ]
}

/// True when the URL is one of the download links we generate for any Java major.
pub fn is_reference_download_url(url: &str) -> bool {
    if url == ORACLE_DOWNLOAD_URL {
        return true;
    }
    (6..=40).any(|major| {
        url == format!(
            "https://adoptium.net/temurin/releases/?version={major}&os=windows&arch=x64"
        )
    })
}

fn download_hint(required_major: u32) -> String {
    format!(
        "Java {required_major} не найдена. Установите JDK {required_major}, например Eclipse Temurin: \
         https://adoptium.net/temurin/releases/?version={required_major}&os=windows&arch=x64 \
         (или Oracle JDK: https://www.oracle.com/java/technologies/downloads/), \
         затем перезапустите лаунчер."
    )
}

fn java_exe_in(dir: &Path) -> Option<PathBuf> {
    let candidates: [&str; 2] = if cfg!(windows) {
        ["bin/java.exe", "java.exe"]
    } else {
        ["bin/java", "java"]
    };
    candidates
        .iter()
        .map(|rel| dir.join(rel))
        .find(|p| p.is_file())
}

fn from_java_home() -> Vec<PathBuf> {
    let Ok(home) = std::env::var("JAVA_HOME") else {
        return Vec::new();
    };
    let home_path = PathBuf::from(home);
    let mut out = Vec::new();
    if let Some(p) = java_exe_in(&home_path) {
        out.push(p);
    }
    if let Some(parent) = home_path.parent() {
        if let Some(p) = java_exe_in(parent) {
            out.push(p);
        }
    }
    out
}

fn from_known_dirs() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let pf = PathBuf::from(pf);
            for sub in [
                "Java",
                "Eclipse Adoptium",
                "Microsoft",
                "Zulu",
                "Amazon Corretto",
                "BellSoft",
            ] {
                roots.push(pf.join(sub));
            }
        }
        if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
            roots.push(PathBuf::from(pf86).join("Java"));
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let programs = PathBuf::from(local).join("Programs");
            roots.push(programs.join("Eclipse Adoptium"));
            roots.push(programs.join("Microsoft"));
        }
    } else if cfg!(target_os = "macos") {
        roots.push(PathBuf::from("/Library/Java/JavaVirtualMachines"));
    } else {
        roots.push(PathBuf::from("/usr/lib/jvm"));
    }

    let mut found = Vec::new();
    for root in roots {
        let Ok(read_dir) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = read_dir
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| e.path())
            .collect();
        entries.sort();
        for dir in entries {
            if let Some(exe) = java_exe_in(&dir) {
                found.push(exe);
            }
            // macOS JDK bundles keep java under Contents/Home/bin/java.
            if cfg!(target_os = "macos") {
                if let Some(exe) = java_exe_in(&dir.join("Contents/Home")) {
                    found.push(exe);
                }
            }
        }
    }
    found
}

fn from_path() -> Vec<PathBuf> {
    let Ok(raw) = std::env::var("PATH") else {
        return Vec::new();
    };
    let exe_name = if cfg!(windows) { "java.exe" } else { "java" };
    std::env::split_paths(&raw)
        .map(|dir| dir.join(exe_name))
        .filter(|p| p.is_file())
        .collect()
}

pub fn probe_java(exe_path: &Path) -> Option<JavaInfo> {
    let mut cmd = Command::new(exe_path);
    cmd.arg("-version");

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd.output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );

    let version = extract_quoted_version(&combined)?;
    let mut parts = version.split('.');
    let mut major: u32 = parts.next()?.parse().ok()?;
    if major == 1 {
        // Legacy numbering: 1.8 -> Java 8.
        major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    }
    let version_line = combined
        .lines()
        .find(|l| l.contains("version"))
        .unwrap_or("")
        .trim()
        .to_string();

    Some(JavaInfo {
        path: exe_path.to_string_lossy().into_owned(),
        major,
        version,
        version_line,
    })
}

fn extract_quoted_version(text: &str) -> Option<String> {
    let idx = text.find("version \"")?;
    let rest = &text[idx + "version \"".len()..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn collect_java_exes(root: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth == 0 {
        return;
    }
    if let Some(exe) = java_exe_in(root) {
        out.push(exe);
        return;
    }
    let Ok(read_dir) = fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    entries.sort();
    for dir in entries {
        collect_java_exes(&dir, depth - 1, out);
    }
}

fn from_extra_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        collect_java_exes(root, 6, &mut out);
    }
    out
}

fn find_java_in_tree(root: &Path, depth: u32) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    if let Some(exe) = java_exe_in(root) {
        return Some(exe);
    }
    let Ok(read_dir) = fs::read_dir(root) else {
        return None;
    };
    let mut entries: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    entries.sort();
    for dir in entries {
        if let Some(exe) = find_java_in_tree(&dir, depth - 1) {
            return Some(exe);
        }
    }
    None
}

pub fn find_java_with_roots(
    required_major: Option<u32>,
    extra_roots: &[PathBuf],
) -> JavaSearchResult {
    let req = required_major.unwrap_or(REQUIRED_JAVA_MAJOR_DEFAULT);
    let mut candidates = from_java_home();
    candidates.extend(from_known_dirs());
    candidates.extend(from_path());
    candidates.extend(from_extra_roots(extra_roots));

    let mut seen = HashSet::new();
    let mut probed = Vec::new();
    for candidate in candidates {
        let key = candidate.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        if let Some(info) = probe_java(&candidate) {
            probed.push(info);
        }
    }

    let mut satisfying: Vec<(usize, &JavaInfo)> = probed
        .iter()
        .enumerate()
        .filter(|(_, info)| info.major >= req)
        .collect();
    // Prefer the closest compatible major (e.g. Java 8 for old versions when 8 and 25 are installed).
    satisfying.sort_by(|a, b| a.1.major.cmp(&b.1.major).then_with(|| a.0.cmp(&b.0)));

    if let Some((_, best)) = satisfying.first() {
        return JavaSearchResult {
            found: true,
            required_major: req,
            path: Some(best.path.clone()),
            major: Some(best.major),
            version: Some(best.version.clone()),
            version_line: Some(best.version_line.clone()),
            probed,
            hint: None,
            download_urls: Vec::new(),
        };
    }

    JavaSearchResult {
        found: false,
        required_major: req,
        path: None,
        major: None,
        version: None,
        version_line: None,
        probed,
        hint: Some(download_hint(req)),
        download_urls: reference_download_urls(req),
    }
}

pub fn find_java(required_major: Option<u32>) -> JavaSearchResult {
    find_java_with_roots(required_major, &[])
}

/// Folder where the launcher keeps its automatically downloaded Java runtimes.
pub fn managed_java_root(data_dir: &Path) -> PathBuf {
    data_dir.join("java")
}

/// Eclipse Temurin feature release used to satisfy the required Java major.
/// Java 8 is kept at 8 (old Minecraft versions/mod loaders break on newer Java),
/// Java 16 gets 17 (the closest available Temurin LTS), etc.
pub fn adoptium_release_major(required_major: u32) -> u32 {
    match required_major {
        0..=8 => 8,
        9..=11 => 11,
        12..=17 => 17,
        18..=21 => 21,
        22..=25 => 25,
        other => other,
    }
}

fn adoptium_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

fn adoptium_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "aarch64",
        "arm" => "arm",
        _ => "x64",
    }
}

pub fn adoptium_jre_url(feature_version: u32) -> String {
    format!(
        "https://api.adoptium.net/v3/binary/latest/{feature_version}/ga/{}/{}/jre/hotspot/normal/eclipse",
        adoptium_os(),
        adoptium_arch()
    )
}

fn safe_archive_path(name: &str) -> Option<PathBuf> {
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/') {
        return None;
    }
    let mut rel = PathBuf::new();
    let mut any = false;
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        rel.push(part);
        any = true;
    }
    if any { Some(rel) } else { None }
}

fn check_zip_entry_limits(
    label: &str,
    size: u64,
    compressed: u64,
    total_extracted: u64,
) -> Result<(), String> {
    if size > MAX_ZIP_ENTRY_UNCOMPRESSED {
        return Err(format!(
            "Файл «{label}» в архиве Java слишком большой после распаковки ({size} байт)."
        ));
    }
    if total_extracted.saturating_add(size) > MAX_ZIP_TOTAL_UNCOMPRESSED {
        return Err(format!(
            "Архив Java превышает допустимый суммарный размер распаковки ({} байт).",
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
                "Файл «{label}» в архиве Java подозрительно сильно сжат (похоже на zip-бомбу)."
            ));
        }
    }
    Ok(())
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

fn extract_zip_file(zip_path: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", dest.display()))?;
    let file = File::open(zip_path)
        .map_err(|e| format!("Не удалось открыть {}: {e}", zip_path.display()))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("Некорректный zip-архив Java: {e}"))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "В архиве Java слишком много файлов ({} при лимите {MAX_ZIP_ENTRIES}).",
            archive.len()
        ));
    }
    let mut total_extracted: u64 = 0;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Ошибка чтения zip-архива Java: {e}"))?;
        let Some(rel) = safe_archive_path(entry.name()) else {
            continue;
        };
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Не удалось создать папку {}: {e}", out_path.display()))?;
            continue;
        }
        let label = rel.to_string_lossy().replace('\\', "/");
        check_zip_entry_limits(&label, entry.size(), entry.compressed_size(), total_extracted)?;
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?;
        }
        let mut out = File::create(&out_path)
            .map_err(|e| format!("Не удалось записать {}: {e}", out_path.display()))?;
        let remaining = MAX_ZIP_TOTAL_UNCOMPRESSED.saturating_sub(total_extracted);
        let limit = remaining.min(MAX_ZIP_ENTRY_UNCOMPRESSED);
        let copied = match copy_zip_entry_limited(&mut entry, &mut out, limit, &label) {
            Ok(copied) => copied,
            Err(err) => {
                drop(out);
                let _ = fs::remove_file(&out_path);
                return Err(err);
            }
        };
        out.flush()
            .map_err(|e| format!("Не удалось записать {}: {e}", out_path.display()))?;
        drop(out);
        total_extracted = total_extracted.saturating_add(copied);
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

fn human_mb(bytes: u64) -> String {
    format!("{:.1} МБ", bytes as f64 / (1024.0 * 1024.0))
}

static JAVA_INSTALL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Modern versions (Java requirement 17+) tolerate newer Java releases, so a
/// system Java 25 can satisfy Minecraft 1.20.x/26.x. Legacy versions (Java
/// requirement <= 16) need the matching old runtime: Java 25 must not satisfy
/// Minecraft 1.8.9/1.12.2/1.16.5, otherwise the launcher would try to start
/// them on an incompatible JVM instead of downloading Java 8/11/17.
fn is_java_suitable(required_major: u32, found_major: u32) -> bool {
    if found_major < required_major {
        return false;
    }
    if required_major <= 16 {
        found_major <= adoptium_release_major(required_major)
    } else {
        true
    }
}

fn suitable_java(
    required_major: u32,
    roots: &[PathBuf],
) -> Option<JavaSearchResult> {
    let found = find_java_with_roots(Some(required_major), roots);
    let major = found.major.unwrap_or(0);
    if found.found && is_java_suitable(required_major, major) {
        Some(found)
    } else {
        None
    }
}

/// Makes sure a suitable Java is available for `required_major`.
///
/// First existing Java installations are checked. If only a much newer Java is
/// found (for example Java 25 while Minecraft 1.8.9 needs Java 8), Eclipse
/// Temurin JRE is downloaded into `<app_data>/java` and extracted there. Safe
/// to call concurrently: installs are serialized and re-checked under a lock.
pub async fn ensure_java(
    client: &reqwest::Client,
    data_dir: &Path,
    required_major: Option<u32>,
    on_progress: &(dyn Fn(ProgressPayload) + Send + Sync),
) -> Result<JavaSearchResult, String> {
    let req = required_major.unwrap_or(REQUIRED_JAVA_MAJOR_DEFAULT);
    let preferred = adoptium_release_major(req);
    let root = managed_java_root(data_dir);
    let roots = [root.clone()];

    if let Some(found) = suitable_java(req, &roots) {
        return Ok(found);
    }

    let _guard = JAVA_INSTALL_LOCK.lock().await;
    if let Some(found) = suitable_java(req, &roots) {
        return Ok(found);
    }

    fs::create_dir_all(&root)
        .map_err(|e| format!("Не удалось создать папку Java {}: {e}", root.display()))?;

    let url = adoptium_jre_url(preferred);
    let zip_path = root.join(format!("temurin-{preferred}.zip.part"));
    let temp_dir = root.join(format!(".temurin-{preferred}.extracting"));
    let final_dir = root.join(format!("temurin-{preferred}"));

    let mut last_err = String::new();
    let mut downloaded_ok = false;
    for attempt in 1..=3 {
        let _ = fs::remove_file(&zip_path);
        on_progress(ProgressPayload {
            stage: "java".to_string(),
            label: format!("Скачивание Java {preferred} (Temurin JRE)…"),
            progress: 0,
            total: 0,
        });
        let attempt_result: Result<(), String> = async {
            let resp = client
                .get(&url)
                .header("Accept", "application/zip")
                .send()
                .await
                .map_err(|e| format!("не удалось подключиться к серверу Adoptium: {e}"))?;
            let status = resp.status();
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                let mut snippet = text.trim().replace('\n', " ");
                if snippet.chars().count() > 180 {
                    snippet = snippet.chars().take(180).collect::<String>() + "…";
                }
                return Err(format!("Adoptium вернул HTTP {status}: {snippet}"));
            }
            let total = resp.content_length().unwrap_or(0);
            if total > MAX_JRE_DOWNLOAD_BYTES {
                return Err(format!(
                    "архив Java слишком большой ({} байт, лимит {})",
                    total, MAX_JRE_DOWNLOAD_BYTES
                ));
            }
            let mut stream = resp.bytes_stream();
            let mut file = tokio::fs::File::create(&zip_path)
                .await
                .map_err(|e| format!("не удалось создать файл загрузки: {e}"))?;
            let mut downloaded: u64 = 0;
            let mut last_emit = Instant::now()
                .checked_sub(Duration::from_secs(10))
                .unwrap_or_else(Instant::now);
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|e| format!("ошибка загрузки: {e}"))?;
                downloaded = downloaded.saturating_add(chunk.len() as u64);
                if downloaded > MAX_JRE_DOWNLOAD_BYTES {
                    return Err(format!(
                        "архив Java превысил допустимый размер ({} байт).",
                        MAX_JRE_DOWNLOAD_BYTES
                    ));
                }
                file.write_all(&chunk)
                    .await
                    .map_err(|e| format!("ошибка записи файла: {e}"))?;
                if last_emit.elapsed() >= Duration::from_millis(350)
                    || (total > 0 && downloaded >= total)
                {
                    last_emit = Instant::now();
                    let label = if total > 0 {
                        format!(
                            "Скачивание Java {preferred} (Temurin JRE): {} / {}…",
                            human_mb(downloaded),
                            human_mb(total)
                        )
                    } else {
                        format!(
                            "Скачивание Java {preferred} (Temurin JRE): {}…",
                            human_mb(downloaded)
                        )
                    };
                    on_progress(ProgressPayload {
                        stage: "java".to_string(),
                        label,
                        progress: downloaded as i64,
                        total: total as i64,
                    });
                }
            }
            file.flush()
                .await
                .map_err(|e| format!("ошибка записи файла: {e}"))?;
            if total > 0 && downloaded != total {
                return Err(format!(
                    "загрузка прервана (получено {} из {})",
                    human_mb(downloaded),
                    human_mb(total)
                ));
            }
            if downloaded == 0 {
                return Err("сервер вернул пустой файл".to_string());
            }
            on_progress(ProgressPayload {
                stage: "java".to_string(),
                label: format!("Загрузка Java {preferred} завершена ({}).", human_mb(downloaded)),
                progress: downloaded as i64,
                total: downloaded as i64,
            });
            Ok(())
        }
        .await;
        match attempt_result {
            Ok(()) => {
                downloaded_ok = true;
                break;
            }
            Err(err) => {
                last_err = err;
                let _ = fs::remove_file(&zip_path);
                if attempt < 3 {
                    on_progress(ProgressPayload {
                        stage: "java".to_string(),
                        label: format!("Повтор загрузки Java {preferred} (попытка {})…", attempt + 1),
                        progress: 0,
                        total: 0,
                    });
                    tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
                }
            }
        }
    }
    if !downloaded_ok {
        let _ = fs::remove_file(&zip_path);
        return Err(format!(
            "Не удалось скачать Java {preferred} с Adoptium: {last_err}"
        ));
    }

    on_progress(ProgressPayload {
        stage: "java".to_string(),
        label: format!("Распаковка Java {preferred}…"),
        progress: 0,
        total: 0,
    });
    let _ = fs::remove_dir_all(&temp_dir);
    let zip_for_extract = zip_path.clone();
    let dest_for_extract = temp_dir.clone();
    let extract_result = tokio::task::spawn_blocking(move || {
        extract_zip_file(&zip_for_extract, &dest_for_extract)
    })
    .await
    .map_err(|e| format!("Ошибка распаковки Java: {e}"))?;
    if let Err(err) = extract_result {
        let _ = fs::remove_file(&zip_path);
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(format!("Не удалось распаковать Java {preferred}: {err}"));
    }

    if final_dir.exists() {
        let _ = fs::remove_dir_all(&final_dir);
    }
    if let Err(err) = fs::rename(&temp_dir, &final_dir) {
        let _ = fs::remove_file(&zip_path);
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(format!(
            "Не удалось установить Java {preferred} в {}: {err}",
            final_dir.display()
        ));
    }
    let _ = fs::remove_file(&zip_path);
    let _ = fs::remove_dir_all(&temp_dir);

    let exe = find_java_in_tree(&final_dir, 5).ok_or_else(|| {
        format!(
            "В скачанном архиве Java {preferred} не найден исполняемый файл java"
        )
    })?;
    let info = probe_java(&exe).ok_or_else(|| {
        format!(
            "Скачанная Java {preferred} не запускается: {}",
            exe.display()
        )
    })?;
    if info.major < req {
        return Err(format!(
            "Скачанная Java {} не подходит для требуемой Java {req}",
            info.major
        ));
    }
    on_progress(ProgressPayload {
        stage: "java".to_string(),
        label: format!("Java {} готова к использованию.", info.major),
        progress: 1,
        total: 1,
    });
    Ok(JavaSearchResult {
        found: true,
        required_major: req,
        path: Some(info.path.clone()),
        major: Some(info.major),
        version: Some(info.version.clone()),
        version_line: Some(info.version_line.clone()),
        probed: vec![info],
        hint: None,
        download_urls: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-java-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn adoptium_release_mapping_prefers_old_java_for_old_versions() {
        assert_eq!(adoptium_release_major(8), 8);
        assert_eq!(adoptium_release_major(11), 11);
        assert_eq!(adoptium_release_major(16), 17);
        assert_eq!(adoptium_release_major(17), 17);
        assert_eq!(adoptium_release_major(21), 21);
        assert_eq!(adoptium_release_major(25), 25);
    }

    #[test]
    fn legacy_versions_require_old_java_but_modern_accept_newer() {
        assert!(is_java_suitable(8, 8));
        assert!(!is_java_suitable(8, 11));
        assert!(!is_java_suitable(8, 25));
        assert!(is_java_suitable(16, 17));
        assert!(!is_java_suitable(16, 21));
        assert!(is_java_suitable(17, 21));
        assert!(is_java_suitable(21, 25));
        assert!(!is_java_suitable(21, 17));
    }

    #[test]
    fn adoptium_jre_url_has_expected_shape() {
        let url = adoptium_jre_url(8);
        assert!(url.starts_with("https://api.adoptium.net/v3/binary/latest/8/ga/"));
        assert!(url.ends_with("/jre/hotspot/normal/eclipse"));
    }

    #[test]
    fn safe_archive_paths_reject_traversal_and_absolute_names() {
        assert_eq!(
            safe_archive_path("./jdk-8/bin/java.exe"),
            Some(PathBuf::from("jdk-8").join("bin").join("java.exe"))
        );
        assert_eq!(
            safe_archive_path(r"jdk-8\bin\java.exe"),
            Some(PathBuf::from("jdk-8").join("bin").join("java.exe"))
        );
        assert_eq!(safe_archive_path("../evil.txt"), None);
        assert_eq!(safe_archive_path("/abs/evil.txt"), None);
        assert_eq!(safe_archive_path("C:\\evil.txt"), None);
        assert_eq!(safe_archive_path("./"), None);
    }

    #[test]
    fn extract_zip_file_extracts_java_layout_and_skips_unsafe_entries() {
        let base = unique_temp_dir("extract");
        let zip_path = base.join("jre.zip");
        let dest = base.join("out");
        {
            let file = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("jdk-8-jre/bin/java", opts).unwrap();
            zw.write_all(b"fake-java").unwrap();
            zw.start_file("../evil.txt", opts).unwrap();
            zw.write_all(b"evil").unwrap();
            zw.finish().unwrap();
        }
        extract_zip_file(&zip_path, &dest).unwrap();
        assert!(dest.join("jdk-8-jre").join("bin").join("java").is_file());
        assert!(!base.join("evil.txt").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
