//! Mod compatibility checker (Stage 8 / v0.10.0).
//!
//! Inspects `mods/*.jar` metadata (Fabric / Quilt / Forge / NeoForge) and
//! produces a report with findings grouped by severity: "error" (likely crash),
//! "warning" (may start, but with issues/lag) and "info".

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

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
    #[allow(dead_code)]
    version: String,
    kind: Option<LoaderKind>,
    provides: Vec<String>,
    /// Mod ids/provides contributed by nested (Jar-in-Jar) jars.
    bundled: Vec<String>,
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
            let b = version_parts(base);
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
        bundled: Vec::new(),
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
        bundled: Vec::new(),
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
    let index = mods.iter().position(|m| !m.0.is_empty())?;
    let (id, version, name) = mods.remove(index);
    // A single jar may declare several mod ids; the rest count as provided ids.
    let mut provided: Vec<String> = mods
        .into_iter()
        .filter(|m| !m.0.is_empty())
        .map(|m| m.0)
        .collect();
    provided.sort();
    provided.dedup();
    let deps = deps_by_owner.remove(&id).unwrap_or_default();
    Some(ModFile {
        file: String::new(),
        id,
        name: if name.is_empty() { String::new() } else { name },
        version,
        kind: Some(kind),
        provides: provided,
        bundled: Vec::new(),
        environment: None,
        deps,
    })
}

fn read_zip_text<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    names: &[&str],
    limit: usize,
) -> Option<String> {
    for name in names {
        if let Ok(entry) = zip.by_name(name) {
            let mut raw = String::new();
            if entry.take(limit as u64).read_to_string(&mut raw).is_ok() {
                return Some(raw);
            }
        }
    }
    None
}

/// Reads metadata from an opened archive (jar or nested jar), returning the
/// primary mod (if any) and the ids of bundled nested jars.
fn read_archive_meta<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    depth: usize,
) -> (Option<ModFile>, Vec<String>) {
    let mut main: Option<ModFile> = None;
    let mut jar_paths: Vec<String> = Vec::new();

    if let Some(raw) = read_zip_text(zip, &["fabric.mod.json"], 4 * 1024 * 1024) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(arr) = v.get("jars").and_then(|x| x.as_array()) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        jar_paths.push(s.trim().to_string());
                    }
                }
            }
        }
        main = parse_fabric_json(&raw);
    }
    if main.is_none() {
        if let Some(raw) = read_zip_text(zip, &["quilt.mod.json"], 4 * 1024 * 1024) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if let Some(arr) = v
                    .pointer("/quilt_loader/jars")
                    .and_then(|x| x.as_array())
                {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            jar_paths.push(s.trim().to_string());
                        }
                    }
                }
            }
            main = parse_quilt_json(&raw);
        }
    }
    if main.is_none() {
        if let Some(raw) = read_zip_text(zip, &["META-INF/neoforge.mods.toml"], 4 * 1024 * 1024) {
            main = parse_forge_toml(&raw, LoaderKind::NeoForge);
        }
    }
    if main.is_none() {
        if let Some(raw) = read_zip_text(zip, &["META-INF/mods.toml"], 4 * 1024 * 1024) {
            main = parse_forge_toml(&raw, LoaderKind::Forge);
        }
    }

    // Collect candidate nested jars: declared in metadata plus standard
    // Jar-in-Jar folders used by Fabric/Quilt/Forge/NeoForge.
    let mut entries: Vec<(String, usize)> = (0..zip.len())
        .filter_map(|i| {
            let entry = zip.by_index_raw(i).ok()?;
            Some((entry.name().to_string(), entry.size() as usize))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, _) in &entries {
        let lower = name.to_lowercase();
        let in_jij_dir = lower.starts_with("meta-inf/jars/")
            || lower.starts_with("meta-inf/jarjar/")
            || lower.starts_with("meta-inf/jars/")
            || lower.starts_with("jars/");
        if lower.ends_with(".jar") && in_jij_dir {
            if !jar_paths.iter().any(|p| p.eq_ignore_ascii_case(name)) {
                jar_paths.push(name.clone());
            }
        }
    }
    // Jar-in-Jar metadata (Forge/NeoForge) lists nested jars explicitly.
    if let Some(raw) = read_zip_text(zip, &["META-INF/jarjar/metadata.json"], 1024 * 1024) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(arr) = v.get("jars").and_then(|x| x.as_array()) {
                for item in arr {
                    if let Some(path) = item
                        .get("path")
                        .and_then(|p| p.as_str())
                        .map(|p| p.trim().to_string())
                    {
                        if !jar_paths.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
                            jar_paths.push(path);
                        }
                    }
                }
            }
        }
    }

    let mut bundled: Vec<String> = Vec::new();
    if depth < 2 {
        let mut processed = 0usize;
        for path in &jar_paths {
            if processed >= 64 {
                break;
            }
            let lower = path.to_lowercase();
            if !lower.ends_with(".jar") {
                continue;
            }
            let Ok(entry) = zip.by_name(path) else { continue };
            if entry.size() > 32 * 1024 * 1024 {
                continue;
            }
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            if entry.take(32 * 1024 * 1024).read_to_end(&mut bytes).is_err() {
                continue;
            }
            processed += 1;
            let Ok(mut nested) = zip::ZipArchive::new(Cursor::new(bytes)) else {
                continue;
            };
            let (nested_main, nested_bundled) = read_archive_meta(&mut nested, depth + 1);
            if let Some(m) = nested_main {
                bundled.push(m.id.clone());
                bundled.extend(m.provides.iter().cloned());
                bundled.extend(m.bundled.into_iter());
            }
            bundled.extend(nested_bundled);
        }
    }
    if let Some(m) = main.as_mut() {
        for id in &bundled {
            if !m.provides.contains(id) && *id != m.id {
                m.provides.push(id.clone());
            }
        }
    }
    (main, bundled)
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
        bundled: Vec::new(),
        environment: None,
        deps: Vec::new(),
    };
    let Ok(file) = File::open(path) else { return result };
    let Ok(mut zip) = zip::ZipArchive::new(file) else { return result };
    let (main, bundled) = read_archive_meta(&mut zip, 0);
    match main {
        Some(mut meta) => {
            meta.file = file_name.to_string();
            meta.bundled = bundled;
            meta
        }
        None => {
            result.bundled = bundled;
            result
        }
    }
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

