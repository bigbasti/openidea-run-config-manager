//! `discoverMavenGoals.ts`: the lifecycle phases plus the goals of every plugin the pom lists,
//! learnt from `mvn help:describe -Dplugin=<group>:<artifact>`.
//!
//! The probes run one after the other (the TS code ran four in parallel), each behind a
//! `host::start` handle polled under the progress task (`crate::proc`). A plugin whose probe fails
//! or times out still shows up as a `<prefix>:` entry; a total budget keeps a pom with many
//! plugins on a cold Maven from running for minutes (the plugins left over get the same fallback).

use std::sync::LazyLock;

use openidea_plugin::host::{self, Task};
use openidea_plugin::{LogLevel, Project};
use regex::Regex;
use serde::Serialize;

use crate::adapters::java_shared::discover::{run_tool, DiscoverError};
use crate::adapters::java_shared::fs::Fs;
use crate::launch::LaunchSpec;
use crate::util::platform;
use crate::util::shell::Word;

/// A phase or a plugin goal the user can run unchanged (`MavenGoalEntry`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GoalEntry {
    pub value: String,
    pub description: String,
}

fn entry(value: &str, description: &str) -> GoalEntry {
    GoalEntry { value: value.into(), description: description.into() }
}

/// The standard lifecycle phases in execution order. Rarer ones (`pre-integration-test`, ...) are typed.
pub fn lifecycle_phases() -> Vec<GoalEntry> {
    vec![
        entry("clean", "Remove build artifacts (target/)."),
        entry("validate", "Validate project structure and required info."),
        entry("compile", "Compile source code."),
        entry("test", "Run tests."),
        entry("package", "Package compiled code (JAR/WAR)."),
        entry("verify", "Run integration tests + quality checks."),
        entry("install", "Install package in the local repository."),
        entry("site", "Generate project site."),
        entry("deploy", "Deploy package to a remote repository."),
    ]
}

/// Time limits of a discovery: one `help:describe`, and all of them together.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub per_plugin_ms: u64,
    pub total_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { per_plugin_ms: 45_000, total_ms: 240_000 }
    }
}

/// How `mvn` is started: the binary, where, and the JDK environment.
#[derive(Clone, Debug)]
pub struct Tool {
    pub program: Word,
    pub cwd: Word,
    pub env: Vec<(String, Word)>,
    pub path_prepend: Vec<Word>,
}

impl Tool {
    pub fn spec(&self, args: Vec<Word>) -> LaunchSpec {
        LaunchSpec { cwd: self.cwd.clone(), env: self.env.clone(), path_prepend: self.path_prepend.clone(), program: self.program.clone(), args, files: vec![], on_exit: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRef {
    pub group_id: String,
    pub artifact_id: String,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

static PLUGIN: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)<plugin>(.*?)</plugin>"));
static ARTIFACT_ID: LazyLock<Regex> = LazyLock::new(|| re(r"<artifactId>([^<]+)</artifactId>"));
static GROUP_ID: LazyLock<Regex> = LazyLock::new(|| re(r"<groupId>([^<]+)</groupId>"));

/// `extractPlugins`: the `<plugin>` entries, `groupId` defaulting to `org.apache.maven.plugins`,
/// deduplicated by `groupId:artifactId`.
pub fn extract_plugins(pom: &str) -> Vec<PluginRef> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for m in PLUGIN.captures_iter(pom) {
        let inner = &m[1];
        let Some(aid) = ARTIFACT_ID.captures(inner).map(|c| c[1].trim().to_string()).filter(|a| !a.is_empty()) else { continue };
        let gid = GROUP_ID.captures(inner).map_or_else(|| "org.apache.maven.plugins".to_string(), |c| c[1].trim().to_string());
        if seen.insert(format!("{gid}:{aid}")) {
            out.push(PluginRef { group_id: gid, artifact_id: aid });
        }
    }
    out
}

/// Maven's prefix derivation: `maven-<name>-plugin`, `<name>-maven-plugin` and `<name>-plugin` give `<name>`.
pub fn strip_plugin_suffix(artifact: &str) -> String {
    let a = artifact.strip_prefix("maven-").unwrap_or(artifact);
    let a = a.strip_suffix("-maven-plugin").or_else(|| a.strip_suffix("-plugin")).unwrap_or(a);
    a.to_string()
}

static LOG_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"^\[(INFO|WARNING|ERROR)\]"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| re(r"^([a-z][A-Za-z0-9_.-]*):([A-Za-z][A-Za-z0-9_.-]*)\s*$"));
static DESCRIPTION: LazyLock<Regex> = LazyLock::new(|| re(r"^\s+Description:\s*(.*)$"));
static INDENTED: LazyLock<Regex> = LazyLock::new(|| re(r"^\s+\S"));

fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `parseDescribeOutput`: goals are `<prefix>:<name>` at column 0 followed by an indented
/// `Description:` block. Tolerant: log lines are skipped, a blank line ends a description.
pub fn parse_describe_output(output: &str) -> Vec<GoalEntry> {
    let mut goals = Vec::new();
    let mut current: Option<(String, Vec<String>)> = None;
    let flush = |current: &mut Option<(String, Vec<String>)>, goals: &mut Vec<GoalEntry>| {
        if let Some((value, desc)) = current.take() {
            goals.push(GoalEntry { value, description: collapse_whitespace(&desc.join(" ")) });
        }
    };
    for raw in output.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if LOG_LINE.is_match(line) {
            continue;
        }
        if let Some(h) = HEADER.captures(line) {
            flush(&mut current, &mut goals);
            current = Some((format!("{}:{}", &h[1], &h[2]), Vec::new()));
            continue;
        }
        let Some((_, desc)) = current.as_mut() else { continue };
        if let Some(d) = DESCRIPTION.captures(line) {
            desc.push(d[1].to_string());
        } else if INDENTED.is_match(line) && !desc.is_empty() {
            desc.push(line.trim().to_string());
        } else if line.trim().is_empty() && !desc.is_empty() {
            flush(&mut current, &mut goals);
        }
    }
    flush(&mut current, &mut goals);
    goals
}

