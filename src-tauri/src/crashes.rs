//! Crash reports, JVM fatal error logs and crashed-launch records.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::stats::{self, LaunchRecord};

const MAX_TEXT_BYTES: u64 = 512 * 1024;
const MAX_LOG_TAIL_CHARS: usize = 80_000;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CrashEntry {
    /// `crash-report:<file>`, `jvm:<file>` or `launcher:<session id>`.
    pub id: String,
    /// "crash-report", "jvm" or "launcher".
    pub source: String,
    pub name: String,
    pub title: String,
    pub modified_ms: u64,
    pub size_bytes: u64,
    pub description: Option<String>,
    pub exception: Option<String>,
    pub advice: String,
    pub excerpt: Vec<String>,
    pub path: Option<String>,
    pub log_tail: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CrashAnalysis {
    pub description: Option<String>,
    pub exception: Option<String>,
    pub advice: String,
    pub excerpt: Vec<String>,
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
        return Err("Некорректное имя файла.".to_string());
    }
    Ok(name)
}

fn modified_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn read_text_limited(path: &Path, max_bytes: u64) -> Result<String, String> {
    let meta = fs::metadata(path)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err("Это не файл.".to_string());
    }
    let mut file = fs::File::open(path)
        .map_err(|e| format!("Не удалось открыть {}: {e}", path.display()))?;
    let mut buf = Vec::new();
    file.by_ref()
        .take(max_bytes)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn clip(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn advice_for(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.contains("outofmemoryerror")
        || lower.contains("java heap space")
        || lower.contains("insufficient memory")
        || lower.contains("native memory allocation")
    {
        return "Игре не хватает памяти. Увеличьте максимальный объём ОЗУ в настройках сборки (не больше ~60% от памяти компьютера) и закройте лишние программы.".to_string();
    }
    if lower.contains("stackoverflowerror") {
        return "Переполнение стека вызова: обычно виноват несовместимый мод или рекурсивный код в моде. Попробуйте отключить недавно добавленные моды.".to_string();
    }
    if lower.contains("mixininjectionerror")
        || lower.contains("mixin apply failed")
        || (lower.contains("mixin") && lower.contains("failed"))
    {
        return "Ошибка Mixin: чаще всего это несовместимость модов между собой или с версией загрузчика. Отключите недавно установленные моды и проверьте обновления.".to_string();
    }
    if lower.contains("glfw")
        || lower.contains("lwjgl")
        || lower.contains("opengl")
        || lower.contains("wgl")
        || lower.contains("vulkan")
        || lower.contains("pixel format")
    {
        return "Похоже на проблему с графикой: обновите драйверы видеокарты, проверьте, что игра запускается с подходящей Java, и попробуйте убрать шейдеры/моды на рендер.".to_string();
    }
    if lower.contains("unsatisfiedlinkerror")
        || lower.contains("exceptionininitializererror")
        || lower.contains("nosuchmethoderror")
        || lower.contains("noclassdeffounderror")
    {
        return "Проблема с библиотеками или версией мода. Запустите «Проверить целостность файлов» в настройках, затем обновите или отключите подозрительный мод.".to_string();
    }
    if lower.contains("zipexception")
        || lower.contains("corrupt")
        || lower.contains("invalid distance")
        || lower.contains("invalid stored block")
    {
        return "Похоже на повреждённый файл мода или библиотеки. Проверьте целостность файлов и переустановите недавно изменённые моды.".to_string();
    }
    if lower.contains("accessviolation") || lower.contains("sigsegv") {
        return "JVM аварийно завершилась из-за ошибки доступа к памяти. Обычно помогают обновление драйверов видеокарты, проверка файлов игры и отключение модов с нативными библиотеками.".to_string();
    }
    "Проверьте драйверы видеокарты и Java, целостность файлов игры, а также совместимость и обновления модов. Полный текст отчёта и лог запуска помогут найти виновника.".to_string()
}

fn excerpt_from(lines: &[&str], limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            continue;
        }
        out.push(clip(trimmed, 180));
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// Extracts description, exception, advice and a short excerpt from a Minecraft
/// crash report (`crash-reports/crash-*.txt`).
pub fn parse_crash_report(text: &str) -> CrashAnalysis {
    let lines: Vec<&str> = text.lines().collect();
    let mut description: Option<String> = None;
    let mut description_idx: Option<usize> = None;
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Description:") {
            let value = rest.trim();
            if !value.is_empty() {
                description = Some(clip(value, 200));
                description_idx = Some(idx);
            }
            break;
        }
    }

    let mut exception: Option<String> = None;
    let search_from = description_idx.map(|i| i + 1).unwrap_or(0);
    for line in lines.iter().skip(search_from).take(80) {
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("--") {
            continue;
        }
        if trimmed.starts_with("Description:") {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let looks_like_exception = lower.contains("exception")
            || lower.contains("error")
            || lower.contains("throwable")
            || trimmed.contains(" at ")
            || trimmed.chars().next().map(|c| c.is_ascii_uppercase()).unwrap_or(false)
                && trimmed.contains(':');
        if looks_like_exception {
            exception = Some(clip(trimmed, 240));
            break;
        }
        if lower.contains("exception") || lower.contains("error") {
            exception = Some(clip(trimmed, 240));
            break;
        }
    }

    let tail_window: Vec<&str> = lines[..lines.len().min(40)].to_vec();
    CrashAnalysis {
        description,
        exception,
        advice: advice_for(text),
        excerpt: excerpt_from(&tail_window, 8),
    }
}

