//! Auto-create: finds modules the adapters recognise and turns them into new configurations
//! (port of `autoCreateConfigs` of `src/extension.ts` with `ProjectScanner`).
//!
//! The scan runs every adapter's `detect` over a handful of folders, so callers run it inside
//! `host::begin_task`; it is never part of listing or `push_tree`. It stops starting new folders
//! once its time budget is spent, when the user cancels, or after [`MAX_FOLDERS`] folders.

use std::time::{Duration, Instant};

use openidea_plugin::{host, FileKind, Project};
use serde_json::{json, Value};

use crate::adapters::{self, Adapter, Detection};
use crate::editor::bridge::{overlay, root_name};
use crate::store::{ConfigStore, Loaded};

/// Types in the order they claim a folder: Spring Boot before Quarkus (a hybrid project picks
/// Spring Boot), Quarkus before Tomcat (which matches anything producing a WAR), Java is the
/// build-tool catch-all (its detector bails on framework markers), npm last (lots of Java
/// projects carry a package.json for tooling).
pub const PRIORITY: [&str; 5] = ["spring-boot", "quarkus", "tomcat", "java", "npm"];

/// Time after which no new folder is started.
pub const BUDGET: Duration = Duration::from_secs(45);

/// At most this many folders are looked at in one scan.
pub const MAX_FOLDERS: usize = 150;

/// Folders never scanned (build output and tool state), besides hidden ones.
const SKIP: [&str; 10] = ["node_modules", "target", "build", "out", ".gradle", ".idea", ".vscode", ".git", "dist", "bin"];

/// What a scan found.
#[derive(Debug, Default)]
pub struct Scan {
    /// New configurations (complete objects with a fresh id), in folder order.
    pub found: Vec<Value>,
    /// `<path> (<type>, already exists)`.
    pub skipped: Vec<String>,
    /// Parallel to `found`: the first validation message of a configuration that still needs
    /// something (a Java project without a main class, Tomcat without an installation), else `None`.
    /// Like the VS Code extension, such configurations are still created; the user completes them.
    pub incomplete: Vec<Option<String>>,
    pub scanned: usize,
    pub total: usize,
    /// Why the scan ended early, in words for the user.
    pub stopped: Option<String>,
}

fn norm(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_string()
}

fn join(base: &str, name: &str) -> String {
    if base.is_empty() { name.to_string() } else { format!("{base}/{name}") }
}

/// `(type, projectPath)` of every valid configuration of run.json.
fn existing(project: &Project) -> Vec<(String, String)> {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f.configs().0.iter().map(|c| (c.kind().to_string(), norm(c.project_path()))).collect(),
        _ => Vec::new(),
    }
}

/// Names of the direct child folders of `base` that hold a marker file, from the project index.
fn marker_children(project: &Project, base: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for marker in ["package.json", "pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"] {
        let glob = if base.is_empty() { format!("*/{marker}") } else { format!("{base}/*/{marker}") };
        for abs in project.find_files(&glob, 500).unwrap_or_default() {
            let Some(rel) = crate::editor::relative_to_root(crate::util::platform::current(), &project.root().unwrap_or_default(), &abs) else { continue };
            let below = if base.is_empty() { rel.as_str() } else { rel.strip_prefix(&format!("{base}/")).unwrap_or("") };
            if let Some((dir, file)) = below.split_once('/') {
                if file == marker && !names.iter().any(|n| n == dir) {
                    names.push(dir.to_string());
                }
            }
        }
    }
    names
}

/// The folder itself, then its direct child directories (hidden and build-output ones skipped).
fn candidates(project: &Project, base: &str) -> Vec<String> {
    let mut out = vec![base.to_string()];
    let root = project.root().unwrap_or_default();
    let abs = crate::util::platform::current().join(&root, base);
    let mut names = crate::probe::list_dir(project, &abs);
    if names.is_empty() {
        // No shell (process capability denied): direct children that hold a build marker.
        names = marker_children(project, base);
    }
    names.sort();
    for name in names {
        if name.starts_with('.') || SKIP.contains(&name.as_str()) {
            continue;
        }
        let rel = join(base, &name);
        if project.stat(&crate::util::platform::current().join(&root, &rel)).is_ok_and(|s| s.kind == FileKind::Directory) {
            out.push(rel);
        }
    }
    out
}

/// Did `detect` find a project of its type? The adapters answer "no" with their blank defaults.
fn recognised(kind: &str, project: &Project, rel: &str, d: &Detection) -> bool {
    match kind {
        // Tomcat takes any folder; only one that produced a WAR / exploded app counts here.
        "tomcat" => {
            let fs = adapters::java_shared::fs::Fs::new(project);
            !adapters::tomcat::detect::find_tomcat_artifacts(&fs, &fs.abs(rel)).is_empty()
        }
        "npm" => adapters::npm::package_json::read_package_json_info(project, rel).is_some(),
        // Spring Boot, Quarkus, Java: a real detection has a context. Java answers a framework
        // folder (Spring / Quarkus / Tomcat markers) with an empty context and pending fields only.
        _ => d.context != json!({}),
    }
}

fn detect_folder(project: &Project, rel: &str) -> Option<(&'static dyn Adapter, Detection)> {
    for kind in PRIORITY {
        let Some(adapter) = adapters::adapter(kind) else { continue };
        let detection = adapter.detect(project, rel);
        if recognised(kind, project, rel, &detection) {
            return Some((adapter, detection));
        }
    }
    None
}

