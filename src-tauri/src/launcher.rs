use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::models::{
    current_os_name, is_native_for_current_platform, rules_allow, ArgumentEntry, ExitPayload,
    LaunchSession, Library, VersionJson,
};
use crate::natives;

const LAUNCHER_NAME: &str = "Vibauncher";
const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Maximum number of versions allowed in an `inheritsFrom` chain.
pub const MAX_INHERITS_DEPTH: usize = 16;

/// Generates the exact Minecraft offline UUID matching Java's
/// `UUID.nameUUIDFromBytes(("OfflinePlayer:" + username).getBytes(UTF_8))`.
pub fn offline_uuid(username: &str) -> String {
    use md5::{Digest, Md5};
    let mut hasher = Md5::new();
    hasher.update(format!("OfflinePlayer:{username}").as_bytes());
    let mut bytes = hasher.finalize();
    bytes[6] = (bytes[6] & 0x0f) | 0x30; // version 3
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // variant RFC 4122
    hex::encode(bytes)
}

pub fn load_version_json(game_dir: &Path, version_id: &str) -> Result<VersionJson, String> {
    let path = game_dir
        .join("versions")
        .join(version_id)
        .join(format!("{version_id}.json"));
    let raw = fs::read_to_string(&path).map_err(|e| {
        format!(
            "Не удалось прочитать {}: {e}. Убедитесь, что версия {version_id} скачана.",
            path.display()
        )
    })?;
    serde_json::from_str(&raw)
        .map_err(|e| format!("Ошибка парсинга {}: {e}", path.display()))
}

/// Loads a version JSON and, if it declares `inheritsFrom` (Fabric/Forge/NeoForge),
/// merges it with the parent chain. Returns the merged version (with the loader's
/// `id`/`mainClass`/arguments) and the id of the base vanilla version whose
/// client jar should be used.
///
/// Cycles (`a → b → a`, `a → a`) and chains longer than [`MAX_INHERITS_DEPTH`]
/// are rejected with an error instead of recursing forever.
pub fn load_effective_version(
    game_dir: &Path,
    version_id: &str,
) -> Result<(VersionJson, String), String> {
    let mut chain = Vec::new();
    load_effective_version_inner(game_dir, version_id, &mut chain)
}

fn load_effective_version_inner(
    game_dir: &Path,
    version_id: &str,
    chain: &mut Vec<String>,
) -> Result<(VersionJson, String), String> {
    if chain.iter().any(|id| id == version_id) {
        let mut path = chain.join(" → ");
        if !path.is_empty() {
            path.push_str(" → ");
        }
        path.push_str(version_id);
        return Err(format!("Циклическая зависимость inheritsFrom: {path}"));
    }
    if chain.len() >= MAX_INHERITS_DEPTH {
        return Err(format!(
            "Слишком длинная цепочка inheritsFrom у версии {version_id}"
        ));
    }

    chain.push(version_id.to_string());
    let result = (|| {
        let child = load_version_json(game_dir, version_id)?;
        let Some(parent_id) = child
            .inherits_from
            .clone()
            .filter(|p| !p.trim().is_empty())
        else {
            return Ok((child, version_id.to_string()));
        };

        let (parent, base_id) = load_effective_version_inner(game_dir, &parent_id, chain)?;
        let mut merged = parent;
        merged.id = child.id.clone();
        if !child.main_class.is_empty() {
            merged.main_class = child.main_class;
        }
        if !child.r#type.is_empty() {
            merged.r#type = child.r#type;
        }
        if child.assets.is_some() {
            merged.assets = child.assets;
        }
        if child.asset_index.is_some() {
            merged.asset_index = child.asset_index;
        }
        if child.java_version.is_some() {
            merged.java_version = child.java_version;
        }
        if child.logging.is_some() {
            merged.logging = child.logging;
        }
        if child.release_time.is_some() {
            merged.release_time = child.release_time;
        }
        if child.time.is_some() {
            merged.time = child.time;
        }
        // Libraries: parent first, then loader libraries.
        merged.libraries.extend(child.libraries);
        match (&mut merged.arguments, child.arguments) {
            (Some(parent_args), Some(child_args)) => {
                parent_args.game.extend(child_args.game);
                parent_args.jvm.extend(child_args.jvm);
            }
            (None, Some(child_args)) => merged.arguments = Some(child_args),
            _ => {}
        }
        if child.minecraft_arguments.is_some() {
            merged.minecraft_arguments = child.minecraft_arguments;
        }
        merged.inherits_from = None;
        Ok((merged, base_id))
    })();
    chain.pop();
    result
}

