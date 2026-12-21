//! OpenIDEA's own saved run configurations (`.openidea/run.toml`, then the workspace-local
//! `.openidea/run.local.toml`), shown in the tool window's "OpenIDEA Run Configs" group.
//!
//! The plugin API only starts and stops a plugin's *own* configurations, and reports run events
//! only for those. These are started through the IDE's actions instead (`ide.commands`):
//! `run.runConfig <id>` (on a running configuration the IDE asks to stop and rerun it, which is the
//! Restart) and `run.debugConfig <id>`. No IDE action stops a run by configuration, so Stop runs
//! the IDE's `run.stop` (it stops the only run, or lists the running ones). Their run state is not
//! known to the plugin.

use openidea_plugin::{host, Error, NotificationAction, NotificationLevel, Project};
use serde::Deserialize;

/// The files the IDE reads its configurations from, in its order.
pub const FILES: [&str; 2] = [".openidea/run.toml", ".openidea/run.local.toml"];

/// The capability the IDE actions need.
pub const CAPABILITY: &str = "ide.commands";

/// One configuration as the tree shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeConfig {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub command: String,
    pub folder: Option<String>,
    pub debug_adapter: Option<String>,
    /// From `run.local.toml` ("Store as project file" off).
    pub local: bool,
}

#[derive(Deserialize, Default)]
struct FileDoc {
    #[serde(default)]
    configurations: Vec<FileConfig>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct FileConfig {
    id: Option<String>,
    name: Option<String>,
    kind: Option<String>,
    #[serde(default)]
    command: String,
    folder: Option<String>,
    #[serde(alias = "debugAdapter", alias = "debug_adapter")]
    debug_adapter: Option<String>,
}

/// The IDE's `slug`: lower-case alphanumerics, runs of anything else become one `-`.
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.trim().is_empty())
}

/// Parses one file the way the IDE's `convert` names and ids its entries. A file that does not
/// parse gives nothing (the IDE reports it in its own Run widget).
pub fn parse(text: &str, local: bool) -> Vec<NativeConfig> {
    let Ok(doc) = toml::from_str::<FileDoc>(text) else { return Vec::new() };
    doc.configurations
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let name = c.name.filter(|n| !n.is_empty()).unwrap_or_else(|| {
                if c.command.is_empty() { format!("Configuration {}", i + 1) } else { c.command.clone() }
            });
            let id = c.id.filter(|id| !id.is_empty()).unwrap_or_else(|| format!("user:{}", slug(&name)));
            NativeConfig {
                id,
                name,
                kind: c.kind.filter(|k| !k.is_empty()).unwrap_or_else(|| "shell".to_owned()),
                command: c.command,
                folder: non_empty(c.folder),
                debug_adapter: non_empty(c.debug_adapter),
                local,
            }
        })
        .collect()
}

/// The project's configurations: `run.toml` entries, then `run.local.toml` ones (first id wins).
pub fn load(project: &Project) -> Vec<NativeConfig> {
    let mut out: Vec<NativeConfig> = Vec::new();
    for (i, file) in FILES.iter().enumerate() {
        let Ok(text) = project.read_file(file) else { continue };
        for c in parse(&text, i == 1) {
            if !out.iter().any(|o| o.id == c.id) {
                out.push(c);
            }
        }
    }
    out
}

/// The brand icon of a kind (`icons/<brand>.svg` of the page).
pub fn brand(kind: &str) -> &'static str {
    match kind {
        "npm" | "yarn" | "pnpm" | "bun" | "deno" => "npm",
        "node" | "nodejs" => "node",
        "vite" => "vite",
        "gradle" => "gradle",
        "maven" => "maven",
        "spring-boot" | "spring" => "spring-boot",
        "tomcat" => "tomcat",
        "quarkus" => "quarkus",
        "java" | "application" | "jar" | "junit" | "testng" | "kotlin" => "java",
        "python" | "pytest" | "unittest" | "django" | "flask" | "fastapi" | "uvicorn" => "python",
        "go" | "go-test" => "go",
        "docker" | "docker-compose" | "compose" | "dockerfile" => "docker",
        "http" | "http-request" => "http-request",
        _ => "bash",
    }
}