/// Parses a HotSpot fatal error log (`hs_err_pid*.log`).
pub fn parse_jvm_error(text: &str) -> CrashAnalysis {
    let lines: Vec<&str> = text.lines().collect();
    let mut exception: Option<String> = None;
    let mut description: Option<String> = None;
    for (idx, line) in lines.iter().enumerate().take(120) {
        let trimmed = line.trim();
        if description.is_none() && trimmed.starts_with("#  ") && !trimmed.starts_with("#  #") {
            let value = trimmed.trim_start_matches('#').trim();
            if !value.is_empty() && !value.starts_with("SIG") {
                description = Some(clip(value, 200));
            }
        }
        let hashless = trimmed.trim_start_matches('#').trim();
        if hashless == "Problematic frame:" {
            let next = lines.iter().skip(idx + 1).find(|l| !l.trim().is_empty());
            let frame = next
                .map(|l| l.trim().trim_start_matches('#').trim())
                .filter(|l| *l != "C  [" && *l != "C  []" && *l != "C []")
                .unwrap_or("");
            if !frame.is_empty() && frame.len() < 300 {
                exception = Some(clip(&format!("Problematic frame: {frame}"), 240));
            }
            if description.is_none() {
                description = exception.clone();
            }
        }
        if trimmed.starts_with("#  SIGSEGV") || trimmed.starts_with("#  SIGBUS") || trimmed.starts_with("#  SIGILL") || trimmed.starts_with("#  SIGFPE") {
            if description.is_none() {
                description = Some(clip(trimmed.trim_start_matches('#').trim(), 200));
            }
        }
        if exception.is_none() && trimmed.starts_with("siginfo:") {
            continue;
        }
    }
    if exception.is_none() {
        exception = lines
            .iter()
            .find(|l| l.contains("OutOfMemoryError") || l.contains("Native memory allocation"))
            .map(|l| clip(l, 240));
    }
    CrashAnalysis {
        description,
        exception,
        advice: advice_for(text),
        excerpt: excerpt_from(&lines[..lines.len().min(40)], 8),
    }
}

fn file_basename(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
}

