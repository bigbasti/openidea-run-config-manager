//! The tree model posted to the tool window page: the rows of the VS Code "Run Configurations" view
//! (port of `src/ui/RunConfigTreeProvider.ts` and `computeBrand` of `src/ui/iconForConfig.ts`).

use std::collections::{BTreeMap, HashSet};

use openidea_plugin::{host, LogLevel, Project};
use regex::Regex;
use serde_json::{json, Map, Value};

use super::VIEW;
use crate::caps;
use crate::model::{type_label, RunConfig, RunFile};
use crate::runs::{RunPhase, RunRecord, RunState};
use crate::store::{ConfigStore, Loaded};
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};

/// Deepest level of dependency rows (the VS Code UI-only safety net).
const MAX_DEP_DEPTH: usize = 10;

// ---- expansion state (port of CollapseStateStore.ts) ----

fn expanded_key(root: &str) -> String {
    format!("expanded/{}", fnv1a64_hex(root))
}

/// The user's expand/collapse choices: node key → `"expanded"` | `"collapsed"`.
fn load_expansion(root: &str) -> BTreeMap<String, String> {
    host::storage::get(&expanded_key(root))
        .ok()
        .flatten()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_expansion(root: &str, state: &BTreeMap<String, String>) {
    let key = expanded_key(root);
    let _ = if state.is_empty() {
        host::storage::delete(&key)
    } else {
        host::storage::set(&key, &serde_json::to_string(state).unwrap_or_default())
    };
}

fn show_native_key(root: &str) -> String {
    format!("show-native/{}", fnv1a64_hex(root))
}

/// Whether the tree lists OpenIDEA's own run configurations (the toolbar's eye button; default on).
pub(crate) fn show_native(root: &str) -> bool {
    host::storage::get(&show_native_key(root)).ok().flatten().as_deref() != Some("false")
}

/// Flips [`show_native`].
pub(crate) fn toggle_native(root: &str) {
    let key = show_native_key(root);
    let _ = if show_native(root) { host::storage::set(&key, "false") } else { host::storage::delete(&key) };
}

/// Records one expand/collapse choice.
pub(crate) fn set_expanded(root: &str, key: &str, expanded: bool) {
    let mut state = load_expansion(root);
    let value = if expanded { "expanded" } else { "collapsed" };
    if state.get(key).map(String::as_str) != Some(value) {
        state.insert(key.to_string(), value.to_string());
        save_expansion(root, &state);
    }
}

// ---- brands ----

/// Brand of a type (also `iconForGroupType` of the tree provider).
fn brand_of_type(kind: &str) -> &'static str {
    match kind {
        "spring-boot" => "spring-boot",
        "tomcat" => "tomcat",
        "quarkus" => "quarkus",
        "java" => "java",
        "python" => "python",
        "maven-goal" => "maven",
        "gradle-task" => "gradle",
        "custom-command" => "bash",
        "docker" => "docker",
        "http-request" => "http-request",
        "go" => "go",
        _ => "npm",
    }
}


fn matches(re: &str, line: &str) -> bool {
    Regex::new(re).is_ok_and(|r| r.is_match(line))
}

/// `detectNpmSubtype`: config-file tell-tales, then the chosen script, then dependencies.
fn npm_subtype(project: &Project, project_path: &str, script: &str) -> Option<&'static str> {
    let base = project_path.replace('\\', "/").trim_end_matches('/').to_string();
    let at = |file: &str| if base.is_empty() { file.to_string() } else { format!("{base}/{file}") };
    let has = |file: &str| project.exists(&at(file)).unwrap_or(false);
    if has("angular.json") {
        return Some("angular");
    }
    // Next.js often coexists with a vite.config in monorepos, so it is checked first.
    if has("next.config.js") || has("next.config.mjs") || has("next.config.ts") {
        return Some("nextjs");
    }
    if has("svelte.config.js") || has("svelte.config.ts") {
        return Some("svelte");
    }
    if has("vite.config.js") || has("vite.config.ts") || has("vite.config.mjs") {
        return Some("vite");
    }
    if has("vue.config.js") {
        return Some("vue");
    }
    let pkg: Value = serde_json::from_str(&project.read_file(&at("package.json")).ok()?).ok()?;
    let scripts = pkg.get("scripts").filter(|s| s.is_object());
    let line = scripts.and_then(|s| s.get(script)).and_then(Value::as_str).unwrap_or("");
    for (re, brand) in [
        (r"\bng\b", "angular"),
        (r"\bnext\b", "nextjs"),
        (r"\bvite\b", "vite"),
        (r"\bvue-cli-service\b", "vue"),
        (r"\bsvelte-kit\b|\bsveltekit\b", "svelte"),
        (r"\breact-scripts\b", "react"),
    ] {
        if matches(re, line) {
            return Some(brand);
        }
    }
    let has_dep = |name: &str| ["dependencies", "devDependencies"].iter().any(|k| pkg.get(*k).and_then(|d| d.get(name)).is_some());
    for (dep, brand) in [("@angular/core", "angular"), ("next", "nextjs"), ("vue", "vue"), ("svelte", "svelte"), ("react", "react")] {
        if has_dep(dep) {
            return Some(brand);
        }
    }
    if scripts.is_some() && (matches(r"^\s*node\b", line) || matches(r"\bts-node(-dev)?\b", line) || matches(r"\bnodemon\b", line)) {
        return Some("node");
    }
    None
}