/// Debug is offered unless the kind has no debugger of its own and none is set.
pub fn debuggable(cfg: &NativeConfig) -> bool {
    cfg.debug_adapter.is_some()
        || !matches!(cfg.kind.as_str(), "shell" | "compound" | "docker" | "docker-compose" | "compose" | "dockerfile" | "http" | "http-request")
}

/// What a tree action does with a configuration.
pub fn act(project: &Project, action: &str, id: &str) -> Result<(), String> {
    if action == "edit" {
        return host::open_edit_configurations(Some(id)).map_err(|e| e.to_string());
    }
    let (command, arg) = match action {
        // Run on a running configuration: the IDE asks to stop it first (or starts another
        // instance when the configuration allows parallel runs).
        "run" | "restart" => ("run.runConfig", Some(id)),
        "debug" => ("run.debugConfig", Some(id)),
        "stop" => ("run.stop", None),
        _ => return Ok(()),
    };
    if !crate::caps::granted(CAPABILITY) {
        let open = NotificationAction::new("Open Permissions", "permissions");
        let body = "Running OpenIDEA's own run configurations from this window needs the ide.commands permission (run IDE commands).";
        if project.notify(NotificationLevel::Info, "Run Configurations", body, &[open.clone()]).is_err() {
            let _ = host::notify_with_actions(NotificationLevel::Info, "Run Configurations", body, &[open]);
        }
        return Ok(());
    }
    match host::execute_command(command, arg) {
        // The IDE keeps running the action after the plugin's wait ends (a before-launch build, a
        // "stop and rerun?" question).
        Ok(_) | Err(Error::Cancelled) => Ok(()),
        Err(e) => Err(format!("{}: {e}", label(action))),
    }
}

fn label(action: &str) -> &'static str {
    match action {
        "debug" => "Debug",
        "stop" => "Stop",
        "restart" => "Restart",
        _ => "Run",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ids_names_and_kinds_like_the_ide() {
        let text = r#"
[[configurations]]
id = "user:server"
name = "Server"
kind = "npm"
command = "npm"
folder = "Backend"

[[configurations]]
name = "Build All"
command = "cargo"

[[configurations]]
command = "make"
debug-adapter = "codelldb"

[[configurations]]
"#;
        let got = parse(text, false);
        assert_eq!(got.len(), 4);
        assert_eq!((got[0].id.as_str(), got[0].name.as_str(), got[0].kind.as_str()), ("user:server", "Server", "npm"));
        assert_eq!(got[0].folder.as_deref(), Some("Backend"));
        assert_eq!((got[1].id.as_str(), got[1].kind.as_str()), ("user:build-all", "shell"));
        assert_eq!((got[2].id.as_str(), got[2].name.as_str()), ("user:make", "make"));
        assert_eq!(got[2].debug_adapter.as_deref(), Some("codelldb"));
        assert_eq!((got[3].id.as_str(), got[3].name.as_str()), ("user:configuration-4", "Configuration 4"));
    }

    #[test]
    fn broken_or_empty_files_give_nothing() {
        assert!(parse("not = [toml", false).is_empty());
        assert!(parse("", false).is_empty());
        assert!(parse("[[templates]]\nkind = \"npm\"\n", false).is_empty());
    }

    #[test]
    fn debug_needs_a_debugger() {
        let mut c = parse("[[configurations]]\nname = \"x\"\ncommand = \"ls\"\n", false).remove(0);
        assert!(!debuggable(&c));
        c.debug_adapter = Some("codelldb".into());
        assert!(debuggable(&c));
        c.debug_adapter = None;
        c.kind = "gradle".into();
        assert!(debuggable(&c));
    }

    #[test]
    fn brands() {
        assert_eq!(brand("gradle"), "gradle");
        assert_eq!(brand("pytest"), "python");
        assert_eq!(brand("shell"), "bash");
        assert_eq!(brand("cargo"), "bash");
    }
}
