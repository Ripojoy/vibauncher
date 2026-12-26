//! Mod compatibility checker (Stage 8 / v0.10.0).
//!
//! Inspects `mods/*.jar` metadata (Fabric / Quilt / Forge / NeoForge) and
//! produces a report with findings grouped by severity: "error" (likely crash),
//! "warning" (may start, but with issues/lag) and "info".

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use crate::content::{self, MODRINTH_BASE};
use crate::profiles::Profile;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatFinding {
    pub severity: String,
    pub code: String,
    pub title: String,
    pub message: String,
    pub mods: Vec<String>,
    /// For missing dependency findings: Modrinth-resolvable mod id/slug that
    /// can be installed from the UI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_mod: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatReport {
    pub profile_id: String,
    pub game_version: String,
    pub loader: String,
    pub checked_at: u64,
    pub total_mods: usize,
    pub active_mods: usize,
    pub disabled_mods: usize,
    pub network_checked: bool,
    pub findings: Vec<CompatFinding>,
}

impl CompatReport {
    fn push(&mut self, severity: &str, code: &str, title: &str, message: impl Into<String>, mods: Vec<String>) {
        self.findings.push(CompatFinding {
            severity: severity.to_string(),
            code: code.to_string(),
            title: title.to_string(),
            message: message.into(),
            mods,
            missing_mod: None,
        });
    }

    pub fn errors(&self) -> usize {
        self.findings.iter().filter(|f| f.severity == "error").count()
    }