/// Lists crash reports, JVM fatal error logs and crashed/failed launcher sessions
/// for the given profile, newest first.
pub fn list_crashes(
    instance_dir: &Path,
    sessions: &[LaunchRecord],
    profile_id: &str,
) -> Vec<CrashEntry> {
    let mut entries: Vec<CrashEntry> = Vec::new();

    let reports_dir = instance_dir.join("crash-reports");
    if let Ok(read) = fs::read_dir(&reports_dir) {
        for entry in read.flatten() {
            let path = entry.path();
            let Some(name) = entry.file_name().to_str().map(|s| s.to_string()) else {
                continue;
            };
            if !name.to_ascii_lowercase().ends_with(".txt") {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let size = meta.len();
            let modified = modified_ms(&meta);
            let analysis = read_text_limited(&path, MAX_TEXT_BYTES)
                .map(|text| parse_crash_report(&text))
                .unwrap_or_default();
            let title = analysis
                .description
                .clone()
                .or_else(|| analysis.exception.clone())
                .unwrap_or_else(|| name.clone());
            entries.push(CrashEntry {
                id: format!("crash-report:{name}"),
                source: "crash-report".to_string(),
                name,
                title,
                modified_ms: modified,
                size_bytes: size,
                description: analysis.description,
                exception: analysis.exception,
                advice: analysis.advice,
                excerpt: analysis.excerpt,
                path: Some(path.to_string_lossy().to_string()),
                log_tail: Vec::new(),
            });
        }
    }

    if let Ok(read) = fs::read_dir(instance_dir) {
        for entry in read.flatten() {
            let path = entry.path();
            let Some(name) = entry.file_name().to_str().map(|s| s.to_string()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if !(lower.starts_with("hs_err_pid") && lower.ends_with(".log")) {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let size = meta.len();
            let modified = modified_ms(&meta);
            let analysis = read_text_limited(&path, MAX_TEXT_BYTES)
                .map(|text| parse_jvm_error(&text))
                .unwrap_or_default();
            let title = analysis
                .description
                .clone()
                .or_else(|| analysis.exception.clone())
                .unwrap_or_else(|| "Сбой JVM (hs_err)".to_string());
            entries.push(CrashEntry {
                id: format!("jvm:{name}"),
                source: "jvm".to_string(),
                name,
                title,
                modified_ms: modified,
                size_bytes: size,
                description: analysis.description,
                exception: analysis.exception,
                advice: analysis.advice,
                excerpt: analysis.excerpt,
                path: Some(path.to_string_lossy().to_string()),
                log_tail: Vec::new(),
            });
        }
    }

    if !profile_id.trim().is_empty() {
        for session in sessions.iter().rev() {
            if session.profile_id != profile_id || !(session.crashed || session.launch_failed) {
                continue;
            }
            let tail_text = session.log_tail.join("\n");
            let analysis = if session.launch_failed {
                let advice = if session
                    .error
                    .as_deref()
                    .map(|e| e.to_ascii_lowercase().contains("java"))
                    .unwrap_or(false)
                {
                    "Ошибка запуска, связанная с Java. Установите/переустановите Java в настройках и проверьте целостность файлов игры.".to_string()
                } else {
                    "Запуск не состоялся. Откройте полный лог запуска и проверьте сообщение об ошибке; часто помогает проверка целостности файлов и переустановка загрузчика.".to_string()
                };
                CrashAnalysis {
                    description: session.error.clone(),
                    exception: None,
                    advice,
                    excerpt: excerpt_from(&session.log_tail.iter().map(|s| s.as_str()).collect::<Vec<_>>(), 8),
                }
            } else {
                parse_crash_report(&tail_text)
            };
            let title = if session.launch_failed {
                session
                    .error
                    .clone()
                    .unwrap_or_else(|| "Ошибка запуска игры".to_string())
            } else {
                analysis
                    .description
                    .clone()
                    .or_else(|| analysis.exception.clone())
                    .unwrap_or_else(|| "Игра аварийно завершилась".to_string())
            };
            let size_bytes: u64 = session.log_tail.iter().map(|l| l.len() as u64 + 1).sum();
            entries.push(CrashEntry {
                id: format!("launcher:{}", session.id),
                source: "launcher".to_string(),
                name: format!("launch-{}.log", session.id),
                title,
                modified_ms: session.ended_ms,
                size_bytes,
                description: analysis.description,
                exception: analysis.exception,
                advice: analysis.advice,
                excerpt: analysis.excerpt,
                path: None,
                log_tail: session.log_tail.clone(),
            });
        }
    }

    entries.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| b.id.cmp(&a.id)));
    entries
}

fn validate_source_source(source: &str) -> Result<&str, String> {
    match source.trim() {
        "crash-report" => Ok("crash-report"),
        "jvm" => Ok("jvm"),
        "launcher" => Ok("launcher"),
        _ => Err("Неизвестный источник краша.".to_string()),
    }
}

fn crash_file_path(instance_dir: &Path, source: &str, name: &str) -> Result<PathBuf, String> {
    let source = validate_source_source(source)?;
    let name = simple_name(name)?;
    match source {
        "crash-report" => {
            if !name.to_ascii_lowercase().ends_with(".txt") {
                return Err("Можно открывать только отчёты .txt.".to_string());
            }
            let path = instance_dir.join("crash-reports").join(name);
            if !path.is_file() {
                return Err(format!("Файл «{name}» не найден."));
            }
            Ok(path)
        }
        "jvm" => {
            let lower = name.to_ascii_lowercase();
            if !(lower.starts_with("hs_err_pid") && lower.ends_with(".log")) {
                return Err("Это не файл сбоя JVM.".to_string());
            }
            let path = instance_dir.join(name);
            if !path.is_file() {
                return Err(format!("Файл «{name}» не найден."));
            }
            Ok(path)
        }
        _ => Err("Для записей лаунчера используйте историю запусков.".to_string()),
    }
}

/// Reads the full text of a crash report / JVM error or the saved log tail of a launch.
pub fn read_crash_text(
    instance_dir: &Path,
    source: &str,
    name: &str,
    sessions: &[LaunchRecord],
) -> Result<String, String> {
    let source = validate_source_source(source)?;
    if source == "launcher" {
        // `launch-<id>.log`
        let name = simple_name(name)?;
        let id_text = name
            .strip_prefix("launch-")
            .and_then(|rest| rest.strip_suffix(".log"))
            .ok_or_else(|| "Некорректное имя записи лаунчера.".to_string())?;
        let id: u64 = id_text
            .parse()
            .map_err(|_| "Некорректное имя записи лаунчера.".to_string())?;
        let session = sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| "Запись запуска не найдена в статистике.".to_string())?;
        let mut out = String::new();
        out.push_str(&format!(
            "Сборка: {} ({})\nMinecraft: {}\nЗагрузчик: {}\n",
            session.profile_name,
            session.profile_id,
            session.game_version,
            if session.loader.is_empty() { "vanilla" } else { &session.loader }
        ));
        out.push_str(&format!(
            "Начало (UTC): {}\nКонец (UTC): {}\n",
            stats::format_utc(session.started_ms),
            stats::format_utc(session.ended_ms)
        ));
        for (label, value) in [
            ("Код выхода", session.exit_code.map(|c| c.to_string())),
            ("Ошибка запуска", session.error.clone()),
        ] {
            if let Some(value) = value {
                out.push_str(&format!("{label}: {value}\n"));
            }
        }
        out.push_str("\n--- Лог запуска (последние строки) ---\n");
        if session.log_tail.is_empty() {
            out.push_str("(лог не сохранён)\n");
        } else {
            let tail = session.log_tail.join("\n");
            let chars: Vec<char> = tail.chars().collect();
            if chars.len() > MAX_LOG_TAIL_CHARS {
                let start = chars.len() - MAX_LOG_TAIL_CHARS;
                out.extend(chars[start..].iter());
            } else {
                out.push_str(&tail);
            }
            out.push('\n');
        }
        return Ok(out);
    }
    let path = crash_file_path(instance_dir, source, name)?;
    read_text_limited(&path, MAX_TEXT_BYTES + 256 * 1024)
}