/// `localeCompare` as far as plugin goals need it: case-insensitive first, lower case before upper.
fn locale_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| b.cmp(a))
}

/// One `mvn -B help:describe -Dplugin=<coord>`. `None`: it failed (the caller falls back).
/// `-q` is deliberately absent: `help:describe` prints the goal list at INFO level.
fn describe_plugin(project: &Project, tool: &Tool, plugin: &PluginRef, task: &Task, cap_ms: u64) -> Result<Option<Vec<GoalEntry>>, DiscoverError> {
    let coord = format!("{}:{}", plugin.group_id, plugin.artifact_id);
    let spec = tool.spec(vec![Word::lit("-B"), Word::lit("help:describe"), Word::lit(&format!("-Dplugin={coord}"))]);
    match run_tool(project, &spec, "Maven help:describe", platform::current(), task, cap_ms) {
        Ok(out) if out.status == Some(0) => {
            let goals = parse_describe_output(&out.stdout);
            host::log(LogLevel::Debug, &format!("Maven goals: {coord} -> {} goal(s)", goals.len()));
            Ok(Some(goals))
        }
        Ok(out) => {
            host::log(LogLevel::Debug, &format!("Maven describe: {coord} exited {:?}. stderr tail: {}", out.status, crate::adapters::java_shared::discover::tail_of(&out.stderr, 300)));
            Ok(None)
        }
        Err(DiscoverError::Cancelled) => Err(DiscoverError::Cancelled),
        Err(e) => {
            host::log(LogLevel::Warn, &format!("Maven describe: {coord}: {e}"));
            Ok(None)
        }
    }
}

/// `discoverMavenGoals`: lifecycle phases, then the goals of the pom's plugins (sorted), with a
/// `<prefix>:` entry for each plugin whose probe gave none. `pom_dir` is where the pom is read and
/// `mvn` runs (`tool.cwd`).
pub fn discover_goals(project: &Project, pom_dir: &str, tool: &Tool, task: &Task, limits: Limits) -> Result<Vec<GoalEntry>, DiscoverError> {
    let mut entries = lifecycle_phases();
    let fs = Fs::new(project);
    let Some(pom) = fs.read_in(pom_dir, "pom.xml") else {
        host::log(LogLevel::Debug, &format!("Maven goals: no pom.xml at {pom_dir}"));
        return Ok(entries);
    };
    let plugins = extract_plugins(&pom);
    host::log(LogLevel::Info, &format!("Maven goals: pom lists {} plugin(s); probing…", plugins.len()));
    if plugins.is_empty() {
        return Ok(entries);
    }
    let started = crate::runs::state::now_ms();
    let mut all: Vec<GoalEntry> = Vec::new();
    let mut seen_prefixes = std::collections::HashSet::new();
    for (i, plugin) in plugins.iter().enumerate() {
        task.report(i as u32, Some(plugins.len() as u32), Some(&format!("{} ({}/{})", plugin.artifact_id, i + 1, plugins.len())));
        if task.is_cancelled() {
            return Err(DiscoverError::Cancelled);
        }
        let spent = crate::runs::state::now_ms().saturating_sub(started);
        let goals = if spent >= limits.total_ms {
            host::log(LogLevel::Warn, &format!("Maven goals: time budget spent, not probing {}", plugin.artifact_id));
            None
        } else {
            describe_plugin(project, tool, plugin, task, limits.per_plugin_ms.min(limits.total_ms - spent))?
        };
        match goals.filter(|g| !g.is_empty()) {
            None => {
                // Fallback: at least surface the prefix as a completion hint.
                let prefix = strip_plugin_suffix(&plugin.artifact_id);
                if seen_prefixes.insert(prefix.clone()) {
                    all.push(GoalEntry {
                        value: format!("{prefix}:"),
                        description: format!("Plugin \"{}:{}\" — probe failed; type the goal after the colon", plugin.group_id, plugin.artifact_id),
                    });
                }
            }
            Some(goals) => {
                for g in goals {
                    seen_prefixes.insert(g.value.split(':').next().unwrap_or("").to_string());
                    all.push(g);
                }
            }
        }
    }
    host::log(LogLevel::Info, &format!("Maven goals: enumerated {} plugin goal(s) across {} plugin(s)", all.len(), plugins.len()));
    all.sort_by(|a, b| locale_order(&a.value, &b.value));
    entries.extend(all);
    Ok(entries)
}