/// Lowercases a mod id and normalizes separators (`_` and `-` are treated as
/// the same separator by most loaders in practice).
pub fn normalize_mod_id(id: &str) -> String {
    id.trim()
        .to_ascii_lowercase()
        .replace('_', "-")
        .replace(' ', "-")
}

/// Maps well-known aliases to one canonical id so that, for example,
/// `fabric_api`, `fabric-api` and `quilted_fabric_api` resolve together.
pub fn canonical_mod_id(id: &str) -> String {
    let norm = normalize_mod_id(id);
    match norm.as_str() {
        "fabric-api" | "fabric-api-base" | "quilted-fabric-api"
        | "quilt-fabric-api" | "quilted-fabric-api-base" => "fabric-api".to_string(),
        "cloth-config" | "cloth-config2" | "cloth-config-fabric" | "clothconfig" => {
            "cloth-config".to_string()
        }
        "modmenu" | "mod-menu" => "modmenu".to_string(),
        "architectury" | "architectury-api" => "architectury-api".to_string(),
        "sodium" | "sodium-fabric" => "sodium".to_string(),
        "iris" | "iris-shaders" => "iris".to_string(),
        "fabric-loader" | "fabricloader" | "fabric-loader-2" => "fabricloader".to_string(),
        "quilt-loader" | "quilt-loader-2" | "quiltloader" => "quilt-loader".to_string(),
        "neoforge" | "neoforged" => "neoforge".to_string(),
        "minecraftforge" | "forge" => "forge".to_string(),
        "mod-id-helper" => norm,
        _ => norm,
    }
}