/// The brand icon of a configuration (`icons/<brand>.svg` of the page).
pub fn brand(project: &Project, cfg: &RunConfig) -> String {
    if cfg.kind() == "npm" {
        return npm_subtype(project, cfg.project_path(), cfg.opt_str("scriptName")).unwrap_or("npm").to_string();
    }
    brand_of_type(cfg.kind()).to_string()
}

// ---- run state of a row ----

/// The row description of a phase, in the words of the VS Code tree.
fn phase_description(phase: RunPhase) -> Option<&'static str> {
    match phase {
        RunPhase::Queued => Some("Queued"),
        RunPhase::Preparing => Some("Preparing…"),
        RunPhase::Starting => Some("Starting…"),
        RunPhase::Running => None,
        RunPhase::Rebuilding => Some("Rebuilding…"),
        RunPhase::Failed => Some("Failed"),
        RunPhase::Skipped => Some("Skipped"),
        RunPhase::Stopping => Some("Stopping…"),
        RunPhase::Detached => Some("May be detached \u{2014} if Stop doesn't work, use the Run tool window"),
    }
}

/// The run's process is (or is about to be) alive: the row gets the RUNNING actions.
pub(crate) fn is_active(rec: &RunRecord) -> bool {
    rec.is_active()
}

/// The row's description: the phase's, except that a failed HTTP request shows its status class
/// (`4xx`; any other failure is `Failed`, as the VS Code tree's response flash).
fn row_description(rec: &RunRecord) -> Option<String> {
    if rec.phase == RunPhase::Running && rec.is_reattached() {
        return Some("Reattached".to_string());
    }
    if rec.phase == RunPhase::Failed && rec.kind == "http-request" && rec.http_status.is_some_and(|s| (400..500).contains(&s)) {
        return Some("4xx".to_string());
    }
    phase_description(rec.phase).map(str::to_string)
}

fn phase_name(phase: RunPhase) -> Value {
    serde_json::to_value(phase).unwrap_or(Value::Null)
}

fn state_line(rec: &RunRecord) -> String {
    if rec.phase == RunPhase::Running && rec.is_reattached() {
        return "Reattached to a process that was running before the plugin was reloaded. Live output isn't linked to the plugin; Stop will end the process.".into();
    }
    match rec.phase {
        RunPhase::Preparing => "Preparing (writing the launch script)…".into(),
        RunPhase::Starting => "Starting…".into(),
        RunPhase::Running => "Running.".into(),
        RunPhase::Rebuilding => "Rebuilding — the dev server detected a file change.".into(),
        RunPhase::Failed if rec.http_status.is_some_and(|s| s >= 400) => {
            format!("The server answered HTTP {}.", rec.http_status.unwrap_or_default())
        }
        RunPhase::Failed => match rec.exit_status {
            Some(code) => format!("Exited with code {code}."),
            None => "Startup failed — see the Run tool window for details.".into(),
        },
        RunPhase::Queued => "Queued.".into(),
        RunPhase::Skipped => "Skipped.".into(),
        RunPhase::Stopping => "Stopping…".into(),
        RunPhase::Detached => "May be detached \u{2014} the plugin was restarted since this run started. Stop is tried first; if the IDE no longer links the run to the plugin (it was reloaded), use the Stop button in the Run tool window, then Forget it here.".into(),
    }
}

