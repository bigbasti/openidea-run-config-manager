//! The Monitor tool window (`[[contributes.views]] id = "monitor"`, page `web/monitor.html`): the
//! VS Code Monitor view of one monitored run at a time, with a chooser when several are monitored.
//! (VS Code opens one editor tab per run; a plugin dialog would be modal, so this is a tool window.)
//!
//! Page → plugin: `{cmd:"ready"}`, `{cmd:"select", configId}` and the VS Code view's own commands
//! (`monitor.saveHeapDump`, `monitor.requestThreadDump`, `monitor.setLogLevel`,
//! `monitor.setActuatorUrl`, `monitor.setHistogramPaused`).
//! Plugin → page: `{cmd:"monitor.list", root, runs:[{configId,name,ownPackage}], selected}` and
//! `{cmd:"batch", root, messages:[…]}` holding the VS Code view's `monitor.*` messages.

use std::cell::RefCell;
use std::collections::HashMap;

use openidea_plugin::views::ViewEvent;
use openidea_plugin::{host, FileDialog, FileFilter, Invocation, LogLevel, NotificationLevel};
use serde_json::{json, Value};

use super::{monitored, send, snapshot};

/// The tool window's view id.
pub const VIEW: &str = "monitor";
const TITLE: &str = "Monitor";

thread_local! {
    /// The run each project's Monitor window shows.
    static SELECTED: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

fn selected(root: &str) -> Option<String> {
    let runs = monitored(root);
    let current = SELECTED.with(|s| s.borrow().get(root).cloned());
    current.filter(|id| runs.iter().any(|r| &r.0 == id)).or_else(|| runs.first().map(|r| r.0.clone()))
}

fn post(msg: &Value) {
    if let Err(e) = host::post_view_message(VIEW, &msg.to_string()) {
        host::log(LogLevel::Debug, &format!("monitor view message not delivered: {e}"));
    }
}

fn post_list(root: &str) {
    let runs: Vec<Value> =
        monitored(root).into_iter().map(|(id, name, own)| json!({"configId": id, "name": name, "ownPackage": own})).collect();
    post(&json!({"cmd": "monitor.list", "root": root, "runs": runs, "selected": selected(root)}));
}

fn post_snapshot(root: &str) {
    if let Some(id) = selected(root) {
        post(&json!({"cmd": "batch", "root": root, "messages": snapshot(root, &id)}));
    }
}

/// New messages of `config_id`: posted when the window shows that run.
pub fn post_all(root: &str, config_id: &str, messages: Vec<Value>) {
    if messages.is_empty() || selected(root).as_deref() != Some(config_id) {
        return;
    }
    post(&json!({"cmd": "batch", "root": root, "messages": messages}));
}

/// A monitored run started: the window shows it (and comes up, as VS Code's `autoOpenView`).
pub fn monitoring_started(root: &str, config_id: &str) {
    SELECTED.with(|s| s.borrow_mut().insert(root.to_string(), config_id.to_string()));
    post_list(root);
    post_snapshot(root);
    if let Err(e) = host::reveal_view(VIEW) {
        host::log(LogLevel::Debug, &format!("monitor view not revealed: {e}"));
    }
}

pub fn monitoring_ended(root: &str, config_id: &str) {
    post(&json!({"cmd": "batch", "root": root, "messages": [{"cmd": "monitor.ended", "configId": config_id}]}));
    post_list(root);
}

/// Open Monitor View of a row: the window shows that run.
pub fn open(root: &str, config_id: &str) -> Result<(), String> {
    if !super::is_monitored(root, config_id) {
        return Err("This configuration is not running with monitoring.".into());
    }
    SELECTED.with(|s| s.borrow_mut().insert(root.to_string(), config_id.to_string()));
    post_list(root);
    post_snapshot(root);
    host::reveal_view(VIEW).map_err(|e| e.to_string())
}

fn save_heap_dump(root: &str, config_id: &str) -> Result<(), String> {
    let name = monitored(root).into_iter().find(|r| r.0 == config_id).map(|r| r.1).unwrap_or_default();
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let dialog = FileDialog {
        save: true,
        name: Some(format!("{safe}-{}.hprof", crate::runs::state::now_ms())),
        filters: vec![FileFilter { name: "Heap dump".into(), extensions: vec!["hprof".into()] }],
    };
    let Some(path) = host::pick_file("Save Heap Dump", &dialog).map_err(|e| e.to_string())? else { return Ok(()) };
    send(root, config_id, &format!("dump {path}"))
}

fn error_to_page(root: &str, config_id: &str, message: &str) {
    post(&json!({"cmd": "batch", "root": root, "messages": [{"cmd": "monitor.error", "configId": config_id, "message": message}]}));
}

pub fn on_view_event(event: ViewEvent, ctx: &Invocation) {
    let ViewEvent::Message(text) = event else { return };
    let Ok(msg) = serde_json::from_str::<Value>(&text) else {
        host::log(LogLevel::Warn, "ignoring a malformed monitor message");
        return;
    };
    let Some(root) = ctx.project().and_then(|p| p.root().ok()) else { return };
    let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let cmd = s("cmd");
    if cmd == "ready" {
        post_list(&root);
        post_snapshot(&root);
        return;
    }
    if cmd == "select" {
        SELECTED.with(|m| m.borrow_mut().insert(root.clone(), s("configId")));
        post_list(&root);
        post_snapshot(&root);
        return;
    }
    let id = s("configId");
    if id.is_empty() {
        return;
    }
    let result = match cmd.as_str() {
        "monitor.saveHeapDump" => save_heap_dump(&root, &id),
        "monitor.requestThreadDump" => match msg.get("tid").and_then(Value::as_i64) {
            Some(tid) => send(&root, &id, &format!("thread-dump {tid}")),
            None => Ok(()),
        },
        "monitor.setLogLevel" => {
            let (name, level) = (s("name"), s("level"));
            if name.is_empty() || level.is_empty() || name.contains(char::is_whitespace) {
                Err("A logger name without spaces and a level are needed.".into())
            } else {
                send(&root, &id, &format!("set-log-level {name} {level}"))
            }
        }
        "monitor.setActuatorUrl" => send(&root, &id, &format!("set-actuator-url {}", s("url").trim())),
        "monitor.setHistogramPaused" => {
            let paused = msg.get("paused").and_then(Value::as_bool).unwrap_or(false);
            send(&root, &id, if paused { "histogram-pause" } else { "histogram-resume" })
        }
        other => {
            host::log(LogLevel::Warn, &format!("ignoring monitor message {other:?}"));
            Ok(())
        }
    };
    if let Err(e) = result {
        error_to_page(&root, &id, &e);
        if cmd == "monitor.saveHeapDump" {
            host::notify(NotificationLevel::Error, TITLE, &format!("Heap dump failed: {e}"));
        }
    }
}