    pub fn warnings(&self) -> usize {
        self.findings.iter().filter(|f| f.severity == "warning").count()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoaderKind {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl LoaderKind {
    fn label(self) -> &'static str {
        match self {
            LoaderKind::Fabric => "Fabric",
            LoaderKind::Quilt => "Quilt",
            LoaderKind::Forge => "Forge",
            LoaderKind::NeoForge => "NeoForge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DepKind {
    Required,
    Recommended,
    Optional,
    Breaks,
}

#[derive(Debug, Clone)]
struct Dependency {
    id: String,
    constraint: Option<String>,
    kind: DepKind,
}

#[derive(Debug, Clone)]
struct ModFile {
    file: String,
    id: String,
    name: String,
    version: String,
    kind: Option<LoaderKind>,
    provides: Vec<String>,
    environment: Option<String>,
    deps: Vec<Dependency>,
}

impl ModFile {
    fn label(&self) -> String {
        let display = if self.name.trim().is_empty() { &self.id } else { &self.name };
        format!("{} [{}]", display, self.file)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Version + version range matching
// ---------------------------------------------------------------------------

fn version_parts(v: &str) -> Vec<String> {
    let cleaned = v.trim().trim_start_matches(['v', 'V']);
    let main = cleaned.split(['+', '-', ' ']).next().unwrap_or(cleaned);
    main.split('.').map(|s| s.trim().to_string()).collect()
}

fn cmp_part(a: &str, b: &str) -> std::cmp::Ordering {
    let an: String = a.chars().take_while(|c| c.is_ascii_digit()).collect();
    let bn: String = b.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !an.is_empty() && !bn.is_empty() {
        let ai: u64 = an.parse().unwrap_or(0);
        let bi: u64 = bn.parse().unwrap_or(0);
        return ai.cmp(&bi);
    }
    a.cmp(b)
}

fn cmp_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let pa = version_parts(a);
    let pb = version_parts(b);
    let len = pa.len().max(pb.len());
    for i in 0..len {
        let x = pa.get(i).map(|s| s.as_str()).unwrap_or("0");
        let y = pb.get(i).map(|s| s.as_str()).unwrap_or("0");
        let ord = cmp_part(x, y);
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    std::cmp::Ordering::Equal
}

fn wildcard_ok(range: &str, version: &str) -> Option<bool> {
    let r = range.trim().to_lowercase();
    if !(r.contains('x') || r.contains('*')) {
        return None;
    }
    let rp = version_parts(&r);
    let vp = version_parts(version);
    for (i, part) in rp.iter().enumerate() {
        if part == "x" || part == "*" || part == ".*" {
            break;
        }
        let v = vp.get(i).map(|s| s.as_str()).unwrap_or("0");
        if cmp_part(part, v) != std::cmp::Ordering::Equal {
            return Some(false);
        }
    }
    Some(true)
}

fn test_single_constraint(token: &str, version: &str) -> Option<bool> {
    let t = token.trim();
    if t.is_empty() || t == "*" {
        return Some(true);
    }
    if let Some(ok) = wildcard_ok(t, version) {
        return Some(ok);
    }
    if t.starts_with('^') {
        let base = &t[1..];
        if cmp_versions(version, base) == std::cmp::Ordering::Less {
            return Some(false);
        }
            let mut b = version_parts(base);
            let idx = b.len().saturating_sub(1);
            if let Some(last) = b.last() {
                let n: u64 = last.parse().unwrap_or(0);
                let upper = if idx == 0 {
                    format!("{}", n + 1)
                } else if idx == 1 {
                    format!("{}.{}", b[0], n + 1)
                } else {
                    // ^1.20.1 => >=1.20.1 <1.21
                    let prev: u64 = b[idx - 1].parse().unwrap_or(0);
                    let mut parts: Vec<String> = b[..idx - 1].to_vec();
                    parts.push((prev + 1).to_string());
                    parts.join(".")
                };
                return Some(cmp_versions(version, &upper) == std::cmp::Ordering::Less);
            }
            return Some(true);
    }
    if t.starts_with('~') {
        let base = &t[1..];
        let b = version_parts(base);
        if cmp_versions(version, base) == std::cmp::Ordering::Less {
            return Some(false);
        }
        let upper = if b.len() >= 2 {
            format!("{}.{}", b[0], b[1].parse::<u64>().unwrap_or(0) + 1)
        } else {
            format!("{}", b.first().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) + 1)
        };
        return Some(cmp_versions(version, &upper) == std::cmp::Ordering::Less);
    }
    for (op, cmp) in [
        (">=", true),
        ("<=", false),
        (">", true),
        ("<", false),
        ("!=", true),
        ("=", true),
    ] {
        if let Some(rest) = t.strip_prefix(op) {
            let ord = cmp_versions(version, rest.trim());
            let ok = match op {
                ">=" => ord != std::cmp::Ordering::Less,
                "<=" => ord != std::cmp::Ordering::Greater,
                ">" => ord == std::cmp::Ordering::Greater,
                "<" => ord == std::cmp::Ordering::Less,
                "!=" => ord != std::cmp::Ordering::Equal,
                "=" => ord == std::cmp::Ordering::Equal,
                _ => true,
            };
            let _ = cmp;
            return Some(ok);
        }
    }
    // Bare version: partial prefix match (1.20 matches 1.20.1).
    let rp = version_parts(t);
    let vp = version_parts(version);
    if rp.len() > 3 || rp.iter().any(|p| p.is_empty()) {
        return None;
    }
    for (i, p) in rp.iter().enumerate() {
        let v = vp.get(i).map(|s| s.as_str()).unwrap_or("0");
        if cmp_part(p, v) != std::cmp::Ordering::Equal {
            return Some(false);
        }
    }
    Some(true)
}

/// Returns `Some(true/false)` or `None` when the constraint syntax is not
/// understood (then we don't report a false conflict).
pub fn version_matches(constraint: &str, version: &str) -> Option<bool> {
    let c = constraint.trim();
    if c.is_empty() {
        return Some(true);
    }
    // Maven ranges: [1.20,1.21), (,1.20.1], [1.20.1,)
    if c.starts_with('[') || c.starts_with('(') {
        let open_inc = c.starts_with('[');
        let close_inc = c.ends_with(']');
        if !(c.ends_with(']') || c.ends_with(')')) {
            return None;
        }
        let inner = &c[1..c.len() - 1];
        let mut parts = inner.split(',');
        let low = parts.next().unwrap_or("").trim();
        let high = parts.next();
        if let Some(high) = high {
            let high = high.trim();
            if !low.is_empty() {
                let ord = cmp_versions(version, low);
                if ord == std::cmp::Ordering::Less
                    || (!open_inc && ord == std::cmp::Ordering::Equal)
                {
                    return Some(false);
                }
            }
            if !high.is_empty() {
                let ord = cmp_versions(version, high);
                if ord == std::cmp::Ordering::Greater
                    || (!close_inc && ord == std::cmp::Ordering::Equal)
                {
                    return Some(false);
                }
            }
            return Some(true);
        }
    }
    // Fabric allows space-separated AND tokens.
    let tokens: Vec<&str> = c.split_whitespace().collect();
    if tokens.len() > 1 {
        let mut understood = false;
        for tok in tokens {
            match test_single_constraint(tok, version) {
                Some(true) => understood = true,
                Some(false) => return Some(false),
                None => return None,
            }
        }
        return if understood { Some(true) } else { None };
    }
    test_single_constraint(c, version)
}

// ---------------------------------------------------------------------------
// Metadata parsing
// ---------------------------------------------------------------------------

fn constraint_from_json(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(arr) => arr
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn push_json_deps(deps: &mut Vec<Dependency>, obj: Option<&Value>, kind: DepKind) {
    let Some(Value::Object(map)) = obj else { return };
    for (id, val) in map {
        for c in constraint_from_json(val) {
            deps.push(Dependency {
                id: id.trim().to_lowercase(),
                constraint: if c.trim().is_empty() { None } else { Some(c) },
                kind,
            });
        }
        if constraint_from_json(val).is_empty() {
            deps.push(Dependency {
                id: id.trim().to_lowercase(),
                constraint: None,
                kind,
            });
        }
    }
}

fn parse_fabric_json(raw: &str) -> Option<ModFile> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let id = v.get("id")?.as_str()?.trim().to_lowercase();
    if id.is_empty() {
        return None;
    }
    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or(&id).to_string();
    let version = v.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let environment = v.get("environment").and_then(|x| x.as_str()).map(|s| s.to_string());
    let mut provides = Vec::new();
    if let Some(arr) = v.get("provides").and_then(|x| x.as_array()) {
        for p in arr {
            if let Some(s) = p.as_str() {
                provides.push(s.trim().to_lowercase());
            }
        }
    }
    let mut deps = Vec::new();
    push_json_deps(&mut deps, v.get("depends"), DepKind::Required);
    push_json_deps(&mut deps, v.get("recommends"), DepKind::Recommended);
    push_json_deps(&mut deps, v.get("suggests"), DepKind::Optional);
    push_json_deps(&mut deps, v.get("breaks"), DepKind::Breaks);
    push_json_deps(&mut deps, v.get("conflicts"), DepKind::Breaks);
    Some(ModFile {
        file: String::new(),
        id,
        name,
        version,
        kind: Some(LoaderKind::Fabric),
        provides,
        environment,
        deps,
    })
}

fn parse_quilt_json(raw: &str) -> Option<ModFile> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let loader = v.get("quilt_loader")?;
    let id = loader.get("id")?.as_str()?.trim().to_lowercase();
    let version = loader.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let name = loader
        .get("metadata")
        .and_then(|m| m.get("name"))
        .and_then(|x| x.as_str())
        .unwrap_or(&id)
        .to_string();
    let mut provides = Vec::new();
    if let Some(arr) = loader.get("provides").and_then(|x| x.as_array()) {
        for p in arr {
            if let Some(s) = p.as_str() {
                provides.push(s.trim().to_lowercase());
            }
        }
    }
    let mut deps = Vec::new();
    push_json_deps(&mut deps, loader.get("depends"), DepKind::Required);
    push_json_deps(&mut deps, loader.get("recommends"), DepKind::Recommended);
    push_json_deps(&mut deps, loader.get("breaks"), DepKind::Breaks);
    Some(ModFile {
        file: String::new(),
        id,
        name,
        version,
        kind: Some(LoaderKind::Quilt),
        provides,
        environment: None,
        deps,
    })
}

fn unquote_toml(v: &str) -> String {
    let t = v.trim();
    let t = t.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(t);
    let t = t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).unwrap_or(t);
    t.replace("\\\"", "\"").replace("\\\\", "\\")
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_dq = false;
    let mut in_sq = false;
    let mut prev = '\0';
    for (i, ch) in line.char_indices() {
        if ch == '"' && !in_sq && prev != '\\' {
            in_dq = !in_dq;
        } else if ch == '\'' && !in_dq {
            in_sq = !in_sq;
        } else if ch == '#' && !in_dq && !in_sq {
            return &line[..i];
        }
        prev = ch;
    }
    line
}

/// Tolerant parser for Forge/NeoForge `mods.toml` files: extracts the primary
/// mod entry and its `[[dependencies.<owner>]]` blocks.
fn parse_forge_toml(raw: &str, kind: LoaderKind) -> Option<ModFile> {
    let mut mods: Vec<(String, String, String)> = Vec::new();
    let mut current_mod: Option<(String, String, String)> = None;
    let mut deps_by_owner: HashMap<String, Vec<Dependency>> = HashMap::new();
    let mut section = String::new();
    let mut dep_owner = String::new();
    let mut dep_id = String::new();
    let mut dep_range: Option<String> = None;
    let mut dep_type = String::new();
    let mut dep_mandatory: Option<bool> = None;

    let flush_dep = |deps_by_owner: &mut HashMap<String, Vec<Dependency>>,
                     owner: &str,
                     dep_id: &str,
                     dep_range: &Option<String>,
                     dep_type: &str,
                     dep_mandatory: Option<bool>| {
        if owner.is_empty() || dep_id.is_empty() {
            return;
        }
        let kind = if dep_type.eq_ignore_ascii_case("incompatible")
            || dep_type.eq_ignore_ascii_case("breaks")
            || dep_type.eq_ignore_ascii_case("conflicts")
        {
            DepKind::Breaks
        } else if dep_type.eq_ignore_ascii_case("optional")
            || dep_type.eq_ignore_ascii_case("discouraged")
        {
            DepKind::Optional
        } else if dep_type.eq_ignore_ascii_case("required") {
            DepKind::Required
        } else {
            match dep_mandatory {
                Some(false) => DepKind::Optional,
                _ => DepKind::Required,
            }
        };
        deps_by_owner
            .entry(owner.to_string())
            .or_default()
            .push(Dependency {
                id: dep_id.trim().to_lowercase(),
                constraint: dep_range.clone(),
                kind,
            });
    };

    for raw_line in raw.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("[[") && line.ends_with("]]") {
            flush_dep(
                &mut deps_by_owner,
                &dep_owner,
                &dep_id,
                &dep_range,
                &dep_type,
                dep_mandatory,
            );
            dep_id.clear();
            dep_range = None;
            dep_type.clear();
            dep_mandatory = None;
            let name = line[2..line.len() - 2].trim().to_string();
            if name == "mods" {
                if let Some(m) = current_mod.take() {
                    mods.push(m);
                }
                current_mod = Some((String::new(), String::new(), String::new()));
                section = "mods".to_string();
            } else if name.starts_with("dependencies") {
                let owner = name
                    .split_once('.')
                    .map(|(_, o)| o.trim().trim_matches('"').trim_matches('\'').to_lowercase())
                    .unwrap_or_default();
                dep_owner = owner;
                section = "dep".to_string();
            } else {
                section = name;
            }
            continue;
        }
        let Some((key, val)) = line.split_once('=') else { continue };
        let key = key.trim();
        let val = unquote_toml(val);
        if section == "mods" {
            if let Some(m) = current_mod.as_mut() {
                if key.eq_ignore_ascii_case("modId") {
                    m.0 = val.trim().to_lowercase();
                } else if key.eq_ignore_ascii_case("version") {
                    m.1 = val.trim().to_string();
                } else if key.eq_ignore_ascii_case("displayName") {
                    m.2 = val.trim().to_string();
                }
            }
        } else if section == "dep" {
            if key.eq_ignore_ascii_case("modId") {
                dep_id = val.trim().to_string();
            } else if key.eq_ignore_ascii_case("versionRange") {
                dep_range = if val.trim().is_empty() { None } else { Some(val.trim().to_string()) };
            } else if key.eq_ignore_ascii_case("type") {
                dep_type = val.trim().to_string();
            } else if key.eq_ignore_ascii_case("mandatory") {
                dep_mandatory = Some(val.trim().eq_ignore_ascii_case("true"));
            }
        }
    }
    flush_dep(
        &mut deps_by_owner,
        &dep_owner,
        &dep_id,
        &dep_range,
        &dep_type,
        dep_mandatory,
    );
    if let Some(m) = current_mod.take() {
        mods.push(m);
    }
    let (id, version, name) = mods
        .into_iter()
        .find(|m| !m.0.is_empty())?;
    let deps = deps_by_owner.remove(&id).unwrap_or_default();
    Some(ModFile {
        file: String::new(),
        id,
        name: if name.is_empty() { String::new() } else { name },
        version,
        kind: Some(kind),
        provides: Vec::new(),
        environment: None,
        deps,
    })
}

fn read_zip_text(zip: &mut zip::ZipArchive<File>, names: &[&str], limit: usize) -> Option<String> {
    for name in names {
        if let Ok(mut entry) = zip.by_name(name) {
            let mut raw = String::new();
            if entry.take(limit as u64).read_to_string(&mut raw).is_ok() {
                return Some(raw);
            }
        }
    }
    None
}

fn parse_jar(path: &Path, file_name: &str) -> ModFile {
    let mut result = ModFile {
        file: file_name.to_string(),
        id: file_name
            .trim_end_matches(".jar")
            .trim_end_matches(".disabled")
            .to_lowercase(),
        name: String::new(),
        version: String::new(),
        kind: None,
        provides: Vec::new(),
        environment: None,
        deps: Vec::new(),
    };
    let Ok(file) = File::open(path) else { return result };
    let Ok(mut zip) = zip::ZipArchive::new(file) else { return result };
    if let Some(raw) = read_zip_text(&mut zip, &["fabric.mod.json"], 4 * 1024 * 1024) {
        if let Some(mut meta) = parse_fabric_json(&raw) {
            meta.file = file_name.to_string();
            return meta;
        }
    }
    if let Some(raw) = read_zip_text(&mut zip, &["quilt.mod.json"], 4 * 1024 * 1024) {
        if let Some(mut meta) = parse_quilt_json(&raw) {
            meta.file = file_name.to_string();
            return meta;
        }
    }
    if let Some(raw) = read_zip_text(&mut zip, &["META-INF/neoforge.mods.toml"], 4 * 1024 * 1024) {
        if let Some(mut meta) = parse_forge_toml(&raw, LoaderKind::NeoForge) {
            meta.file = file_name.to_string();
            return meta;
        }
    }
    if let Some(raw) = read_zip_text(&mut zip, &["META-INF/mods.toml"], 4 * 1024 * 1024) {
        if let Some(mut meta) = parse_forge_toml(&raw, LoaderKind::Forge) {
            meta.file = file_name.to_string();
            return meta;
        }
    }
    result
}

// ---------------------------------------------------------------------------
// Analysis
// ---------------------------------------------------------------------------

const BUILTIN_DEPS: &[&str] = &[
    "minecraft",
    "fabricloader",
    "fabric-loader",
    "fabric",
    "quilt_loader",
    "quilt-loader",
    "quilt_base",
    "java",
    "forge",
    "minecraftforge",
    "neoforge",
    "fml",
    "optifine",
];

fn loader_allows(profile_loader: &str, kind: LoaderKind) -> bool {
    match profile_loader.to_lowercase().as_str() {
        "fabric" => kind == LoaderKind::Fabric,
        "quilt" => matches!(kind, LoaderKind::Fabric | LoaderKind::Quilt),
        "forge" => kind == LoaderKind::Forge,
        "neoforge" => matches!(kind, LoaderKind::Forge | LoaderKind::NeoForge),
        _ => false,
    }
}

fn analyze_mods(mods: &[ModFile], profile: &Profile) -> Vec<CompatFinding> {
    let mut findings: Vec<CompatFinding> = Vec::new();
    macro_rules! push {
        ($severity:expr, $code:expr, $title:expr, $message:expr, $list:expr $(,)?) => {
            findings.push(CompatFinding {
                severity: $severity.to_string(),
                code: $code.to_string(),
                title: $title.to_string(),
                message: $message,
                mods: $list,
                missing_mod: None,
            });
        };
    }
    macro_rules! push_missing {
        ($severity:expr, $code:expr, $title:expr, $message:expr, $list:expr, $missing:expr $(,)?) => {
            findings.push(CompatFinding {
                severity: $severity.to_string(),
                code: $code.to_string(),
                title: $title.to_string(),
                message: $message,
                mods: $list,
                missing_mod: Some($missing),
            });
        };
    }

    let loader = profile.loader.to_lowercase();
    let loaded_mods = loader != "vanilla" && loader != "optifine" && !loader.is_empty();

    // Normalized ids + provides for dependency resolution.
    let mut by_id: HashMap<String, Vec<&ModFile>> = HashMap::new();
    let mut available: HashSet<String> = BUILTIN_DEPS.iter().map(|s| s.to_string()).collect();
    for m in mods {
        by_id.entry(m.id.clone()).or_default().push(m);
        available.insert(m.id.clone());
        for p in &m.provides {
            available.insert(p.clone());
        }
    }

    // 1. Duplicate mod ids.
    for (id, list) in &by_id {
        if list.len() > 1 {
            push!(
                "error",
                "duplicate_mod_id",
                "Дублирующийся мод",
                format!(
                    "Несколько файлов заявляют один и тот же id «{id}» — игра, скорее всего, не запустится или будет использовать только один из них."
                ),
                list.iter().map(|m| m.label()).collect(),
            );
        }
    }

    // 2. Loader compatibility.
    if !loaded_mods {
        if !mods.is_empty() {
            push!(
                "error",
                "no_loader",
                "Моды без загрузчика",
                format!(
                    "В сборке {} активных модов, но загрузчик — {}. Игра запустится без модов. Выберите Fabric, Quilt, Forge или NeoForge.",
                    mods.len(),
                    if loader.is_empty() { "vanilla" } else { &profile.loader }
                ),
                Vec::new(),
            );
        }
    } else {
        for m in mods {
            if let Some(kind) = m.kind {
                if !loader_allows(&loader, kind) {
                    push!(
                        "error",
                        "wrong_loader",
                        "Мод для другого загрузчика",
                        format!(
                            "«{}» собран для {}, а сборка использует {}. Такой мод не загрузится.",
                            m.name_or_id(),
                            kind.label(),
                            profile.loader
                        ),
                        vec![m.label()],
                    );
                }
            }
        }
    }

    // 3. Minecraft version constraints + dependency/conflict checks.
    for m in mods {
        for dep in &m.deps {
            if dep.id == "minecraft" {
                if let Some(range) = &dep.constraint {
                    if let Some(ok) = version_matches(range, &profile.game_version) {
                        if !ok {
                            push!(
                                "error",
                                "minecraft_version",
                                "Несовместимая версия Minecraft",
                                format!(
                                    "«{}» требует Minecraft {range}, а в сборке указана версия {}.",
                                    m.name_or_id(),
                                    profile.game_version
                                ),
                                vec![m.label()],
                            );
                        }
                    }
                }
                continue;
            }
            if BUILTIN_DEPS.contains(&dep.id.as_str()) {
                continue;
            }
            match dep.kind {
                DepKind::Required => {
                    if !available.contains(&dep.id) {
                        push_missing!(
                            "error",
                            "missing_required_dependency",
                            "Нет обязательной зависимости",
                            format!(
                                "«{}» требует мод «{}»{}, но он не установлен или отключён.",
                                m.name_or_id(),
                                dep.id,
                                dep.constraint
                                    .as_ref()
                                    .map(|c| format!(" ({c})"))
                                    .unwrap_or_default()
                            ),
                            vec![m.label()],
                            dep.id.clone(),
                        );
                    }
                }
                DepKind::Recommended => {
                    if !available.contains(&dep.id) {
                        push_missing!(
                            "warning",
                            "missing_recommended_dependency",
                            "Нет рекомендуемой зависимости",
                            format!(
                                "«{}» рекомендует установить «{}» — без него часть функций может не работать.",
                                m.name_or_id(),
                                dep.id
                            ),
                            vec![m.label()],
                            dep.id.clone(),
                        );
                    }
                }
                DepKind::Breaks => {
                    if available.contains(&dep.id) {
                        if let Some(other) = by_id.get(&dep.id).and_then(|v| v.first()) {
                            push!(
                                "error",
                                "explicit_conflict",
                                "Заявленный конфликт модов",
                                format!(
                                    "«{}» явно несовместим с «{}» (заявлено в метаданных мода).",
                                    m.name_or_id(),
                                    other.name_or_id()
                                ),
                                vec![m.label(), other.label()],
                            );
                        }
                    }
                }
                DepKind::Optional => {}
            }
        }
    }

    // 4. Duplicate-purpose heuristics.
    let has_any = |needles: &[&str]| -> Vec<String> {
        mods.iter()
            .filter(|m| {
                let hay = format!("{} {}", m.id, m.file).to_lowercase();
                needles.iter().any(|n| hay.contains(n))
            })
            .map(|m| m.label())
            .collect()
    };
    let group = |families: &[(&str, &[&str])], title: &str, message: &str, out: &mut Vec<CompatFinding>| {
        let mut hit: Vec<String> = Vec::new();
        for (_, needles) in families {
            hit.extend(has_any(needles));
        }
        // Count distinct groups with at least one match, not raw files.
        let mut groups = 0usize;
        for (_, needles) in families {
            if mods.iter().any(|m| {
                let hay = format!("{} {}", m.id, m.file).to_lowercase();
                needles.iter().any(|n| hay.contains(n))
            }) {
                groups += 1;
            }
        }
        if groups >= 2 {
            out.push(CompatFinding {
                severity: "warning".to_string(),
                code: "duplicate_purpose".to_string(),
                title: title.to_string(),
                message: message.to_string(),
                mods: hit,
                missing_mod: None,
            });
        }
    };
    group(
        &[
            ("sodium", &["sodium"]),
            ("embeddium", &["embeddium"]),
            ("rubidium", &["rubidium"]),
            ("optifine", &["optifine"]),
        ],
        "Несколько оптимизаторов",
        "Sodium/Embeddium/Rubidium/OptiFine решают похожие задачи и часто конфликтуют или дублируют друг друга. Оставьте один оптимизатор.",
        &mut findings,
    );
    group(
        &[
            ("xaero", &["xaerominimap", "xaeroworldmap", "xaero"]),
            ("journeymap", &["journeymap"]),
            ("ftbchunks", &["ftbchunks"]),
        ],
        "Несколько миникарт",
        "Несколько модов-карт одновременно нагружают клиент и могут мешать друг другу интерфейсом.",
        &mut findings,
    );
    group(
        &[
            ("iris", &["iris"]),
            ("oculus", &["oculus"]),
            ("optifine", &["optifine"]),
        ],
        "Конфликт шейдер-загрузчиков",
        "Iris/Oculus/OptiFine — альтернативные загрузчики шейдеров; вместе они обычно вызывают краш или чёрный экран.",
        &mut findings,
    );
    let environment_server: Vec<String> = mods
        .iter()
        .filter(|m| {
            m.environment
                .as_deref()
                .map(|e| e.eq_ignore_ascii_case("server"))
                .unwrap_or(false)
        })
        .map(|m| m.label())
        .collect();
    if !environment_server.is_empty() {
        push!(
            "warning",
            "server_only_mod",
            "Мод только для сервера",
            "Такие моды не работают в одиночной игре и на клиенте: они предназначены для установки на сервер.".to_string(),
            environment_server,
        );
    }

    // 5. Metadata check.
    let unknown: Vec<String> = mods
        .iter()
        .filter(|m| m.kind.is_none())
        .map(|m| m.file.clone())
        .collect();
    if !unknown.is_empty() {
        push!(
            "info",
            "unknown_metadata",
            "Не удалось проверить",
            "В этих jar не найдено знакомых метаданных (fabric.mod.json / quilt.mod.json / mods.toml) — возможно, это не мод или нестандартная сборка."
                .to_string(),
            unknown,
        );
    }

    // 6. Resource / volume heuristics.
    if mods.len() > 150 {
        push!(
            "warning",
            "too_many_mods",
            "Очень много модов",
            format!(
                "Активных модов: {}. Большие сборки дольше загружаются и требуют больше памяти; возможны просадки FPS.",
                mods.len()
            ),
            Vec::new(),
        );
    }
    if mods.len() >= 10 {
        let needed = (1024 + mods.len() as u32 * 25).min(6144);
        let aligned = ((needed + 511) / 512) * 512;
        if profile.max_memory_mb < aligned {
            push!(
                "warning",
                "low_memory",
                "Может не хватить ОЗУ",
                format!(
                    "В сборке {} модов, а максимальная память — {} МБ. Рекомендуется хотя бы {} МБ, иначе возможны лаги и долгая загрузка.",
                    mods.len(),
                    profile.max_memory_mb,
                    aligned
                ),
                Vec::new(),
            );
        }
    }

    findings
}

impl ModFile {
    fn name_or_id(&self) -> String {
        if self.name.trim().is_empty() {
            self.id.clone()
        } else {
            format!("{} ({})", self.name, self.id)
        }
    }
}

fn sorted_findings(mut findings: Vec<CompatFinding>) -> Vec<CompatFinding> {
    let rank = |s: &str| match s {
        "error" => 0,
        "warning" => 1,
        _ => 2,
    };
    findings.sort_by(|a, b| rank(&a.severity).cmp(&rank(&b.severity)));
    findings
}

fn check_core(instance_dir: &Path, profile: &Profile) -> (Vec<ModFile>, CompatReport) {
    let mods_dir = instance_dir.join("mods");
    let mut active: Vec<ModFile> = Vec::new();
    let mut disabled_count = 0usize;
    if let Ok(read) = fs::read_dir(&mods_dir) {
        let mut paths: Vec<(String, std::path::PathBuf)> = read
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !path.is_file() {
                    return None;
                }
                let name = path.file_name()?.to_str()?.to_string();
                Some((name, path))
            })
            .collect();
        paths.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        for (name, path) in paths {
            let lower = name.to_lowercase();
            if lower.ends_with(".jar.disabled") || lower.ends_with(".jar") || lower.ends_with(".zip") {
                if lower.ends_with(".disabled") {
                    disabled_count += 1;
                    continue;
                }
                if lower.ends_with(".zip") {
                    continue;
                }
                active.push(parse_jar(&path, &name));
            }
        }
    }
    let findings = sorted_findings(analyze_mods(&active, profile));
    let report = CompatReport {
        profile_id: profile.id.clone(),
        game_version: profile.game_version.clone(),
        loader: profile.loader.clone(),
        checked_at: now_ms(),
        total_mods: active.len() + disabled_count,
        active_mods: active.len(),
        disabled_mods: disabled_count,
        network_checked: false,
        findings,
    };
    (active, report)
}

