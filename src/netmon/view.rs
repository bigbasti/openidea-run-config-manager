//! The Network tool window (`[[contributes.views]] id = "network"`, page `web/network.html`): the
//! VS Code Network Monitor panel of one network-monitored run at a time, with a chooser when
//! several are. (VS Code opens one editor tab per run; a plugin dialog would be modal.)
//!
//! Page → plugin: `{cmd:"ready"}`, `{cmd:"select", configId}` and the VS Code panel's commands with
//! the run's `configId` added (`net.clear`, `net.exportHar`, `net.copyCurl`, `net.getExchange`,
//! `net.copyText`, `net.copyBody`, `net.openInEditor`).
//! Plugin → page: `{cmd:"net.list", root, runs:[{configId,name}], selected}`; the selected run's
//! exchanges as `{cmd:"net.reset", root, configId, meta}` and `{cmd:"net.update", root, configId,
//! meta?, upserts:[…], removed:[…]}` (list exchanges without body text, in chunks); and
//! `{cmd:"net.exchange", root, configId, exchangeId, revision, exchange}` with the bodies.

use std::cell::RefCell;
use std::collections::HashMap;

use openidea_plugin::views::ViewEvent;
use openidea_plugin::{host, ContentTab, FileDialog, FileFilter, Invocation, LogLevel, NotificationLevel, Project};
use serde_json::{json, Value};

use super::{export, meta, monitored, ordered, stripped, with_entry};

/// The tool window's view id.
pub const VIEW: &str = "network";
const TITLE: &str = "Network Monitor";
/// Exchanges per `net.update` message are added until about this many bytes.
const CHUNK_BYTES: usize = 512 * 1024;