fn collect_libraries(version: &VersionJson) -> (Vec<String>, Vec<(&Library, String)>) {
    let empty_features = HashMap::new();
    let mut classpath_rel = Vec::new();
    let mut native_libs: Vec<(&Library, String)> = Vec::new();

    for lib in &version.libraries {
        if !rules_allow(&lib.rules, &empty_features) {
            continue;
        }

        // Modern 1.19+ / 26.x format: native jars are separate entries with classifier in `name`.
        // Keep them on the classpath too (Minecraft 26.3 loads natives from JARs on classpath),
        // and extract the ones matching the current OS/arch into the natives directory.
        if lib.name.to_ascii_lowercase().contains("natives") {
            if let Some(artifact) = lib.resolve_main_artifact() {
                classpath_rel.push(artifact.rel_path.clone());
                if is_native_for_current_platform(&lib.name) {
                    native_libs.push((lib, artifact.rel_path));
                }
            }
            continue;
        }

        // Legacy format: classifiers inside `downloads.classifiers`.
        if let Some(natives_map) = &lib.natives {
            if let Some(classifier_key) = natives_map.get(current_os_name()) {
                if let Some(artifact) = lib
                    .downloads
                    .as_ref()
                    .and_then(|d| d.classifiers.as_ref())
                    .and_then(|c| c.get(classifier_key))
                {
                    native_libs.push((lib, artifact.path.clone()));
                }
            }
        }

        if let Some(artifact) = lib.resolve_main_artifact() {
            classpath_rel.push(artifact.rel_path);
        }
    }

    (classpath_rel, native_libs)
}

fn substitute(template: &str, vars: &HashMap<&str, String>) -> String {
    let mut result = template.to_string();
    for (k, v) in vars {
        let placeholder = format!("${{{k}}}");
        if result.contains(&placeholder) {
            result = result.replace(&placeholder, v);
        }
    }
    result
}

fn expand_args(
    entries: &[ArgumentEntry],
    features: &HashMap<&str, bool>,
    vars: &HashMap<&str, String>,
) -> Vec<String> {
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            ArgumentEntry::Simple(s) => out.push(substitute(s, vars)),
            ArgumentEntry::Conditional { rules, value } => {
                if rules_allow(rules, features) {
                    for s in value.clone().into_vec() {
                        out.push(substitute(&s, vars));
                    }
                }
            }
        }
    }
    out
}

/// Per-launch configuration coming from the selected profile / server browser.
#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub version_id: String,
    /// Working directory / `--gameDir` for saves, options.txt, mods (may be a per-profile instance dir).
    pub instance_dir: PathBuf,
    pub min_memory_mb: u32,
    pub max_memory_mb: u32,
    pub width: u32,
    pub height: u32,
    pub extra_jvm_args: Vec<String>,
    pub extra_game_args: Vec<String>,
    /// When set, the game joins this server directly (`--quickPlayMultiplayer`).
    pub quick_play_multiplayer: Option<String>,
    /// Extra `-javaagent:...` argument (authlib-injector for Ely.by skins).
    pub javaagent: Option<String>,
}

/// Builds the JVM argument prelude: memory limits followed by an optional
/// `-javaagent` (authlib-injector for Ely.by skins). Used by both modern and
/// legacy launch branches.
pub fn build_jvm_prelude(min_memory_mb: u32, max_memory_mb: u32, javaagent: Option<&str>) -> Vec<String> {
    let mut args = vec![
        format!("-Xms{min_memory_mb}M"),
        format!("-Xmx{max_memory_mb}M"),
    ];
    if let Some(agent) = javaagent {
        let agent = agent.trim();
        if !agent.is_empty() {
            args.push(agent.to_string());
        }
    }
    args
}

