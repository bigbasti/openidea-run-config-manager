//! The Find Blocking Ports dialog (`[[contributes.dialogs]] id = "ports"`, page `web/ports.html`;
//! port of `src/ui/PortViewerPanel.ts`): every listening TCP port, those of the project's
//! configurations first (green while the configuration runs, red when something else holds its
//! port), with Kill.
//!
//! Page → plugin: `{cmd:"ready"}`, `{cmd:"refresh"}`, `{cmd:"kill", pid, processName}`.
//! Plugin → page: `{cmd:"ports", rows:[…], anyExplicit, error?}`, `{cmd:"busy"}`.

use openidea_plugin::host::{self, storage};
use openidea_plugin::views::ViewEvent;
use openidea_plugin::{Invocation, LogLevel, NotificationLevel, Project};
use serde::Serialize;
use serde_json::{json, Value};

use super::{declared_ports, kill, scan, PortEntry};
use crate::model::RunConfig;
use crate::runs::state::RunState;
use crate::store::{ConfigStore, Loaded};

/// The dialog's view id.
pub const DIALOG: &str = "ports";
/// The project root the open dialog shows (dialog events may come without a project).
const ROOT_KEY: &str = "ports-dialog-root";
const TITLE: &str = "Find Blocking Ports";

/// A port row as the page shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortRow {
    #[serde(flatten)]
    pub entry: PortEntry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_running: Option<bool>,
    /// `config` or `other`.
    pub group: &'static str,
}

/// Matches the scanned ports with the declared ports of `configs` (`enrichRows`); `running` says
/// whether a configuration runs. Also whether any configuration declares a port at all.
pub fn enrich(ports: Vec<PortEntry>, configs: &[RunConfig], running: impl Fn(&str) -> bool) -> (Vec<PortRow>, bool) {
    let mut owners: Vec<(u16, String, bool)> = Vec::new();
    let mut any_explicit = false;
    for cfg in configs {
        let declared = declared_ports(cfg);
        any_explicit |= !declared.is_empty();
        let up = running(cfg.id());
        for p in declared {
            // A later configuration with the same port wins, as in the VS Code map.
            owners.retain(|(q, _, _)| *q != p);
            owners.push((p, cfg.name().to_string(), up));
        }
    }
    let rows = ports
        .into_iter()
        .map(|entry| {
            let owner = owners.iter().find(|(p, _, _)| *p == entry.port);
            PortRow {
                config_name: owner.map(|o| o.1.clone()),
                config_running: owner.map(|o| o.2),
                group: if owner.is_some() { "config" } else { "other" },
                entry,
            }
        })
        .collect();
    (rows, any_explicit)
}

fn post(msg: &Value) {
    if let Err(e) = host::post_view_message(DIALOG, &msg.to_string()) {
        host::log(LogLevel::Warn, &format!("ports dialog message not delivered: {e}"));
    }
}

fn configs(project: &Project) -> Vec<RunConfig> {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f.configs().0,
        _ => Vec::new(),
    }
}

/// The current rows of `project`, as the page message.
pub fn snapshot(project: &Project) -> Value {
    let ports = match scan(project) {
        Ok(p) => p,
        Err(e) => {
            return json!({"cmd": "ports", "rows": [], "anyExplicit": false, "error": format!("The ports could not be listed: {e}")})
        }
    };
    let st = project.root().map(|r| RunState::load(&r)).ok();
    let running = |id: &str| st.as_ref().and_then(|s| s.get(id)).is_some_and(|r| r.is_up());
    let (rows, any_explicit) = enrich(ports, &configs(project), running);
    json!({"cmd": "ports", "rows": rows, "anyExplicit": any_explicit})
}

/// Opens the dialog for `project` (an open dialog is refreshed).
pub fn open(project: &Project) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let was_open = storage::get(ROOT_KEY).ok().flatten().is_some();
    let _ = storage::set(ROOT_KEY, &root);
    if was_open {
        post(&snapshot(project));
    }
    host::reveal_view(DIALOG).map_err(|e| e.to_string())
}

fn project_of(ctx: &Invocation) -> Option<Project> {
    storage::get(ROOT_KEY)
        .ok()
        .flatten()
        .and_then(|r| crate::launch::scripts::project_for(&r))
        .or_else(|| ctx.project())
}

/// Kill of the page: asks first (the page cannot), then ends the process and lists again.
fn kill_requested(project: &Project, pid: u32, name: &str) {
    let label = if name.trim().is_empty() { format!("PID {pid}") } else { format!("{} (PID {pid})", name.trim()) };
    let ok = host::confirm(
        &format!("Kill process {label}?"),
        "This sends SIGTERM (taskkill /F on Windows). Unsaved work in that process may be lost.",
    )
    .unwrap_or(false);
    if !ok {
        return;
    }
    post(&json!({"cmd": "busy"}));
    match kill(project, &[pid], 1500) {
        Ok(_) => {}
        Err(e) => host::notify(NotificationLevel::Error, TITLE, &format!("Failed to kill {label}: {e}")),
    }
    post(&snapshot(project));
}

pub fn on_view_event(event: ViewEvent, ctx: &Invocation) {
    if event.closed() {
        let _ = storage::delete(ROOT_KEY);
        return;
    }
    let ViewEvent::Message(text) = event else { return };
    let Ok(msg) = serde_json::from_str::<Value>(&text) else {
        host::log(LogLevel::Warn, "ignoring a malformed ports message");
        return;
    };
    let Some(project) = project_of(ctx) else {
        post(&json!({"cmd": "ports", "rows": [], "anyExplicit": false, "error": "No project is open."}));
        return;
    };
    match msg.get("cmd").and_then(Value::as_str).unwrap_or("") {
        "ready" | "refresh" => post(&snapshot(&project)),
        "kill" => {
            let pid = msg.get("pid").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
            if pid > 0 {
                let name = msg.get("processName").and_then(Value::as_str).unwrap_or("");
                kill_requested(&project, pid, name);
            }
        }
        other => host::log(LogLevel::Warn, &format!("ignoring ports message {other:?}")),
    }
}