thread_local! {
    /// The run each project's Network window shows.
    static SELECTED: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

fn selected(root: &str) -> Option<String> {
    let runs = monitored(root);
    let current = SELECTED.with(|s| s.borrow().get(root).cloned());
    current.filter(|id| runs.iter().any(|r| &r.0 == id)).or_else(|| runs.first().map(|r| r.0.clone()))
}

fn post(msg: &Value) {
    if let Err(e) = host::post_view_message(VIEW, &msg.to_string()) {
        host::log(LogLevel::Debug, &format!("network view message not delivered: {e}"));
    }
}

fn post_list(root: &str) {
    let runs: Vec<Value> = monitored(root).into_iter().map(|(id, name)| json!({"configId": id, "name": name})).collect();
    post(&json!({"cmd": "net.list", "root": root, "runs": runs, "selected": selected(root)}));
}

/// `upserts` as `net.update` messages of about [`CHUNK_BYTES`] each (at least one).
fn chunks(root: &str, config_id: &str, meta: Option<Value>, upserts: Vec<Value>, removed: Vec<String>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut cur: Vec<Value> = Vec::new();
    let mut size = 0;
    for x in upserts {
        let n = x.to_string().len();
        if !cur.is_empty() && size + n > CHUNK_BYTES {
            out.push(json!({"cmd": "net.update", "root": root, "configId": config_id, "upserts": std::mem::take(&mut cur), "removed": []}));
            size = 0;
        }
        size += n;
        cur.push(x);
    }
    let mut last = json!({"cmd": "net.update", "root": root, "configId": config_id, "upserts": cur, "removed": removed});
    if let Some(m) = meta {
        last["meta"] = m;
    }
    out.push(last);
    out
}

/// Everything of the selected run, from scratch.
fn post_reset(root: &str) {
    let Some(id) = selected(root) else { return };
    let msgs = with_entry(root, &id, |e| {
        e.reset = false;
        e.dirty.clear();
        e.removed.clear();
        e.meta_dirty = false;
        let mut out = vec![json!({"cmd": "net.reset", "root": root, "configId": id, "meta": meta(e)})];
        out.extend(chunks(root, &id, Some(meta(e)), ordered(e).into_iter().map(stripped).collect(), Vec::new()));
        out
    });
    for m in msgs.unwrap_or_default() {
        post(&m);
    }
}

/// What changed in `config_id` since the last post: sent when the window shows that run (else
/// dropped: selecting it sends everything).
pub fn post_updates(root: &str, config_id: &str) {
    let shown = selected(root).as_deref() == Some(config_id);
    let msgs = with_entry(root, config_id, |e| {
        if !shown {
            e.dirty.clear();
            e.removed.clear();
            e.meta_dirty = false;
            return Vec::new();
        }
        if e.reset {
            return vec![Value::Null];
        }
        if e.dirty.is_empty() && e.removed.is_empty() && !e.meta_dirty {
            return Vec::new();
        }
        let dirty = std::mem::take(&mut e.dirty);
        let removed = std::mem::take(&mut e.removed);
        e.meta_dirty = false;
        let upserts: Vec<Value> = ordered(e).into_iter().filter(|x| x["id"].as_str().is_some_and(|i| dirty.contains(i))).map(stripped).collect();
        chunks(root, config_id, Some(meta(e)), upserts, removed)
    })
    .unwrap_or_default();
    if msgs.first().is_some_and(Value::is_null) {
        post_reset(root);
        return;
    }
    for m in msgs {
        post(&m);
    }
}

/// A network-monitored run started: the window shows it and comes up (`autoOpenView`).
pub fn monitoring_started(root: &str, config_id: &str) {
    SELECTED.with(|s| s.borrow_mut().insert(root.to_string(), config_id.to_string()));
    post_list(root);
    post_reset(root);
    if let Err(e) = host::reveal_view(VIEW) {
        host::log(LogLevel::Debug, &format!("network view not revealed: {e}"));
    }
}

pub fn monitoring_ended(root: &str, config_id: &str) {
    post(&json!({"cmd": "net.ended", "root": root, "configId": config_id}));
    post_list(root);
}

/// Open Network Monitor of a row: the window shows that run.
pub fn open(root: &str, config_id: &str) -> Result<(), String> {
    if !super::is_monitored(root, config_id) {
        return Err("This configuration is not running with the network monitor.".into());
    }
    SELECTED.with(|s| s.borrow_mut().insert(root.to_string(), config_id.to_string()));
    post_list(root);
    post_reset(root);
    host::reveal_view(VIEW).map_err(|e| e.to_string())
}

fn copy(text: &str, what: &str) -> Result<(), String> {
    host::copy_to_clipboard(text).map_err(|e| format!("{what} could not be copied ({e}). Allow the Clipboard permission of the plugin in Settings › Plugins."))?;
    host::notify(NotificationLevel::Info, TITLE, &format!("{what} copied"));
    Ok(())
}

fn body_of(root: &str, id: &str, exchange_id: &str, which: &str) -> Result<(Value, String), String> {
    let ex = super::exchange(root, id, exchange_id).ok_or("This request is no longer recorded.")?;
    let key = if which == "request" { "requestBody" } else { "responseBody" };
    let text = ex[key]["text"].as_str().ok_or("This body was not captured (binary, too large or evicted).")?.to_string();
    Ok((ex[key].clone(), text))
}

/// The script that writes its stdin to `path`.
fn write_stdin_script(p: crate::util::platform::Platform, path: &str) -> String {
    let q = crate::util::shell::Word::lit(path).render(p);
    if p.is_windows() {
        format!("[IO.File]::WriteAllText({q}, [Console]::In.ReadToEnd(), (New-Object Text.UTF8Encoding $false))")
    } else {
        format!("cat > {q}")
    }
}

fn export_har(project: &Project, root: &str, id: &str) -> Result<(), String> {
    let (name, har) = with_entry(root, id, |e| (e.name.clone(), export::to_har(&ordered(e), env!("CARGO_PKG_VERSION")))).ok_or("This run is not network-monitored any more.")?;
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let dialog = FileDialog {
        save: true,
        name: Some(format!("{safe}-{}.har", crate::runs::state::now_ms())),
        filters: vec![FileFilter { name: "HAR".into(), extensions: vec!["har".into()] }],
    };
    let Some(path) = host::pick_file("Export HAR", &dialog).map_err(|e| e.to_string())? else { return Ok(()) };
    let text = serde_json::to_string_pretty(&har).map_err(|e| e.to_string())?;
    let p = crate::util::platform::current();
    let cmd = host::Command::new(p.shell_program()).args(p.probe_args(&write_stdin_script(p, &path)));
    let out = host::run_command(&cmd, Some(project), Some(&text)).map_err(|e| e.to_string())?;
    if out.status != Some(0) {
        return Err(format!("{path}: {}", out.stderr.trim()));
    }
    host::notify(NotificationLevel::Info, TITLE, &format!("HAR written to {path}"));
    Ok(())
}

fn open_in_editor(root: &str, id: &str, exchange_id: &str, which: &str) -> Result<(), String> {
    let (body, text) = body_of(root, id, exchange_id, which)?;
    let ct = body["contentType"].as_str().unwrap_or("").to_ascii_lowercase();
    let (language, ext) = if ct.contains("json") {
        ("json", "json")
    } else if ct.contains("xml") {
        ("xml", "xml")
    } else if ct.contains("html") {
        ("html", "html")
    } else {
        ("plaintext", "txt")
    };
    host::open_content_tab(&ContentTab {
        key: format!("netmon-{exchange_id}-{which}"),
        title: format!("{which} body {exchange_id}"),
        file_name: Some(format!("{which}-{exchange_id}.{ext}")),
        language: Some(language.to_string()),
        content: text,
        read_only: true,
        actions: Vec::new(),
    })
    .map_err(|e| e.to_string())
}

pub fn on_view_event(event: ViewEvent, ctx: &Invocation) {
    let ViewEvent::Message(text) = event else { return };
    let Ok(msg) = serde_json::from_str::<Value>(&text) else {
        host::log(LogLevel::Warn, "ignoring a malformed network view message");
        return;
    };
    let Some(project) = ctx.project() else { return };
    let Ok(root) = project.root() else { return };
    let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let cmd = s("cmd");
    if cmd == "ready" {
        post_list(&root);
        post_reset(&root);
        return;
    }
    if cmd == "select" {
        SELECTED.with(|m| m.borrow_mut().insert(root.clone(), s("configId")));
        post_list(&root);
        post_reset(&root);
        return;
    }
    let id = s("configId");
    if id.is_empty() {
        return;
    }
    let result = match cmd.as_str() {
        "net.clear" => {
            super::clear(&root, &id);
            post_updates(&root, &id);
            Ok(())
        }
        "net.getExchange" => {
            let exchange_id = s("exchangeId");
            let exchange = super::exchange(&root, &id, &exchange_id).unwrap_or(Value::Null);
            post(&json!({"cmd": "net.exchange", "root": root, "configId": id, "exchangeId": exchange_id, "revision": msg.get("revision"), "exchange": exchange}));
            Ok(())
        }
        "net.copyText" => copy(&s("text"), "Text"),
        "net.copyCurl" => match super::exchange(&root, &id, &s("exchangeId")) {
            Some(ex) => copy(&export::to_curl(&ex), "cURL"),
            None => Err("This request is no longer recorded.".into()),
        },
        "net.copyBody" => body_of(&root, &id, &s("exchangeId"), &s("which")).and_then(|(_, t)| copy(&t, "Body")),
        "net.openInEditor" => open_in_editor(&root, &id, &s("exchangeId"), &s("which")),
        "net.exportHar" => export_har(&project, &root, &id),
        other => {
            host::log(LogLevel::Warn, &format!("ignoring network view message {other:?}"));
            Ok(())
        }
    };
    if let Err(e) = result {
        host::notify(NotificationLevel::Error, TITLE, &e);
    }
}