// ---- model ----

/// One row of the page (`Node` of `web-src/src/tree/types.ts`).
struct Row<'a> {
    key: &'a str,
    kind: &'a str,
    label: &'a str,
    description: Option<String>,
    tooltip: Option<String>,
    icon: &'a str,
    state: Option<RunPhase>,
    /// Running, re-attached by pid after a reload (the VS Code tree's "Reattached" plug).
    reattached: bool,
    /// A live run started with Debug (the VS Code tree's green debug glyph and "Debug").
    debugging: bool,
    parent: Option<&'a str>,
    children: bool,
    expanded_default: bool,
    actions: &'a [&'a str],
    build_actions: Vec<crate::build_actions::BuildAction>,
}

struct Builder<'a> {
    project: &'a Project,
    configs: &'a [RunConfig],
    runs: &'a RunState,
    expansion: &'a BTreeMap<String, String>,
    nodes: Vec<Value>,
    any_running: bool,
}

const IDLE: &[&str] = &["run", "edit", "clone", "delete"];
/// [`IDLE`] of a configuration with a debugger (VS Code `configIdle` vs `configIdleNoDebug`).
const IDLE_DEBUG: &[&str] = &["run", "debug", "edit", "clone", "delete"];
const ACTIVE: &[&str] = &["restart", "stop", "edit", "clone", "delete"];
const DETACHED: &[&str] = &["restart", "stop", "forget", "edit", "clone", "delete"];
/// A row waiting in a dependency chain: Stop drops it (on the chain's root: cancels the chain).
const QUEUED: &[&str] = &["stop", "edit", "clone", "delete"];

