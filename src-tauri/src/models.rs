use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const DEFAULT_VERSION_ID: &str = "26.3";
pub const REQUIRED_JAVA_MAJOR_DEFAULT: u32 = 25;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadUrlEntry {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaInfo {
    pub path: String,
    pub major: u32,
    pub version: String,
    pub version_line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaSearchResult {
    pub found: bool,
    pub required_major: u32,
    pub path: Option<String>,
    pub major: Option<u32>,
    pub version: Option<String>,
    pub version_line: Option<String>,
    pub probed: Vec<JavaInfo>,
    pub hint: Option<String>,
    pub download_urls: Vec<DownloadUrlEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub logged_in: bool,
    pub username: Option<String>,
    pub uuid: Option<String>,
    pub demo: bool,
    pub offline: bool,
    /// Account provider: "microsoft", "offline" or "elyby" (empty when logged out).
    pub provider: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LaunchSession {
    pub username: String,
    pub uuid: String,
    pub access_token: String,
    pub client_id: String,
    pub xuid: String,
    pub user_type: String,
    pub demo: bool,
    /// Account provider: "microsoft", "offline" or "elyby".
    pub provider: String,
    /// Unix time in ms when the Minecraft access token expires (0 for offline sessions).
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgressPayload {
    pub stage: String,
    pub label: String,
    pub progress: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExitPayload {
    pub code: Option<i32>,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LaunchResult {
    pub started: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionEntry {
    pub id: String,
    pub version_type: String,
    pub release_time: Option<String>,
    pub installed: bool,
    pub latest_release: bool,
    pub latest_snapshot: bool,
    /// True for installed Fabric/Forge versions that are not in the Mojang manifest.
    pub custom: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionsPayload {
    pub versions: Vec<VersionEntry>,
    pub latest_release: Option<String>,
    pub latest_snapshot: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDetails {
    pub id: String,
    pub exists: bool,
    pub java_major: u32,
    pub version_type: Option<String>,
    pub inherits_from: Option<String>,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderInstallResult {
    pub version_id: String,
    pub loader: String,
    pub game_version: String,
    pub loader_version: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionJson {
    pub id: String,
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub main_class: String,
    /// Custom versions (Fabric/Forge/NeoForge) declare the vanilla version they build upon.
    #[serde(default)]
    pub inherits_from: Option<String>,
    #[serde(default)]
    pub release_time: Option<String>,
    #[serde(default)]
    pub time: Option<String>,
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub asset_index: Option<AssetIndexRef>,
    #[serde(default)]
    pub java_version: Option<JavaVersionRef>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub arguments: Option<Arguments>,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub logging: Option<LoggingSection>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoggingSection {
    #[serde(default)]
    pub client: Option<LoggingClient>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoggingClient {
    pub argument: String,
    pub file: LoggingFile,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LoggingFile {
    pub id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexRef {
    pub id: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub total_size: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersionRef {
    pub component: String,
    pub major_version: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<ArgumentEntry>,
    #[serde(default)]
    pub jvm: Vec<ArgumentEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ArgumentEntry {
    Simple(String),
    Conditional {
        #[serde(default)]
        rules: Vec<Rule>,
        value: StringOrVec,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

impl StringOrVec {
    pub fn into_vec(self) -> Vec<String> {
        match self {
            StringOrVec::One(s) => vec![s],
            StringOrVec::Many(v) => v,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Library {
    pub name: String,
    /// Maven repository base URL (used by Fabric/Forge libraries without `downloads`).
    #[serde(default)]
    pub url: Option<String>,
    /// Optional checksum/size of the main artifact in `name` (Fabric format).
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub downloads: Option<LibraryDownloads>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub natives: Option<HashMap<String, String>>,
    #[serde(default)]
    pub extract: Option<ExtractRule>,
}

pub const LIBRARIES_BASE_URL: &str = "https://libraries.minecraft.net/";

/// Converts Maven coordinates (`group:artifact:version[:classifier][@ext]`) to a
/// relative repository path (`group/path/artifact/version/artifact-version[-classifier].ext`).
pub fn maven_coords_path(name: &str) -> Option<String> {
    let (coords, ext) = match name.split_once('@') {
        Some((c, e)) if !e.is_empty() => (c, e),
        _ => (name, "jar"),
    };
    let mut parts = coords.split(':');
    let group = parts.next()?;
    let artifact = parts.next()?;
    let version = parts.next()?;
    if group.is_empty() || artifact.is_empty() || version.is_empty() {
        return None;
    }
    let classifier = parts.next().filter(|c| !c.is_empty());
    let file = match classifier {
        Some(c) => format!("{artifact}-{version}-{c}.{ext}"),
        None => format!("{artifact}-{version}.{ext}"),
    };
    Some(format!(
        "{}/{}/{}/{}",
        group.replace('.', "/"),
        artifact,
        version,
        file
    ))
}

/// A library file resolved to a concrete path/URL before downloading or launching.
#[derive(Debug, Clone)]
pub struct ResolvedArtifact {
    pub rel_path: String,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

impl Library {
    /// Resolves the main artifact of a library. Supports both the Mojang
    /// `downloads.artifact` format and the Maven-coordinate format used by
    /// Fabric/Forge (`name` + `url` + optional top-level `sha1`/`size`).
    pub fn resolve_main_artifact(&self) -> Option<ResolvedArtifact> {
        if let Some(artifact) = self.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
            let url = match &artifact.url {
                Some(u) if !u.is_empty() => u.clone(),
                _ => format!("{LIBRARIES_BASE_URL}{}", artifact.path),
            };
            return Some(ResolvedArtifact {
                rel_path: artifact.path.clone(),
                url,
                sha1: artifact.sha1.clone(),
                size: artifact.size,
            });
        }
        let rel_path = maven_coords_path(&self.name)?;
        let base = self
            .url
            .clone()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| LIBRARIES_BASE_URL.to_string());
        let base = if base.ends_with('/') {
            base
        } else {
            format!("{base}/")
        };
        Some(ResolvedArtifact {
            url: format!("{base}{rel_path}"),
            rel_path,
            sha1: self.sha1.clone(),
            size: self.size,
        })
    }

    /// Resolves classifier artifacts from `downloads.classifiers` (legacy natives).
    pub fn resolve_classifier_artifacts(&self) -> Vec<ResolvedArtifact> {
        let mut out = Vec::new();
        if let Some(classifiers) = self.downloads.as_ref().and_then(|d| d.classifiers.as_ref()) {
            for artifact in classifiers.values() {
                let url = match &artifact.url {
                    Some(u) if !u.is_empty() => u.clone(),
                    _ => format!("{LIBRARIES_BASE_URL}{}", artifact.path),
                };
                out.push(ResolvedArtifact {
                    rel_path: artifact.path.clone(),
                    url,
                    sha1: artifact.sha1.clone(),
                    size: artifact.size,
                });
            }
        }
        out
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct LibraryDownloads {
    #[serde(default)]
    pub artifact: Option<Artifact>,
    #[serde(default)]
    pub classifiers: Option<HashMap<String, Artifact>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Artifact {
    pub path: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExtractRule {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Rule {
    pub action: String,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OsRule {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

pub fn current_os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

pub fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        std::env::consts::ARCH
    }
}

fn arch_matches(rule_arch: &str) -> bool {
    let cur = current_arch();
    match rule_arch.to_ascii_lowercase().as_str() {
        "x86" | "ia32" | "i386" | "i686" => cur == "x86",
        "x64" | "x86_64" | "amd64" => cur == "x64",
        "arm64" | "aarch64" => cur == "arm64",
        other => other == cur,
    }
}

/// Evaluates Mojang `rules` array. Empty rules mean allowed.
/// Last matching rule wins; if rules are non-empty and none match, disallowed.
pub fn rules_allow(rules: &[Rule], features: &HashMap<&str, bool>) -> bool {
    if rules.is_empty() {
        return true;
    }

    let mut allowed = false;
    for rule in rules {
        let mut matched = true;
        if let Some(os) = &rule.os {
            if let Some(name) = &os.name {
                if name != current_os_name() {
                    matched = false;
                }
            }
            if let Some(arch) = &os.arch {
                if !arch_matches(arch) {
                    matched = false;
                }
            }
        }
        if let Some(req_features) = &rule.features {
            for (k, v) in req_features {
                let actual = features.get(k.as_str()).copied().unwrap_or(false);
                if actual != *v {
                    matched = false;
                }
            }
        }
        if matched {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

/// Returns true if a modern native classifier matches the current OS/arch.
/// Example names in 26.3:
/// - `org.lwjgl:lwjgl:3.4.3:natives-windows` (x64)
/// - `org.lwjgl:lwjgl:3.4.3:natives-windows-arm64` (arm64)
/// - `org.lwjgl:lwjgl:3.4.3:natives-windows-x86` (x86)
pub fn is_native_for_current_platform(lib_name: &str) -> bool {
    let os = current_os_name();
    let arch = current_arch();

    // Check 4th Maven coordinate (classifier) if present.
    let parts: Vec<&str> = lib_name.split(':').collect();
    let Some(classifier) = parts.get(3) else {
        return false;
    };
    let c = classifier.to_ascii_lowercase();
    if !c.contains("natives") {
        return false;
    }

    let os_token = match os {
        "windows" => "windows",
        "osx" => "macos",
        _ => "linux",
    };

    if !c.contains(os_token) && !(os == "osx" && c.contains("osx")) {
        return false;
    }

    if c.contains("arm64") || c.contains("aarch_64") || c.contains("aarch64") {
        return arch == "arm64";
    }
    if c.contains("x86_64") {
        return arch == "x64";
    }
    if c.contains("x86") || c.contains("ia32") {
        return arch == "x86";
    }
    // Plain `natives-windows` / `natives-linux` / `natives-macos` targets x64.
    arch == "x64"
}
