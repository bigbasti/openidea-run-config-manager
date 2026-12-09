//! Project-file detection of `detectQuarkus.ts`, `findQuarkusProfiles.ts` and `detectQuarkusPort`
//! of `services/detectProjectPort.ts`. Paths are absolute, like the rest of the Java detection.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::adapters::java_shared::fs::{resources_dirs, BuildTool, Fs};
use crate::probe;

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuarkusInfo {
    pub build_tool: BuildTool,
    /// `io.quarkus` / `quarkus-maven-plugin` in the build file; `false` when only a `quarkus.*` key
    /// of `application.*` matched.
    pub strong_signal: bool,
}

static STRONG: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)quarkus-maven-plugin|io\.quarkus"));
static WEAK_KEY: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*quarkus\."));
static WEAK_BLOCK: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*quarkus\s*:\s*$"));

/// `readQuarkusInfo`: `None` when the folder is neither a Maven nor a Gradle build, or shows no
/// Quarkus signal at all.
pub fn read_quarkus_info(fs: &Fs, folder: &str) -> Option<QuarkusInfo> {
    let has_pom = fs.exists(&fs.child(folder, "pom.xml"));
    let has_kts = fs.exists(&fs.child(folder, "build.gradle.kts"));
    let has_gradle = has_kts || fs.exists(&fs.child(folder, "build.gradle"));
    if !has_pom && !has_gradle {
        return None;
    }
    let build_tool = if has_pom { BuildTool::Maven } else { BuildTool::Gradle };
    let build_file = if has_pom {
        "pom.xml"
    } else if has_kts {
        "build.gradle.kts"
    } else {
        "build.gradle"
    };
    let text = fs.read_in(folder, build_file).unwrap_or_default();
    if STRONG.is_match(&text) {
        return Some(QuarkusInfo { build_tool, strong_signal: true });
    }
    // Weak fallback, kept conservative so Spring / Micronaut apps are not matched.
    has_quarkus_property_key(fs, folder).then_some(QuarkusInfo { build_tool, strong_signal: false })
}

const APPLICATION_FILES: [&str; 3] = [
    "src/main/resources/application.properties",
    "src/main/resources/application.yml",
    "src/main/resources/application.yaml",
];

fn has_quarkus_property_key(fs: &Fs, folder: &str) -> bool {
    APPLICATION_FILES.iter().any(|rel| {
        fs.read_in(folder, rel).filter(|t| !t.is_empty()).is_some_and(|t| WEAK_KEY.is_match(&t) || WEAK_BLOCK.is_match(&t))
    })
}

// ---- profiles ----