impl Builder<'_> {
    fn push(&mut self, row: Row) {
        let mut m = Map::new();
        m.insert("key".into(), json!(row.key));
        m.insert("kind".into(), json!(row.kind));
        m.insert("label".into(), json!(row.label));
        if let Some(d) = row.description {
            m.insert("description".into(), json!(d));
        }
        if let Some(t) = row.tooltip {
            m.insert("tooltip".into(), json!(t));
        }
        m.insert("icon".into(), json!(row.icon));
        if let Some(p) = row.state {
            m.insert("state".into(), phase_name(p));
        }
        if row.reattached {
            m.insert("reattached".into(), json!(true));
        }
        if row.debugging {
            m.insert("debugging".into(), json!(true));
        }
        if let Some(p) = row.parent {
            m.insert("parent".into(), json!(p));
        }
        m.insert("children".into(), json!(row.children));
        if row.children {
            let expanded = match self.expansion.get(row.key).map(String::as_str) {
                Some("expanded") => true,
                Some("collapsed") => false,
                _ => row.expanded_default,
            };
            m.insert("expanded".into(), json!(expanded));
        }
        m.insert("actions".into(), json!(row.actions));
        m.insert("buildActions".into(), json!(row.build_actions.iter().map(|b| json!({"id": b.id, "label": b.label})).collect::<Vec<_>>()));
        self.nodes.push(Value::Object(m));
    }

    fn config(&mut self, cfg: &RunConfig, parent: Option<&str>) {
        let key = format!("cfg:{}", cfg.id());
        let rec = self.runs.get(cfg.id());
        let active = rec.is_some_and(is_active);
        // Stop All also tries detached runs and cancels chains that are still starting.
        let queued = rec.is_some_and(|r| r.phase == RunPhase::Queued);
        self.any_running |= active || queued || rec.is_some_and(RunRecord::is_detached);
        let mut tip = format!("{} ({})", cfg.name(), cfg.kind());
        if !cfg.project_path().is_empty() {
            tip.push_str(&format!("\nPath: {}", cfg.project_path()));
        }
        if cfg.kind() == "http-request" && !cfg.opt_str("assertScript").trim().is_empty() {
            tip.push_str(&format!("\n\n{}", crate::adapters::http_request::ASSERT_NOTICE));
        }
        if let Some(r) = rec {
            tip.push_str(&format!("\n\n{}", state_line(r)));
            if r.debug && active {
                tip.push_str(" Started with Debug.");
            }
        }
        let debuggable = debuggable(cfg);
        let debugging = active && rec.is_some_and(|r| r.debug);
        let icon = brand(self.project, cfg);
        // Run with Monitoring: the live heap / CPU of the last tick follows the row's description.
        let root = self.project.root().unwrap_or_default();
        let monitored = active && rec.is_some_and(|r| r.monitor_port.is_some());
        let net_monitored = active && rec.is_some_and(|r| r.net_port.is_some());
        let mut description =
            if debugging && rec.is_some_and(|r| r.phase == RunPhase::Running) { Some("Debug".to_string()) } else { rec.and_then(row_description) };
        let sum = if monitored {
            crate::monitor::summary(&root, cfg.id())
        } else if net_monitored {
            // Run with Network Monitor: `⇅ N req, M err`.
            crate::netmon::summary(&root, cfg.id())
        } else {
            None
        };
        if let Some(sum) = sum {
            description = Some(match description {
                Some(d) => format!("{d}  {sum}"),
                None => sum,
            });
        }
        self.push(Row {
            key: &key,
            kind: "config",
            label: cfg.name(),
            description,
            tooltip: Some(tip),
            icon: &icon,
            state: rec.map(|r| r.phase),
            reattached: rec.is_some_and(|r| r.phase == RunPhase::Running && r.is_reattached()),
            debugging,
            parent,
            children: !cfg.depends_on().is_empty(),
            expanded_default: false,
            actions: if active {
                ACTIVE
            } else if rec.is_some_and(RunRecord::is_detached) {
                DETACHED
            } else if queued {
                QUEUED
            } else if debuggable {
                IDLE_DEBUG
            } else {
                IDLE
            },
            build_actions: crate::build_actions::actions_for(cfg, self.project),
        });
        // The context menu's Run / Debug with Monitoring and Open Monitor View (never inline buttons).
        if let Some(Value::Object(m)) = self.nodes.last_mut() {
            if !active && !queued && monitorable(cfg) {
                m.insert("monitorable".into(), json!(true));
            }
            if monitored {
                m.insert("monitored".into(), json!(true));
            }
            if !active && !queued && net_monitorable(cfg) {
                m.insert("netMonitorable".into(), json!(true));
            }
            if net_monitored {
                m.insert("netMonitored".into(), json!(true));
            }
        }
        let mut seen = HashSet::from([cfg.id().to_string()]);
        self.deps(cfg, &key, &format!("dep:{}:", cfg.id()), 1, &mut seen);
    }

    /// One row per `dependsOn` entry; `rcm:` rows recurse into their own dependencies.
    fn deps(&mut self, cfg: &RunConfig, parent: &str, prefix: &str, depth: usize, seen: &mut HashSet<String>) {
        if depth > MAX_DEP_DEPTH {
            return;
        }
        for (i, dep) in cfg.depends_on().iter().enumerate() {
            let key = format!("{prefix}{i}");
            let base = Row {
                key: &key,
                kind: "dep",
                label: &dep.reference,
                description: None,
                tooltip: None,
                icon: "warning",
                state: None,
                reattached: false,
                debugging: false,
                parent: Some(parent),
                children: false,
                expanded_default: false,
                actions: &[],
                build_actions: vec![],
            };
            let Some(id) = dep.reference.strip_prefix("rcm:") else {
                self.push(Row {
                    description: Some("Not supported in OpenIDEA".into()),
                    tooltip: Some(format!("{}\n\nVS Code launch/task dependencies are not supported in OpenIDEA.", dep.reference)),
                    ..base
                });
                continue;
            };
            let Some(target) = self.configs.iter().find(|c| c.id() == id) else {
                self.push(Row {
                    description: Some("missing dependency".into()),
                    tooltip: Some(format!(
                        "Missing dependency\n\nRef: {}\n\nThe referenced configuration could not be found — it may have been renamed or removed. Edit the parent config to fix.",
                        dep.reference
                    )),
                    ..base
                });
                continue;
            };
            let rec = self.runs.get(id);
            let active = rec.is_some_and(is_active);
            let delay = if dep.delay_seconds > 0 { format!(" · +{}s", dep.delay_seconds) } else { String::new() };
            let status = if active {
                " · running"
            } else if rec.is_some_and(RunRecord::is_detached) {
                " · detached"
            } else {
                ""
            };
            let mut tip = format!("Run configuration: {}", target.name());
            if dep.delay_seconds > 0 {
                tip.push_str(&format!("\n\nDelay after start: {}s", dep.delay_seconds));
            }
            let recurse = !target.depends_on().is_empty() && seen.insert(id.to_string());
            let icon = brand(self.project, target);
            self.push(Row {
                label: target.name(),
                description: Some(format!("{}{delay}{status}", target.kind())),
                tooltip: Some(tip),
                icon: &icon,
                state: rec.map(|r| r.phase),
                reattached: rec.is_some_and(|r| r.phase == RunPhase::Running && r.is_reattached()),
                debugging: active && rec.is_some_and(|r| r.debug),
                children: recurse,
                actions: if active || rec.is_some_and(RunRecord::is_detached) {
                    &["stop"]
                } else if debuggable(target) {
                    &["run", "debug"]
                } else {
                    &["run"]
                },
                ..base
            });
            if recurse {
                self.deps(target, &key, &format!("{key}."), depth + 1, seen);
                seen.remove(id);
            }
        }
    }

    fn group(&mut self, all: &[String], path: &str, parent: Option<&str>) {
        let key = format!("grp:{path}");
        let in_subtree = |g: &str| g == path || g.starts_with(&format!("{path}/"));
        let count = self.configs.iter().filter(|c| c.group().map(str::trim).is_some_and(in_subtree)).count();
        // Nested rows show only the last segment ("API", not "Backend/API").
        let name = if parent.is_some() { path.rsplit('/').next().unwrap_or(path) } else { path };
        let tip = format!(
            "Folder: {path}\n\n{count} configuration{} (incl. sub-folders).\n\nRight-click to run all (sequential / parallel), rename, or delete the folder. Click + to add a sub-folder or another configuration here. Deleting a folder keeps the configs — they just go back to the top level.",
            if count == 1 { "" } else { "s" }
        );
        let subs = child_folders(all, path);
        let members: Vec<&RunConfig> = self.configs.iter().filter(|c| c.group().map(str::trim) == Some(path)).collect();
        self.push(Row {
            key: &key,
            kind: "group",
            label: name,
            description: Some(format!("({count})")),
            tooltip: Some(tip),
            icon: "folder",
            state: None,
            reattached: false,
            debugging: false,
            parent,
            children: !subs.is_empty() || !members.is_empty(),
            expanded_default: true,
            actions: &["add-item", "run-group-sequential"],
            build_actions: vec![],
        });
        for sub in subs {
            self.group(all, &sub, Some(&key));
        }
        for cfg in members {
            self.config(cfg, Some(&key));
        }
    }
}