fn is_builtin_dep(id: &str) -> bool {
    let canon = canonical_mod_id(id);
    BUILTIN_DEPS
        .iter()
        .any(|b| *b == id.trim().to_ascii_lowercase() || canonical_mod_id(b) == canon)
}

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

    // Normalized ids + provides (+ nested Jar-in-Jar ids) for dependency resolution.
    let mut by_id: HashMap<String, Vec<&ModFile>> = HashMap::new();
    let mut available: HashSet<String> = BUILTIN_DEPS
        .iter()
        .map(|s| canonical_mod_id(s))
        .collect();
    for m in mods {
        by_id
            .entry(canonical_mod_id(&m.id))
            .or_default()
            .push(m);
        available.insert(canonical_mod_id(&m.id));
        for p in &m.provides {
            available.insert(canonical_mod_id(p));
        }
        for p in &m.bundled {
            available.insert(canonical_mod_id(p));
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
            if is_builtin_dep(&dep.id) {
                continue;
            }
            let dep_canon = canonical_mod_id(&dep.id);
            match dep.kind {
                DepKind::Required => {
                    if !available.contains(&dep_canon) {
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
                    if !available.contains(&dep_canon) {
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
                    if available.contains(&dep_canon) {
                        if let Some(other) = by_id
                            .get(&dep_canon)
                            .and_then(|v| v.iter().copied().find(|o| o.id != m.id || o.file != m.file))
                        {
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

/// Stable fingerprint of the `mods` folder: changes whenever files are added,
/// removed, resized or replaced.
pub fn mods_fingerprint(instance_dir: &Path) -> String {
    let mods_dir = instance_dir.join("mods");
    let mut entries: Vec<String> = Vec::new();
    if let Ok(read) = fs::read_dir(&mods_dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = entry.metadata().ok();
            let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            entries.push(format!("{name}|{len}|{modified}"));
        }
    }
    entries.sort();
    let mut hasher = Sha256::new();
    for e in entries {
        hasher.update(e.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect::<String>()
}

const CONFIRMED_FILE_NAME: &str = "compat-confirmed.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ConfirmedEntry {
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    missing: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ConfirmedStore {
    #[serde(default)]
    profiles: HashMap<String, ConfirmedEntry>,
}

fn confirmed_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CONFIRMED_FILE_NAME)
}

fn load_confirmed(data_dir: &Path) -> ConfirmedStore {
    fs::read_to_string(confirmed_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<ConfirmedStore>(&raw).ok())
        .unwrap_or_default()
}

fn save_confirmed(data_dir: &Path, store: &ConfirmedStore) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("Ошибка сериализации подтверждений: {e}"))?;
    let path = confirmed_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось сохранить подтверждения: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Не удалось сохранить подтверждения: {e}"))?;
    Ok(())
}

fn missing_required_ids(instance_dir: &Path) -> Vec<String> {
    let dummy = Profile {
        loader: "fabric".to_string(),
        game_version: String::new(),
        ..Default::default()
    };
    let (_active, report) = check_core(instance_dir, &dummy);
    let mut ids: Vec<String> = Vec::new();
    for f in report.findings {
        if f.code != "missing_required_dependency" {
            continue;
        }
        if let Some(id) = f.missing_mod {
            if !ids.iter().any(|x| canonical_mod_id(x) == canonical_mod_id(&id)) {
                ids.push(id);
            }
        }
    }
    ids
}

/// Remembers which missing dependencies existed when the game launched and
/// exited normally, together with the mods folder fingerprint. The list is
/// valid only while the mods folder stays unchanged.
pub fn confirm_profile_missing(data_dir: &Path, profile_id: &str, instance_dir: &Path) {
    if profile_id.trim().is_empty() {
        return;
    }
    let mut store = load_confirmed(data_dir);
    let missing = missing_required_ids(instance_dir);
    if missing.is_empty() {
        if store.profiles.remove(profile_id).is_some() {
            let _ = save_confirmed(data_dir, &store);
        }
        return;
    }
    store.profiles.insert(
        profile_id.to_string(),
        ConfirmedEntry {
            fingerprint: mods_fingerprint(instance_dir),
            missing,
        },
    );
    let _ = save_confirmed(data_dir, &store);
}

/// Drops confirmations for a profile (e.g. after a crash, so missing deps show again).
pub fn clear_profile_confirmed(data_dir: &Path, profile_id: &str) {
    if profile_id.trim().is_empty() {
        return;
    }
    let mut store = load_confirmed(data_dir);
    if store.profiles.remove(profile_id).is_some() {
        let _ = save_confirmed(data_dir, &store);
    }
}

/// Reads and parses the `mods` folder (used by the optimization audit too).
pub fn active_mod_ids(instance_dir: &Path) -> (HashSet<String>, Vec<String>) {
    let dummy = Profile {
        loader: "fabric".to_string(),
        game_version: String::new(),
        ..Default::default()
    };
    let (active, _) = check_core(instance_dir, &dummy);
    let mut ids: HashSet<String> = HashSet::new();
    let mut file_titles: Vec<String> = Vec::new();
    for m in &active {
        ids.insert(canonical_mod_id(&m.id));
        for p in &m.provides {
            ids.insert(canonical_mod_id(p));
        }
        for p in &m.bundled {
            ids.insert(canonical_mod_id(p));
        }
        file_titles.push(m.file.to_lowercase());
    }
    (ids, file_titles)
}

pub async fn check_profile_compat(
    http: &reqwest::Client,
    data_dir: &Path,
    instance_dir: &Path,
    profile: &Profile,
) -> CompatReport {
    let (active, mut report) = check_core(instance_dir, profile);

    // Dependencies confirmed by a previous successful session disappear while
    // the mods folder is unchanged; a crash clears the record.
    let confirmed_store = load_confirmed(data_dir);
    if let Some(entry) = confirmed_store.profiles.get(&profile.id) {
        if entry.fingerprint == mods_fingerprint(instance_dir) {
            let confirmed: HashSet<String> = entry
                .missing
                .iter()
                .map(|s| canonical_mod_id(s))
                .collect();
            report.findings.retain(|f| {
                !(f.code == "missing_required_dependency"
                    && f.missing_mod
                        .as_ref()
                        .is_some_and(|m| confirmed.contains(&canonical_mod_id(m))))
            });
        }
    }

    // Split missing required dependencies into "available on Modrinth" (real
    // errors) and "not listed on Modrinth" (non-blocking warning).
    let mut missing_ids: Vec<String> = Vec::new();
    for f in &report.findings {
        if f.code != "missing_required_dependency" {
            continue;
        }
        if let Some(id) = &f.missing_mod {
            if !missing_ids
                .iter()
                .any(|x| canonical_mod_id(x) == canonical_mod_id(id))
            {
                missing_ids.push(id.clone());
            }
        }
    }
    missing_ids.truncate(20);
    if !missing_ids.is_empty() {
        let futures: Vec<_> = missing_ids
            .iter()
            .map(|id| {
                let id = id.clone();
                let http = http.clone();
                async move {
                    let result = crate::modpack::resolve_project_ref(&http, &id).await;
                    (canonical_mod_id(&id), result)
                }
            })
            .collect();
        let mut lookup_map: HashMap<String, Result<String, String>> = HashMap::new();
        for (id, result) in futures_util::future::join_all(futures).await {
            lookup_map.insert(id, result);
        }
        for f in report.findings.iter_mut() {
            if f.code != "missing_required_dependency" {
                continue;
            }
            let Some(missing) = f.missing_mod.clone() else { continue };
            let canon = canonical_mod_id(&missing);
            if let Some(Err(err)) = lookup_map.get(&canon) {
                let unlisted = err.contains("не найден");
                f.severity = "warning".to_string();
                if unlisted {
                    f.code = "missing_dependency_unlisted".to_string();
                    f.title = "Зависимость не найдена на Modrinth".to_string();
                    f.message.push_str(
                        " На Modrinth этот мод не найден — возможно, он встроен в сборку или отсутствует в каталоге. Запуск не блокируется.",
                    );
                } else {
                    f.code = "missing_dependency_unchecked".to_string();
                    f.title = "Не удалось проверить зависимость".to_string();
                    f.message.push_str(&format!(
                        " Не удалось проверить наличие на Modrinth ({err}). Запуск не блокируется."
                    ));
                }
                f.missing_mod = None;
            }
        }
    }

    if active.is_empty() {
        report.findings = sorted_findings(report.findings);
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

    #[test]
    fn id_normalization_and_aliases_merge_equivalent_ids() {
        assert_eq!(normalize_mod_id(" Cloth_Config "), "cloth-config");
        assert_eq!(normalize_mod_id("mod_menu"), "mod-menu");
        assert_eq!(canonical_mod_id("cloth_config"), "cloth-config");
        assert_eq!(canonical_mod_id("clothconfig"), "cloth-config");
        assert_eq!(canonical_mod_id("fabric_api"), "fabric-api");
        assert_eq!(canonical_mod_id("quilted_fabric_api"), "fabric-api");
        assert_eq!(canonical_mod_id("mod_menu"), "modmenu");
        assert_eq!(canonical_mod_id("architectury"), "architectury-api");
        assert_eq!(canonical_mod_id("fabricloader"), "fabricloader");
        assert_eq!(canonical_mod_id("fabric"), "fabric");
        assert!(is_builtin_dep("fabricloader"));
        assert!(!is_builtin_dep("fabric_api"));
        let mut lib = parse_fabric_json(r#"{"id":"cloth_config","name":"Cloth Config","version":"1"}"#).unwrap();
        lib.file = "cloth.jar".into();
        let mut mod_a = parse_fabric_json(r#"{"id":"example","name":"Example","version":"1","depends":{"cloth-config":"*"}}"#).unwrap();
        mod_a.file = "example.jar".into();
        let findings = analyze_mods(&[mod_a, lib], &profile("fabric", "1.21.1", 4096));
        assert!(!findings.iter().any(|f| f.code == "missing_required_dependency"));
    }

    #[test]
    fn forge_toml_collects_multiple_mods_as_provides() {
        let raw = r#"
modLoader="javafml"
[[mods]]
modId="mainmod"
version="1.0"
displayName="Main Mod"
[[mods]]
modId="companionlib"
version="1.0"
displayName="Companion Lib"
"#;
        let m = parse_forge_toml(raw, LoaderKind::Forge).unwrap();
        assert_eq!(m.id, "mainmod");
        assert_eq!(m.provides, vec!["companionlib".to_string()]);
    }

    fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, zip_bytes(entries)).unwrap();
    }

    #[test]
    fn nested_jars_supply_provides_and_dependencies() {
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-compat-nested-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let nested = zip_bytes(&[(
            "fabric.mod.json",
            br#"{"id":"fabric-api","name":"Fabric API","version":"0.100"}"#,
        )]);
        let outer = zip_bytes(&[
            (
                "fabric.mod.json",
                br#"{"id":"wrapper","name":"Wrapper","version":"1","depends":{"fabric_api":"*"}}"#,
            ),
            ("META-INF/jars/fabric-api.jar", &nested),
        ]);
        let path = dir.join("mods").join("wrapper.jar");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &outer).unwrap();
        let m = parse_jar(&path, "wrapper.jar");
        assert_eq!(m.id, "wrapper");
        assert!(m.provides.iter().any(|p| canonical_mod_id(p) == "fabric-api"));
        assert!(m.bundled.iter().any(|p| canonical_mod_id(p) == "fabric-api"));
        let findings = analyze_mods(&[m], &profile("fabric", "1.21.1", 4096));
        assert!(!findings.iter().any(|f| f.code == "missing_required_dependency"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn confirmation_is_tied_to_mods_fingerprint() {
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-compat-confirm-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let instance = dir.join("instance");
        let data = dir.join("data");
        write_zip(
            &instance.join("mods").join("mod.jar"),
            &[(
                "fabric.mod.json",
                br#"{"id":"mod","name":"Mod","version":"1","depends":{"ghostlib":"*"}}"#,
            )],
        );
        let (_, report) = check_core(&instance, &profile("fabric", "1.21.1", 4096));
        assert!(report.findings.iter().any(|f| {
            f.code == "missing_required_dependency"
                && f.missing_mod.as_deref() == Some("ghostlib")
        }));
        confirm_profile_missing(&data, "p1", &instance);
        let store = load_confirmed(&data);
        let entry = store.profiles.get("p1").expect("confirmation saved");
        assert_eq!(entry.missing, vec!["ghostlib".to_string()]);
        assert_eq!(entry.fingerprint, mods_fingerprint(&instance));

        // Adding another mod changes the folder fingerprint.
        write_zip(&instance.join("mods").join("other.jar"), &[("dummy.txt", b"x")]);
        assert_ne!(mods_fingerprint(&instance), entry.fingerprint);

        clear_profile_confirmed(&data, "p1");
        assert!(!load_confirmed(&data).profiles.contains_key("p1"));
        let _ = fs::remove_dir_all(&dir);
    }
}