static PROFILE_FILE: LazyLock<Regex> = LazyLock::new(|| re(r"^application-([^.]+)\.(properties|yml|yaml)$"));
static BASE_FILE: LazyLock<Regex> = LazyLock::new(|| re(r"^application\.(properties|yml|yaml)$"));
static PROPERTY_PREFIX: LazyLock<Regex> = LazyLock::new(|| re(r#"(?m)^\s*%([\w,"\s-]+?)\."#));
static YAML_BLOCK: LazyLock<Regex> = LazyLock::new(|| re(r#"(?m)^\s*"?%([\w,\s-]+?)"?\s*:\s*$"#));

/// Directories listed through the shell as well (files the project index ignores, such as a
/// `.gitignore`d `application-local.yml`).
const MAX_LISTED_DIRS: usize = 32;

/// `splitProfileList`: `dev,test` / `"dev, test"` into the single names.
fn split_profile_list(raw: &str) -> impl Iterator<Item = String> + '_ {
    let cleaned: String = raw.chars().filter(|c| *c != '"' && !c.is_whitespace()).collect();
    cleaned.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>().into_iter()
}

/// `findQuarkusProfiles`: `application-<profile>.*` file names plus the `%<profile>.` keys and
/// top-level `"%<profile>":` blocks of the base `application.*` files, of every module's
/// `resources` directory, sorted and deduplicated.
pub fn find_quarkus_profiles(fs: &Fs, folder: &str) -> Vec<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    for (i, (dir, mut files)) in resources_dirs(fs, folder).into_iter().enumerate() {
        let abs = fs.child(folder, &dir);
        if i < MAX_LISTED_DIRS {
            files.extend(probe::list_dir(fs.project, &abs));
        }
        for name in &files {
            if let Some(c) = PROFILE_FILE.captures(name) {
                found.insert(c[1].to_string());
            } else if BASE_FILE.is_match(name) {
                let Some(text) = fs.read_in(&abs, name).filter(|t| !t.is_empty()) else { continue };
                for re in [&PROPERTY_PREFIX, &YAML_BLOCK] {
                    for m in re.captures_iter(&text) {
                        found.extend(split_profile_list(&m[1]));
                    }
                }
            }
        }
    }
    found.into_iter().collect()
}

// ---- port ----

/// `extractPropertyPort`: the first line whose key is `key`; a number or `${NAME:number}`.
fn extract_property_port(text: &str, key: &str) -> Option<u32> {
    static DIRECT: LazyLock<Regex> = LazyLock::new(|| re(r"^(\d+)$"));
    static DEFAULTED: LazyLock<Regex> = LazyLock::new(|| re(r"^\$\{[^:]+:(\d+)\}$"));
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((lhs, rhs)) = line.split_once('=') else { continue };
        if lhs.trim() != key {
            continue;
        }
        let rhs = rhs.trim();
        return DIRECT.captures(rhs).or_else(|| DEFAULTED.captures(rhs)).and_then(|c| c[1].parse().ok());
    }
    None
}

/// `extractYamlPort`: the flattened `a.b.c: 1` form, else the nested form (a key at each depth,
/// the first numeric value of the last one). Not a real YAML parser, like the TS code.
fn extract_yaml_port(text: &str, path: &[&str]) -> Option<u32> {
    let flat = re(&format!(r"(?m)^\s*{}\s*:\s*(\d+)\s*$", path.iter().map(|p| regex::escape(p)).collect::<Vec<_>>().join(r"\.")));
    if let Some(c) = flat.captures(text) {
        return c[1].parse().ok();
    }
    let mut depth = 0;
    for raw in text.split('\n') {
        if depth >= path.len() {
            break;
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix(path[depth]).map(str::trim_start).and_then(|r| r.strip_prefix(':')) else { continue };
        if depth == path.len() - 1 {
            let rhs = rest.trim();
            return if !rhs.is_empty() && rhs.chars().all(|c| c.is_ascii_digit()) { rhs.parse().ok() } else { None };
        }
        depth += 1;
    }
    None
}

/// `extractYamlPortWithProfile`: the same inside the top-level `"%<profile>":` block.
fn extract_yaml_port_with_profile(text: &str, profile: &str, path: &[&str]) -> Option<u32> {
    let header = re(&format!(r#"^"?%{}"?\s*:\s*$"#, regex::escape(profile)));
    let lines: Vec<&str> = text.split('\n').collect();
    let start = lines.iter().position(|l| header.is_match(l))? + 1;
    let mut block: Vec<&str> = Vec::new();
    for l in &lines[start..] {
        if !l.trim().is_empty() && !l.starts_with(char::is_whitespace) {
            break;
        }
        block.push(l);
    }
    let min_indent = block.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let dedented: Vec<&str> = block.iter().map(|l| l.get(min_indent..).unwrap_or("")).collect();
    extract_yaml_port(&dedented.join("\n"), path)
}

/// `detectQuarkusPort`: `quarkus.http.port` of the folder's own `application.*`; a `%<profile>`
/// entry wins over the plain value, the plain value is the fallback.
pub fn detect_quarkus_port(fs: &Fs, folder: &str, profile: Option<&str>) -> Option<u32> {
    let profile = profile.filter(|p| !p.is_empty());
    let mut fallback: Option<u32> = None;
    for rel in APPLICATION_FILES {
        let Some(text) = fs.read_in(folder, rel).filter(|t| !t.is_empty()) else { continue };
        let found = if rel.ends_with(".properties") {
            let scoped = profile.and_then(|p| extract_property_port(&text, &format!("%{p}.quarkus.http.port")));
            (scoped, extract_property_port(&text, "quarkus.http.port"))
        } else {
            let scoped = profile.and_then(|p| extract_yaml_port_with_profile(&text, p, &["quarkus", "http", "port"]));
            (scoped, extract_yaml_port(&text, &["quarkus", "http", "port"]))
        };
        if let Some(p) = found.0.filter(|p| *p > 0) {
            return Some(p);
        }
        if fallback.is_none() {
            fallback = found.1.filter(|p| *p > 0);
        }
    }
    fallback
}