/// The configuration can run with monitoring (a JVM type).
fn monitorable(cfg: &RunConfig) -> bool {
    crate::adapters::adapter(cfg.kind()).is_some_and(|a| a.monitorable(cfg))
}

/// The configuration can run with the network monitor (Spring Boot).
fn net_monitorable(cfg: &RunConfig) -> bool {
    crate::adapters::adapter(cfg.kind()).is_some_and(|a| a.net_monitorable(cfg))
}

/// The configuration has a debugger (the Debug button and menu entries).
fn debuggable(cfg: &RunConfig) -> bool {
    crate::adapters::adapter(cfg.kind()).and_then(|a| a.debugger(cfg)).is_some()
}

/// Direct sub-folders of `parent` (top level for `""`), in `groups()` order.
pub(crate) fn child_folders(groups: &[String], parent: &str) -> Vec<String> {
    let depth = if parent.is_empty() { 0 } else { parent.split('/').count() };
    let prefix = if parent.is_empty() { String::new() } else { format!("{parent}/") };
    groups.iter().filter(|g| g.starts_with(&prefix) && g.split('/').count() == depth + 1).cloned().collect()
}

/// The row label of an invalid entry.
pub(crate) fn invalid_label(entry: &Value, index: usize) -> String {
    let text = |k: &str| entry.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    text("name").or_else(|| text("id")).unwrap_or_else(|| format!("configurations[{index}]"))
}