/// Deletes a crash report or JVM fatal error log (not launcher sessions).
pub fn delete_crash(instance_dir: &Path, source: &str, name: &str) -> Result<(), String> {
    let source = validate_source_source(source)?;
    if source == "launcher" {
        return Err("Записи лаунчера удаляются из истории запусков.".to_string());
    }
    let path = crash_file_path(instance_dir, source, name)?;
    fs::remove_file(&path)
        .map_err(|e| format!("Не удалось удалить {}: {e}", path.display()))?;
    Ok(())
}

/// Extracts the basename for display helpers in UI payloads.
pub fn crash_file_display_name(path: &str) -> String {
    file_basename(path).unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-crashes-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parse_crash_report_extracts_description_exception_and_advice() {
        let oom = "---- Minecraft Crash Report ----\n// Ouch. That hurt :(\n\nTime: 2026-12-25 12:00:00\nDescription: Ticking entity\n\njava.lang.OutOfMemoryError: Java heap space\n\tat net.minecraft.server.MinecraftServer.tick(MinecraftServer.java:123)\n\tat java.base/java.lang.Thread.run(Thread.java:833)\n";
        let analysis = parse_crash_report(oom);
        assert_eq!(analysis.description.as_deref(), Some("Ticking entity"));
        assert_eq!(
            analysis.exception.as_deref(),
            Some("java.lang.OutOfMemoryError: Java heap space")
        );
        assert!(analysis.advice.contains("памяти"), "advice: {}", analysis.advice);
        assert!(!analysis.excerpt.is_empty());
        assert!(analysis.excerpt[0].starts_with("---- Minecraft Crash Report ----"));

        let mixin = "Description: Rendering screen\n\norg.spongepowered.asm.mixin.throwables.MixinApplyError: Mixin apply failed\n\tat ...\n";
        let analysis = parse_crash_report(mixin);
        assert_eq!(analysis.description.as_deref(), Some("Rendering screen"));
        assert!(analysis.exception.as_deref().unwrap().contains("MixinApplyError"));
        assert!(analysis.advice.contains("Mixin"));

        let glfw = "Description: Initializing game\n\norg.lwjgl.glfw.GLFWErrorCallbackI\nGLFW error 65542: WGL: The driver does not appear to support OpenGL\n";
        let analysis = parse_crash_report(glfw);
        assert!(analysis.advice.contains("график"));

        let generic = "Description: Unexpected error\n\njava.lang.RuntimeException: boom\n";
        let analysis = parse_crash_report(generic);
        assert!(analysis.advice.contains("модов"));

        let empty = parse_crash_report("");
        assert!(empty.description.is_none());
        assert!(!empty.advice.is_empty());
    }

    #[test]
    fn parse_jvm_error_reads_signal_and_problematic_frame() {
        let hs = "#\n# A fatal error has been detected by the Java Runtime Environment:\n#\n#  SIGSEGV (0xb) at pc=0x00007ff8, pid=123, tid=456\n#\n# Problematic frame:\n# C  [atio6axx.dll+0x1234]\n#\n# Core dump will be written.\n";
        let analysis = parse_jvm_error(hs);
        assert!(analysis.exception.as_deref().unwrap().contains("Problematic frame"));
        assert!(analysis.exception.as_deref().unwrap().contains("atio6axx.dll"));
        assert!(analysis.advice.contains("памяти") || analysis.advice.contains("драйвер"));

        let native_mem = "#  There is insufficient memory for the Java Runtime Environment to continue.\n#  Native memory allocation (mmap) failed\n";
        let analysis = parse_jvm_error(native_mem);
        assert!(analysis.advice.contains("памяти"), "advice: {}", analysis.advice);

        let clean = parse_jvm_error("Problematic frame:\nC  [ntdll.dll+0x1]\n");
        assert!(clean.exception.unwrap().contains("ntdll.dll"));
        let empty = parse_jvm_error("hello");
        assert!(empty.exception.is_none());
        assert!(!empty.advice.is_empty());
        assert_eq!(crash_file_display_name("a/b/c.txt"), "c.txt");
    }

    #[test]
    fn list_read_and_delete_crashes_including_launcher_sessions() {
        let root = temp_dir("list");
        let instance = root.join("instance");
        fs::create_dir_all(instance.join("crash-reports")).unwrap();
        fs::write(
            instance.join("crash-reports/crash-2026-12-25_12.00.00-client.txt"),
            "---- Minecraft Crash Report ----\nDescription: Ticking block entity\n\njava.lang.NullPointerException: x\n\tat a.b(C.java:1)\n",
        )
        .unwrap();
        fs::write(instance.join("crash-reports/notes.txt.bak"), "ignore").unwrap();
        fs::write(
            instance.join("hs_err_pid4242.log"),
            "#  SIGSEGV (0xb) at pc=0x1\n# Problematic frame:\n# C  [nvoglv64.dll+0x1]\n",
        )
        .unwrap();
        fs::write(instance.join("hs_err_pid1.txt"), "not a jvm log").unwrap();

        let base = 4_000_000_000_000u64;
        let sessions = vec![
            LaunchRecord {
                id: 7,
                profile_id: "p1".to_string(),
                profile_name: "Fabric".to_string(),
                game_version: "1.21.1".to_string(),
                loader: "fabric".to_string(),
                started_ms: base,
                ended_ms: base + 4_000,
                duration_ms: 4_000,
                exit_code: Some(1),
                crashed: true,
                log_tail: vec![
                    "line a".to_string(),
                    "java.lang.OutOfMemoryError: Java heap space".to_string(),
                ],
                ..Default::default()
            },
            LaunchRecord {
                id: 8,
                profile_id: "p1".to_string(),
                profile_name: "Fabric".to_string(),
                started_ms: base + 6_000,
                ended_ms: base + 7_000,
                launch_failed: true,
                error: Some("Java не найдена".to_string()),
                log_tail: vec!["Ошибка запуска: Java не найдена".to_string()],
                ..Default::default()
            },
            LaunchRecord {
                id: 9,
                profile_id: "p2".to_string(),
                profile_name: "Other".to_string(),
                started_ms: base + 8_000,
                ended_ms: base + 9_000,
                launch_failed: true,
                error: Some("другая сборка".to_string()),
                ..Default::default()
            },
            LaunchRecord {
                id: 10,
                profile_id: "p1".to_string(),
                profile_name: "Fabric".to_string(),
                started_ms: base + 10_000,
                ended_ms: base + 20_000,
                exit_code: Some(0),
                ..Default::default()
            },
        ];

        let crashes = list_crashes(&instance, &sessions, "p1");
        // 2 files + 2 sessions of p1 (crashed + failed); p2 session and clean exit ignored.
        assert_eq!(crashes.len(), 4);
        let sources: Vec<&str> = crashes.iter().map(|c| c.source.as_str()).collect();
        assert_eq!(sources.iter().filter(|s| **s == "crash-report").count(), 1);
        assert_eq!(sources.iter().filter(|s| **s == "jvm").count(), 1);
        assert_eq!(sources.iter().filter(|s| **s == "launcher").count(), 2);
        // Sorted newest first: launcher id 8 (ended 7000), launcher id 7 (ended 5000), files.
        assert_eq!(crashes[0].id, "launcher:8");
        assert_eq!(crashes[0].name, "launch-8.log");
        assert_eq!(crashes[0].title, "Java не найдена");
        assert!(crashes[0].advice.contains("Java"));
        assert!(crashes[0].path.is_none());
        assert_eq!(crashes[1].id, "launcher:7");
        assert_eq!(crashes[1].title, "java.lang.OutOfMemoryError: Java heap space");
        assert!(crashes[1].advice.contains("памяти"));

        let report = crashes.iter().find(|c| c.source == "crash-report").unwrap();
        assert_eq!(report.title, "Ticking block entity");
        assert_eq!(report.source, "crash-report");
        assert!(report.id.starts_with("crash-report:crash-"));
        assert!(report.size_bytes > 0);
        let text = read_crash_text(&instance, "crash-report", &report.name, &sessions).unwrap();
        assert!(text.contains("NullPointerException"));
        let jvm = crashes.iter().find(|c| c.source == "jvm").unwrap();
        assert_eq!(jvm.name, "hs_err_pid4242.log");
        assert!(read_crash_text(&instance, "jvm", &jvm.name, &sessions)
            .unwrap()
            .contains("SIGSEGV"));
        let launch_text = read_crash_text(&instance, "launcher", "launch-7.log", &sessions).unwrap();
        assert!(launch_text.contains("Fabric"));
        assert!(launch_text.contains("OutOfMemoryError"));

        // Validation.
        assert!(read_crash_text(&instance, "launcher", "launch-999.log", &sessions).is_err());
        assert!(read_crash_text(&instance, "crash-report", "../secret.txt", &sessions).is_err());
        assert!(read_crash_text(&instance, "jvm", "hs_err_pid1.txt", &sessions).is_err());
        assert!(read_crash_text(&instance, "other", "x", &sessions).is_err());
        assert!(read_crash_text(&instance, "crash-report", "missing.txt", &sessions).is_err());
        assert!(delete_crash(&instance, "launcher", "launch-7.log").is_err());
        assert!(delete_crash(&instance, "crash-report", "../x.txt").is_err());

        // Deletion.
        delete_crash(&instance, "crash-report", &report.name).unwrap();
        assert!(!instance.join("crash-reports").join(&report.name).exists());
        assert!(delete_crash(&instance, "crash-report", &report.name).is_err());
        delete_crash(&instance, "jvm", &jvm.name).unwrap();
        assert!(!instance.join(&jvm.name).exists());
        let after = list_crashes(&instance, &sessions, "p1");
        assert_eq!(after.len(), 2);
        assert!(after.iter().all(|c| c.source == "launcher"));
        let _ = fs::remove_dir_all(&root);
    }
}
