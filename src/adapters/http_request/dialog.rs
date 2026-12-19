//! The Request Placeholders dialog (`[[contributes.dialogs]] id = "placeholders"`, page
//! `web/placeholders.html`): before a tree Run of an HTTP request with `{NAME:DEFAULT}`
//! placeholders, one row per name, prefilled with the last value used, else the default. Run
//! remembers the values and starts the request; Cancel or closing starts nothing.
//!
//! Page → plugin: `{cmd:"ready"}`, `{cmd:"run", values:{name:value}}`, `{cmd:"cancel"}` (the page
//! closes itself after `cancel`).
//! Plugin → page: `{cmd:"placeholders", name, rows:[{name, default, value}]}`, `{cmd:"close"}`
//! (after `run` was handled, so a close never overtakes the values; also for a page that has no
//! request to ask for).

use std::collections::HashMap;

use openidea_plugin::host::{self, storage};
use openidea_plugin::views::ViewEvent;
use openidea_plugin::{Invocation, LogLevel, NotificationLevel, Project};
use serde_json::{json, Value};

use super::placeholders::{find, remember, remembered};
use crate::model::RunConfig;

/// The dialog's view id.
pub const DIALOG: &str = "placeholders";
const TITLE: &str = "Request Placeholders";
/// The request the open dialog asks for: `{root, configId}`.
const PENDING_KEY: &str = "placeholders-dialog";

/// Whether a tree Run of `cfg` asks for placeholder values first.
pub fn asks(cfg: &RunConfig) -> bool {
    cfg.kind() == "http-request" && !find(cfg).is_empty()
}

fn pending() -> Option<(String, String)> {
    let v: Value = serde_json::from_str(&storage::get(PENDING_KEY).ok().flatten()?).ok()?;
    Some((v["root"].as_str()?.to_string(), v["configId"].as_str()?.to_string()))
}

fn config(root: &str, id: &str) -> Option<(Project, RunConfig)> {
    let project = crate::launch::scripts::project_for(root)?;
    let file = match crate::store::ConfigStore::load(&project) {
        crate::store::Loaded::Ok(f) | crate::store::Loaded::Broken { last_good: Some(f), .. } => f,
        _ => return None,
    };
    let cfg = file.find(id)?;
    Some((project, cfg))
}

fn post(msg: &Value) {
    if let Err(e) = host::post_view_message(DIALOG, &msg.to_string()) {
        host::log(LogLevel::Debug, &format!("placeholders dialog message not delivered: {e}"));
    }
}

fn state(root: &str, cfg: &RunConfig) -> Value {
    let last = remembered(root);
    let rows: Vec<Value> = find(cfg)
        .into_iter()
        .map(|p| {
            let value = last.get(&p.name).cloned().unwrap_or_else(|| p.default.clone());
            json!({"name": p.name, "default": p.default, "value": value})
        })
        .collect();
    json!({"cmd": "placeholders", "name": cfg.name(), "rows": rows})
}

/// Opens the dialog for a Run of `cfg` (an open dialog switches to it).
pub fn open(project: &Project, cfg: &RunConfig) -> Result<(), String> {
    let root = project.root().map_err(|e| e.to_string())?;
    let was_open = pending().is_some();
    storage::set(PENDING_KEY, &json!({"root": root, "configId": cfg.id()}).to_string()).map_err(|e| e.to_string())?;
    if was_open {
        post(&state(&root, cfg));
    }
    host::reveal_view(DIALOG).map_err(|e| e.to_string())
}

fn run(values: &Value) -> Result<(), String> {
    // Taken first: a second Run (double click) finds nothing to start.
    let Some((root, id)) = pending() else { return Ok(()) };
    let _ = storage::delete(PENDING_KEY);
    let (project, cfg) = config(&root, &id).ok_or("The request is gone from run.json.")?;
    let given: HashMap<String, String> = find(&cfg)
        .into_iter()
        .map(|p| {
            let v = values.get(&p.name).and_then(Value::as_str).map_or(p.default, str::to_string);
            (p.name, v)
        })
        .collect();
    remember(&root, &given);
    crate::runs::start_with_deps(&project, &id).map(|_| ())
}

pub fn on_view_event(event: ViewEvent, _ctx: &Invocation) {
    if event.closed() {
        let _ = storage::delete(PENDING_KEY);
        return;
    }
    let ViewEvent::Message(text) = event else { return };
    let Ok(msg) = serde_json::from_str::<Value>(&text) else { return };
    let result = match msg["cmd"].as_str().unwrap_or("") {
        "ready" => {
            match pending().and_then(|(root, id)| config(&root, &id).map(|(_, cfg)| (root, cfg))) {
                Some((root, cfg)) => post(&state(&root, &cfg)),
                None => post(&json!({"cmd": "close"})),
            }
            Ok(())
        }
        "run" => {
            let r = run(&msg["values"]);
            post(&json!({"cmd": "close"}));
            r
        }
        "cancel" => {
            let _ = storage::delete(PENDING_KEY);
            Ok(())
        }
        _ => Ok(()),
    };
    if let Err(e) = result {
        host::notify(NotificationLevel::Error, TITLE, &e);
    }
}