fn first_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Root order of the VS Code tree: type buckets and loose configs, invalid entries, then folders.
fn rows(project: &Project, file: &RunFile, runs: &RunState, expansion: &BTreeMap<String, String>) -> (Vec<Value>, bool) {
    let (configs, invalid) = file.configs();
    let mut b = Builder { project, configs: &configs, runs, expansion, nodes: Vec::new(), any_running: false };
    // Ungrouped configurations, bucketed by type in order of first appearance.
    let mut by_type: Vec<(&str, Vec<&RunConfig>)> = Vec::new();
    for cfg in configs.iter().filter(|c| c.group().map(str::trim).is_none_or(str::is_empty)) {
        match by_type.iter_mut().find(|(k, _)| *k == cfg.kind()) {
            Some((_, bucket)) => bucket.push(cfg),
            None => by_type.push((cfg.kind(), vec![cfg])),
        }
    }
    for (kind, bucket) in by_type {
        if let [only] = bucket[..] {
            b.config(only, None);
            continue;
        }
        let key = format!("type:{kind}");
        b.push(Row {
            key: &key,
            kind: "type",
            label: type_label(kind),
            description: Some(format!("({})", bucket.len())),
            tooltip: None,
            icon: brand_of_type(kind),
            state: None,
            reattached: false,
            debugging: false,
            parent: None,
            children: true,
            expanded_default: true,
            actions: &[],
            build_actions: vec![],
        });
        for cfg in bucket {
            b.config(cfg, Some(&key));
        }
    }
    for inv in &invalid {
        let raw = file.raw_entry(inv.index).cloned().unwrap_or(Value::Null);
        let short = if inv.reason.chars().count() > 80 { format!("{}…", first_chars(&inv.reason, 77)) } else { inv.reason.clone() };
        let raw_text = serde_json::to_string_pretty(&raw).unwrap_or_default();
        let key = format!("bad:{}", inv.index);
        let label = invalid_label(&raw, inv.index);
        b.push(Row {
            key: &key,
            kind: "invalid",
            label: &label,
            description: Some(format!("(invalid — {short})")),
            tooltip: Some(format!("{}\n\n{}", inv.reason, first_chars(&raw_text, 400))),
            icon: "warning",
            state: None,
            reattached: false,
            debugging: false,
            parent: None,
            children: false,
            expanded_default: false,
            actions: &["fix", "open", "edit", "delete"],
            build_actions: vec![],
        });
    }
    let groups = file.groups();
    for path in child_folders(&groups, "") {
        b.group(&groups, &path, None);
    }
    (b.nodes, b.any_running)
}

/// Key of the "OpenIDEA Run Configs" group row; its configurations are `oi:<id>`.
pub(crate) const NATIVE_GROUP_KEY: &str = "oi-group";
pub(crate) const NATIVE_PREFIX: &str = "oi:";

/// The IDE's own saved configurations, last, under one "OpenIDEA Run Configs" group (only when
/// there are any). Their run state is unknown to the plugin, so Run, Debug and Stop are always offered.
fn native_rows(project: &Project, configs: Vec<crate::native::NativeConfig>, expansion: &BTreeMap<String, String>, nodes: &mut Vec<Value>) {
    if configs.is_empty() {
        return;
    }
    let mut b = Builder { project, configs: &[], runs: &RunState::empty(""), expansion, nodes: std::mem::take(nodes), any_running: false };
    b.push(Row {
        key: NATIVE_GROUP_KEY,
        kind: "native-group",
        label: "OpenIDEA Run Configs",
        description: Some(format!("({})", configs.len())),
        tooltip: Some(
            "Run configurations saved in OpenIDEA (.openidea/run.toml and run.local.toml).\n\nRun, Debug and Restart start them in OpenIDEA's Run tool window; Stop uses OpenIDEA's Stop. Their run state shows in the Run tool window.".into(),
        ),
        icon: "folder",
        state: None,
        reattached: false,
        debugging: false,
        parent: None,
        children: true,
        expanded_default: true,
        actions: &["edit-native"],
        build_actions: vec![],
    });
    for cfg in &configs {
        let key = format!("{NATIVE_PREFIX}{}", cfg.id);
        let mut tip = format!("{} ({})", cfg.name, cfg.kind);
        if !cfg.command.is_empty() {
            tip.push_str(&format!("\nCommand: {}", cfg.command));
        }
        if let Some(folder) = &cfg.folder {
            tip.push_str(&format!("\nFolder: {folder}"));
        }
        tip.push_str(if cfg.local { "\nStored in .openidea/run.local.toml" } else { "\nStored in .openidea/run.toml" });
        let description = match &cfg.folder {
            Some(folder) => format!("{} · {folder}", cfg.kind),
            None => cfg.kind.clone(),
        };
        b.push(Row {
            key: &key,
            kind: "native",
            label: &cfg.name,
            description: Some(description),
            tooltip: Some(tip),
            icon: crate::native::brand(&cfg.kind),
            state: None,
            reattached: false,
            debugging: false,
            parent: Some(NATIVE_GROUP_KEY),
            children: false,
            expanded_default: false,
            actions: if crate::native::debuggable(cfg) { &["run", "debug", "stop"] } else { &["run", "stop"] },
            build_actions: vec![],
        });
    }
    *nodes = b.nodes;
}