// ---------------------------------------------------------------------------
// Optional Modrinth enrichment (client/server side)
// ---------------------------------------------------------------------------

#[derive(Debug, serde::Deserialize)]
struct MrVersionLite {
    #[serde(default)]
    client_side: String,
    #[serde(default)]
    server_side: String,
}

async fn fetch_modrinth_version(
    http: &reqwest::Client,
    version_id: &str,
) -> Option<MrVersionLite> {
    let url = format!("{MODRINTH_BASE}/version/{version_id}");
    let resp = http
        .get(&url)
        .header("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(4))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<MrVersionLite>().await.ok()
}

pub async fn check_profile_compat(
    http: &reqwest::Client,
    instance_dir: &Path,
    profile: &Profile,
) -> CompatReport {
    let (active, mut report) = check_core(instance_dir, profile);
    if active.is_empty() {
        return report;
    }
    let installed = content::scan_installed(instance_dir);
    let mut version_by_file: HashMap<String, String> = HashMap::new();
    for item in &installed.mods {
        if item.disabled {
            continue;
        }
        if let Some(vid) = &item.version_id {
            if !vid.trim().is_empty() {
                version_by_file.insert(item.name.clone(), vid.clone());
            }
        }
    }
    let mut jobs: Vec<(String, String)> = Vec::new();
    for m in &active {
        if let Some(vid) = version_by_file.get(&m.file) {
            jobs.push((m.label(), vid.clone()));
        }
    }
    jobs.truncate(40);
    if jobs.is_empty() {
        return report;
    }
    let mut checked_any = false;
    let mut bad_client: Vec<String> = Vec::new();
    let mut bad_server: Vec<String> = Vec::new();
    let futures: Vec<_> = jobs
        .iter()
        .map(|(label, vid)| {
            let label = label.clone();
            let http = http.clone();
            async move {
                let res = fetch_modrinth_version(&http, vid).await;
                (label, res)
            }
        })
        .collect();
    for (label, res) in futures_util::future::join_all(futures).await {
        if let Some(info) = res {
            checked_any = true;
            if info.client_side.eq_ignore_ascii_case("unsupported") {
                bad_client.push(label.clone());
            }
            if info.server_side.eq_ignore_ascii_case("unsupported") {
                // Client-only mods normally declare server_side=unsupported, so
                // only note it when the client side is not explicitly supported.
                let _ = &label;
            }
        }
    }
    report.network_checked = checked_any;
    if !bad_client.is_empty() {
        report.findings.push(CompatFinding {
            severity: "warning".to_string(),
            code: "server_only_modrinth".to_string(),
            title: "Мод только для сервера (Modrinth)".to_string(),
            message: "По данным Modrinth эти моды не поддерживают клиент — в одиночной игре и на клиенте они не заработают.".to_string(),
            mods: bad_client,
            missing_mod: None,
        });
    }
    let _ = &mut bad_server;
    report.findings = sorted_findings(report.findings);
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(loader: &str, mc: &str, max_mem: u32) -> Profile {
        let mut p = Profile::default();
        p.id = "test".to_string();
        p.loader = loader.to_string();
        p.game_version = mc.to_string();
        p.max_memory_mb = max_mem;
        p
    }

    #[test]
    fn version_ranges_parse_and_match() {
        assert_eq!(version_matches(">=1.20.1 <1.21", "1.20.4"), Some(true));
        assert_eq!(version_matches(">=1.20.1 <1.21", "1.21"), Some(false));
        assert_eq!(version_matches("[1.20,1.21)", "1.20.1"), Some(true));
        assert_eq!(version_matches("[1.20,1.21)", "1.21"), Some(false));
        assert_eq!(version_matches("[1.20.1,)", "1.21.4"), Some(true));
        assert_eq!(version_matches("1.20.x", "1.20.1"), Some(true));
        assert_eq!(version_matches("1.20.x", "1.21.1"), Some(false));
        assert_eq!(version_matches("*", "26.3"), Some(true));
        assert_eq!(version_matches("^1.20.1", "1.20.4"), Some(true));
    }

    #[test]
    fn fabric_metadata_detects_required_and_conflicts() {
        let raw = r#"{
            "id": "samplemod",
            "name": "Sample Mod",
            "version": "1.0.0",
            "depends": {"fabricloader": ">=0.15", "fabric-api": "*", "minecraft": ">=1.20 <1.21"},
            "recommends": {"modmenu": "*"},
            "breaks": {"badmod": "*"}
        }"#;
        let mut m = parse_fabric_json(raw).unwrap();
        m.file = "samplemod.jar".to_string();
        let mut bad = parse_fabric_json(r#"{"id":"badmod","name":"Bad Mod","version":"1"}"#).unwrap();
        bad.file = "badmod.jar".to_string();
        let p = profile("fabric", "1.20.4", 4096);
        let findings = analyze_mods(&[m.clone()], &p);
        assert!(findings.iter().any(|f| f.code == "missing_required_dependency"
            && f.message.contains("fabric-api")));
        assert!(findings.iter().any(|f| f.code == "missing_recommended_dependency"));
        assert!(!findings.iter().any(|f| f.code == "minecraft_version"));
        let findings = analyze_mods(&[m, bad], &profile("fabric", "1.21.1", 4096));
        assert!(findings.iter().any(|f| f.code == "explicit_conflict"));
        assert!(findings.iter().any(|f| f.code == "minecraft_version"));
    }

    #[test]
    fn forge_toml_detects_loader_and_duplicates() {
        let raw = r#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="examplemod"
version="1.2.3"
displayName="Example Mod"
[[dependencies.examplemod]]
    modId="forge"
    mandatory=true
    versionRange="[47,)"
[[dependencies.examplemod]]
    modId="minecraft"
    mandatory=true
    versionRange="[1.20.1,1.21)"
    ordering="NONE"
    side="BOTH"
"#;
        let m = parse_forge_toml(raw, LoaderKind::Forge).unwrap();
        assert_eq!(m.id, "examplemod");
        assert_eq!(m.version, "1.2.3");
        assert!(m.deps.iter().any(|d| d.id == "minecraft"));
        let p = profile("forge", "1.21", 4096);
        let findings = analyze_mods(&[m.clone()], &p);
        assert!(findings.iter().any(|f| f.code == "minecraft_version"));
        let p = profile("fabric", "1.20.1", 4096);
        let findings = analyze_mods(&[m.clone(), m], &p);
        assert!(findings.iter().any(|f| f.code == "wrong_loader"));
        assert!(findings.iter().any(|f| f.code == "duplicate_mod_id"));
    }

    #[test]
    fn heuristics_report_optimizers_server_only_and_ram() {
        let mut a = parse_fabric_json(r#"{"id":"sodium","name":"Sodium","version":"1"}"#).unwrap();
        a.file = "sodium.jar".into();
        let mut b = parse_fabric_json(r#"{"id":"optifine","name":"OptiFine","version":"1","environment":"server"}"#).unwrap();
        b.file = "OptiFine.jar".into();
        let mut v = Vec::new();
        for i in 0..10 {
            let mut m = parse_fabric_json(&format!(r#"{{"id":"mod{i}","name":"Mod {i}","version":"1"}}"#)).unwrap();
            m.file = format!("mod{i}.jar");
            v.push(m);
        }
        v.push(a);
        v.push(b);
        let findings = analyze_mods(&v, &profile("fabric", "1.20.1", 1024));
        assert!(findings.iter().any(|f| f.code == "duplicate_purpose"));
        assert!(findings.iter().any(|f| f.code == "server_only_mod"));
        assert!(findings.iter().any(|f| f.code == "low_memory"));
    }
}