/// `deriveConfigName` of `src/extension.ts` (auto-create only): the folder's basename, capitalised,
/// then a suffix per type. The project root's name stands in for the root folder.
pub fn derive_config_name(root: &str, rel: &str, kind: &str) -> String {
    let base = rel.rsplit('/').find(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| root_name(root));
    let base = if base.is_empty() { "app".to_string() } else { base };
    let suffix = match kind {
        "spring-boot" => "API",
        "quarkus" => "Quarkus",
        "tomcat" => "Tomcat",
        "java" => "Java",
        "custom-command" => "Script",
        "docker" => "Container",
        _ => "Web",
    };
    let mut cs = base.chars();
    let pretty: String = cs.next().map(|c| c.to_uppercase().chain(cs).collect()).unwrap_or_default();
    format!("{pretty} {suffix}")
}

/// The new configuration for a recognised folder.
fn build(root: &str, rel: &str, adapter: &dyn Adapter, defaults: &Value) -> Value {
    let base = json!({"env": {}, "programArgs": "", "vmArgs": ""});
    let top = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "name": derive_config_name(root, rel, adapter.kind()),
        "type": adapter.kind(),
        "projectPath": rel,
        "workspaceFolder": root_name(root),
    });
    let mut cfg = overlay(&overlay(&base, defaults), &top);
    if !cfg.get("typeOptions").is_some_and(Value::is_object) {
        cfg["typeOptions"] = json!({});
    }
    cfg
}

/// Scans `base` (project-relative, `""` is the root) and its direct child folders. Reports one
/// step per folder to `task`; ends early after `budget`, on cancel, or after [`MAX_FOLDERS`].
pub fn scan(project: &Project, base: &str, budget: Duration, task: &host::Task) -> Scan {
    let started = Instant::now();
    let root = project.root().unwrap_or_default();
    let base = norm(base);
    let known = existing(project);
    let mut folders = candidates(project, &base);
    let mut out = Scan { total: folders.len(), ..Scan::default() };
    if folders.len() > MAX_FOLDERS {
        folders.truncate(MAX_FOLDERS);
        out.stopped = Some(format!("Only the first {MAX_FOLDERS} of {} folders were scanned; run it again on a sub-folder.", out.total));
    }
    for rel in &folders {
        if task.is_cancelled() {
            out.stopped = Some(format!("Cancelled after {} of {} folders.", out.scanned, out.total));
            break;
        }
        if started.elapsed() >= budget {
            out.stopped = Some(format!(
                "Stopped after {} s: {} of {} folders scanned. Run it again on a sub-folder for the rest.",
                budget.as_secs(),
                out.scanned,
                out.total
            ));
            break;
        }
        task.report(out.scanned as u32, Some(out.total as u32), Some(if rel.is_empty() { "(project root)" } else { rel }));
        out.scanned += 1;
        let Some((adapter, detection)) = detect_folder(project, rel) else { continue };
        let at = if rel.is_empty() { "(project root)" } else { rel.as_str() };
        if known.iter().any(|(k, p)| k == adapter.kind() && p == rel) || out.found.iter().any(|c| c["type"] == adapter.kind() && c["projectPath"] == rel.as_str()) {
            out.skipped.push(format!("{at} ({}, already exists)", adapter.kind()));
            continue;
        }
        let mut cfg = build(&root, rel, adapter, &detection.defaults);
        if adapter.kind() == "tomcat" {
            // `detect` leaves the artifact and the installation to the slow probe; a scan fills
            // them like the TS detect did (first artifact, first installation).
            let fs = adapters::java_shared::fs::Fs::new(project);
            if let Some(a) = adapters::tomcat::detect::find_tomcat_artifacts(&fs, &fs.abs(rel)).first() {
                cfg["typeOptions"]["artifactPath"] = json!(a.path);
                cfg["typeOptions"]["artifactKind"] = json!(a.kind);
            }
        }
        if adapter.kind() == "tomcat" && cfg["typeOptions"]["tomcatHome"].as_str().is_none_or(str::is_empty) {
            let env = crate::probe::env(project);
            if let Some(home) = adapters::tomcat::detect::detect_tomcat_installs(project, &env, crate::util::platform::current()).first() {
                cfg["typeOptions"]["tomcatHome"] = json!(home);
            }
        }
        let errors = crate::model::RunConfig::from_value(cfg.clone()).map(|c| adapter.validate(&c)).unwrap_or_default();
        out.incomplete.push(errors.first().map(|e| e.message.clone()));
        out.found.push(cfg);
    }
    out
}

/// Inserts the configurations of `found` whose index is in `picked` (and that run.json does not
/// have meanwhile); returns their names.
pub fn insert_picked(project: &Project, found: &[Value], picked: &[usize]) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    ConfigStore::mutate(project, |f| {
        let have: Vec<(String, String)> = f.configs().0.iter().map(|c| (c.kind().to_string(), norm(c.project_path()))).collect();
        for cfg in picked.iter().filter_map(|i| found.get(*i)) {
            let key = (cfg["type"].as_str().unwrap_or("").to_string(), norm(cfg["projectPath"].as_str().unwrap_or("")));
            if have.contains(&key) {
                continue;
            }
            names.push(cfg["name"].as_str().unwrap_or("").to_string());
            f.insert_new(cfg.clone());
        }
        Ok(())
    })?;
    Ok(names)
}

#[cfg(test)]
mod tests;