fn platform_name(p: Platform) -> &'static str {
    match p {
        Platform::Mac => "mac",
        Platform::Linux => "linux",
        Platform::Windows => "windows",
    }
}

/// The whole tool window content for `project`.
pub fn tree_model(project: &Project) -> Value {
    let root = project.root().unwrap_or_default();
    let platform = platform::current();
    let (status, file) = match ConfigStore::load(project) {
        Loaded::Missing => (json!({"kind": "missing"}), None),
        Loaded::Ok(f) if !caps::granted(platform.shell_capability()) => (json!({"kind": "no-shell"}), Some(f)),
        Loaded::Ok(f) => (json!({"kind": "ok"}), Some(f)),
        Loaded::Broken { error, last_good } => (json!({"kind": "broken", "error": error}), last_good),
    };
    let mut expansion = load_expansion(&root);
    let (mut nodes, any_running) = match &file {
        Some(f) => rows(project, f, &RunState::load(&root), &expansion),
        None => (Vec::new(), false),
    };
    let own = nodes.len();
    let natives = crate::native::load(project);
    let native_count = natives.len();
    let show = show_native(&root);
    if show {
        native_rows(project, natives, &expansion, &mut nodes);
    }
    // Forget choices for rows that no longer exist (CollapseStateStore.prune).
    if file.is_some() || nodes.len() > own {
        let live: HashSet<&str> = nodes.iter().filter_map(|n| n["key"].as_str()).collect();
        let before = expansion.len();
        expansion.retain(|k, _| live.contains(k.as_str()));
        if expansion.len() != before {
            save_expansion(&root, &expansion);
        }
    }
    json!({
        "root": root,
        "status": status,
        "platform": platform_name(platform),
        "anyRunning": any_running,
        "nativeCount": native_count,
        "showNative": show,
        "nodes": nodes,
    })
}

/// Posts the tree to the tool window, then forgets failures of runs that exited (shown once).
pub fn push_tree(project: &Project) {
    post_tree(project, false);
}

/// `ready`: the answer to the page's `ready`, which tells the page its project (event-driven trees
/// reach every window; a page keeps only those of its own root).
pub(crate) fn post_tree(project: &Project, ready: bool) {
    let mut msg = json!({"cmd": "tree", "model": tree_model(project)});
    if ready {
        msg["ready"] = json!(true);
    }
    let msg = msg.to_string();
    if let Err(e) = host::post_view_message(VIEW, &msg) {
        host::log(LogLevel::Debug, &format!("tree not posted: {e}"));
        return;
    }
    if let Ok(root) = project.root() {
        let mut st = RunState::load(&root);
        if st.drop_failed() {
            st.save();
        }
        POSTED.with(|m| m.borrow_mut().insert(root, signature(&st)));
    }
}

/// What of a project's run state the tree shows (the output tail is not part of it).
type Signature = Vec<(String, RunPhase, Option<i32>, bool)>;

fn signature(st: &RunState) -> Signature {
    st.records.iter().map(|r| (r.config_id.clone(), r.phase, r.exit_status, r.is_reattached())).collect()
}

thread_local! {
    /// The run-state signature of each root as of its last posted tree (this instance).
    static POSTED: std::cell::RefCell<std::collections::HashMap<String, Signature>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The run state of `root` differs from what its last posted tree showed (or no tree was posted
/// by this instance yet).
pub fn tree_outdated(root: &str) -> bool {
    let now = signature(&RunState::load(root));
    POSTED.with(|m| m.borrow().get(root) != Some(&now))
}