pub async fn launch_game<FLog, FExit>(
    game_dir: PathBuf,
    java_path: String,
    session: LaunchSession,
    options: LaunchOptions,
    on_log: FLog,
    on_exit: FExit,
) -> Result<u32, String>
where
    FLog: Fn(String) + Send + Sync + 'static,
    FExit: Fn(ExitPayload) + Send + Sync + 'static,
{
    let version_id = options.version_id.clone();
    let (version, base_id) = load_effective_version(&game_dir, &version_id)?;
    let libraries_dir = game_dir.join("libraries");
    let assets_dir = game_dir.join("assets");
    let version_dir = game_dir.join("versions").join(&version_id);
    let client_jar = game_dir
        .join("versions")
        .join(&base_id)
        .join(format!("{base_id}.jar"));
    if !client_jar.is_file() {
        return Err(format!("Не найден client jar: {}", client_jar.display()));
    }
    let natives_dir = version_dir.join(format!("{version_id}-natives"));
    let instance_dir = options.instance_dir.clone();
    fs::create_dir_all(&instance_dir)
        .map_err(|e| format!("Не удалось создать папку инстанса {}: {e}", instance_dir.display()))?;

    let (classpath_rel, native_libs) = collect_libraries(&version);
    natives::ensure_natives(&libraries_dir, &natives_dir, &native_libs)?;

    // Build classpath string
    let cp_sep = if cfg!(windows) { ";" } else { ":" };
    let mut cp_entries: Vec<String> = Vec::with_capacity(classpath_rel.len() + 1);
    for rel in classpath_rel {
        let p = libraries_dir.join(rel);
        if p.is_file() {
            cp_entries.push(p.to_string_lossy().into_owned());
        }
    }
    cp_entries.push(client_jar.to_string_lossy().into_owned());
    let classpath = cp_entries.join(cp_sep);

    let asset_index_name = version
        .assets
        .clone()
        .or_else(|| version.asset_index.as_ref().map(|a| a.id.clone()))
        .unwrap_or_else(|| version_id.clone());

    let width = options.width;
    let height = options.height;
    let has_custom_resolution = width > 0 && height > 0;

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", session.username.clone());
    vars.insert("version_name", version.id.clone());
    vars.insert(
        "game_directory",
        instance_dir.to_string_lossy().into_owned(),
    );
    vars.insert("assets_root", assets_dir.to_string_lossy().into_owned());
    vars.insert("game_assets", assets_dir.to_string_lossy().into_owned());
    vars.insert("assets_index_name", asset_index_name);
    vars.insert("auth_uuid", session.uuid.clone());
    vars.insert("auth_access_token", session.access_token.clone());
    vars.insert("clientid", session.client_id.clone());
    vars.insert("auth_xuid", session.xuid.clone());
    vars.insert("user_type", session.user_type.clone());
    vars.insert(
        "version_type",
        if version.r#type.is_empty() {
            "release".to_string()
        } else {
            version.r#type.clone()
        },
    );
    vars.insert(
        "natives_directory",
        natives_dir.to_string_lossy().into_owned(),
    );
    vars.insert("launcher_name", LAUNCHER_NAME.to_string());
    vars.insert("launcher_version", LAUNCHER_VERSION.to_string());
    vars.insert("classpath", classpath);
    vars.insert("resolution_width", width.to_string());
    vars.insert("resolution_height", height.to_string());
    vars.insert(
        "quickPlayMultiplayer",
        options.quick_play_multiplayer.clone().unwrap_or_default(),
    );
    vars.insert("quickPlaySingleplayer", String::new());
    vars.insert("quickPlayRealms", String::new());
    vars.insert("quickPlayPath", String::new());

    let mut features: HashMap<&str, bool> = HashMap::new();
    features.insert("is_demo_user", session.demo);
    features.insert("has_custom_resolution", has_custom_resolution);
    features.insert(
        "is_quick_play_multiplayer",
        options.quick_play_multiplayer.is_some(),
    );
    features.insert("is_quick_play_singleplayer", false);
    features.insert("is_quick_play_realms", false);
    features.insert("has_quick_plays_support", false);

    let mut args: Vec<String> = build_jvm_prelude(
        options.min_memory_mb,
        options.max_memory_mb,
        options.javaagent.as_deref(),
    );

    if let Some(arg_defs) = &version.arguments {
        args.extend(expand_args(&arg_defs.jvm, &features, &vars));
        args.extend(options.extra_jvm_args.iter().cloned());
        if let Some(logging) = &version.logging {
            if let Some(client) = &logging.client {
                let log_path = assets_dir
                    .join("log_configs")
                    .join(&client.file.id);
                if log_path.is_file() {
                    args.push(substitute(
                        &client.argument,
                        &HashMap::from([("path", log_path.to_string_lossy().into_owned())]),
                    ));
                }
            }
        }
        args.push(format!(
            "-DlibraryDirectory={}",
            libraries_dir.to_string_lossy()
        ));
        args.push(version.main_class.clone());
        args.extend(expand_args(&arg_defs.game, &features, &vars));
        args.extend(options.extra_game_args.iter().cloned());
    } else if let Some(legacy_args) = &version.minecraft_arguments {
        args.push(format!(
            "-Djava.library.path={}",
            natives_dir.to_string_lossy()
        ));
        args.push("-cp".to_string());
        args.push(vars["classpath"].clone());
        args.extend(options.extra_jvm_args.iter().cloned());
        args.push(version.main_class.clone());
        for token in legacy_args.split_whitespace() {
            args.push(substitute(token, &vars));
        }
        if has_custom_resolution {
            args.push("--width".to_string());
            args.push(width.to_string());
            args.push("--height".to_string());
            args.push(height.to_string());
        }
        args.extend(options.extra_game_args.iter().cloned());
        if let Some(addr) = &options.quick_play_multiplayer {
            args.push("--server".to_string());
            args.push(addr.clone());
        }
    } else {
        return Err("В version.json отсутствуют arguments и minecraftArguments".to_string());
    }

    let mut cmd = Command::new(&java_path);
    cmd.args(&args)
        .current_dir(&instance_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить Java ({java_path}): {e}"))?;
    let pid = child.id().unwrap_or(0);

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let log_arc = std::sync::Arc::new(on_log);

    if let Some(out) = stdout {
        let log = log_arc.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.is_empty() {
                    log(line);
                }
            }
        });
    }

    if let Some(err) = stderr {
        let log = log_arc.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.is_empty() {
                    log(line);
                }
            }
        });
    }

    tokio::spawn(async move {
        let payload = match child.wait().await {
            Ok(status) => ExitPayload {
                code: status.code(),
                signal: None,
            },
            Err(e) => {
                log_arc(format!("Ошибка ожидания процесса игры: {e}"));
                ExitPayload {
                    code: None,
                    signal: Some(e.to_string()),
                }
            }
        };
        on_exit(payload);
    });

    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jvm_prelude_puts_javaagent_right_after_memory() {
        let args = build_jvm_prelude(
            512,
            4096,
            Some("-javaagent:C:\\Users\\me\\authlib-injector-1.2.8.jar=ely.by"),
        );
        assert_eq!(args[0], "-Xms512M");
        assert_eq!(args[1], "-Xmx4096M");
        assert_eq!(
            args[2],
            "-javaagent:C:\\Users\\me\\authlib-injector-1.2.8.jar=ely.by"
        );
        assert_eq!(args.len(), 3);
    }

    #[test]
    fn jvm_prelude_without_agent_has_only_memory() {
        assert_eq!(
            build_jvm_prelude(256, 2048, None),
            vec!["-Xms256M".to_string(), "-Xmx2048M".to_string()]
        );
        assert_eq!(
            build_jvm_prelude(256, 2048, Some("   ")),
            vec!["-Xms256M".to_string(), "-Xmx2048M".to_string()]
        );
    }
}
