//! The HTTP Response tool window (port of `showResponsePanel` of `HttpRequestRunner.ts`): an HTTP
//! request whose `responseSink` is `panel` ("Run window + response panel") shows its response —
//! status, timing, size, headers, the body as a collapsible JSON tree — in a tool window, besides
//! the Run tool window's raw output.
//!
//! The request runs as before (`curl -sS -i …`); the plugin keeps the run's output from its
//! `run-output` events (`run.output` capability) and, when curl ends, reads the final response out
//! of it: redirects and `100 Continue` answers come first and are skipped. The last responses of
//! each project are kept for the window ([`HISTORY`] of them).
//!
//! Page → plugin: `{cmd:"ready"}`, `{cmd:"select", id}`, `{cmd:"copyBody", id}`,
//! `{cmd:"openInEditor", id}`.
//! Plugin → page: `{cmd:"responses", root, items:[summary…], selected, response}` with the
//! selected response in full.

use std::cell::RefCell;
use std::collections::HashMap;

use openidea_plugin::views::ViewEvent;
use openidea_plugin::{host, ContentTab, Invocation, LogLevel, NotificationLevel};
use serde_json::{json, Value};

use crate::model::RunConfig;
use crate::runs::state::now_ms;

/// The tool window's view id.
pub const VIEW: &str = "http-response";
const TITLE: &str = "HTTP Response";
/// Output kept per run (the rest of a bigger body is cut, and the response says so).
pub(crate) const CAPTURE_MAX: usize = 4 * 1024 * 1024;
/// Responses kept per project.
pub(crate) const HISTORY: usize = 20;

/// A running request whose response is shown.
struct Capture {
    op_id: String,
    method: String,
    url: String,
    name: String,
    config_id: String,
    started_ms: u64,
    stdout: String,
    stderr: String,
    truncated: bool,
}

thread_local! {
    static CAPTURES: RefCell<HashMap<(String, String), Capture>> = RefCell::new(HashMap::new());
    /// Per project root: the responses, newest first, and the shown one.
    static RESPONSES: RefCell<HashMap<String, (Vec<Value>, Option<String>)>> = RefCell::new(HashMap::new());
    static NEXT: RefCell<u64> = const { RefCell::new(0) };
}

/// Whether `cfg` shows its response in the window.
pub fn wants(cfg: &RunConfig) -> bool {
    cfg.kind() == "http-request" && cfg.opt_str("responseSink") == "panel"
}

/// `method` as the request sends it.
fn method_of(cfg: &RunConfig) -> String {
    let m = cfg.opt_str("method");
    if m == "CUSTOM" {
        cfg.opt_str("customMethod").trim().to_uppercase()
    } else if m.is_empty() {
        "GET".into()
    } else {
        m.to_string()
    }
}

/// The URL with its enabled query rows (`buildUrl`; `${env:…}` references stay as written).
pub(crate) fn url_of(cfg: &RunConfig) -> String {
    let mut url = cfg.opt_str("url").trim().to_string();
    let rows: Vec<String> = cfg
        .opt("queryParams")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|r| r["enabled"] != false && r["key"].as_str().is_some_and(|k| !k.trim().is_empty()))
                .map(|r| format!("{}={}", r["key"].as_str().unwrap_or(""), r["value"].as_str().unwrap_or("")))
                .collect()
        })
        .unwrap_or_default();
    if !rows.is_empty() {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&rows.join("&"));
    }
    url
}

/// A run of `cfg` started as host operation `op_id`: its output is kept.
pub fn begin(root: &str, cfg: &RunConfig, op_id: &str) {
    if !wants(cfg) {
        return;
    }
    if !crate::caps::granted("run.output") {
        host::notify(
            NotificationLevel::Warning,
            TITLE,
            "The response panel needs the plugin's \"Run output\" permission (Settings › Plugins). The response is in the Run tool window.",
        );
        return;
    }
    CAPTURES.with(|c| {
        c.borrow_mut().insert(
            (root.to_string(), cfg.id().to_string()),
            Capture {
                op_id: op_id.to_string(),
                method: method_of(cfg),
                url: url_of(&crate::adapters::http_request::placeholders::resolved(root, cfg)),
                name: cfg.name().to_string(),
                config_id: cfg.id().to_string(),
                started_ms: now_ms(),
                stdout: String::new(),
                stderr: String::new(),
                truncated: false,
            },
        )
    });
}

/// A chunk of the run's output (cheap when nothing is captured). The IDE's own lines (`system`:
/// the command line, "Process finished…") are not curl's and stay out of the response.
pub fn output(root: &str, config_id: &str, op_id: &str, stream: &str, text: &str) {
    if stream == "system" {
        return;
    }
    CAPTURES.with(|c| {
        let mut c = c.borrow_mut();
        let Some(cap) = c.get_mut(&(root.to_string(), config_id.to_string())) else { return };
        if cap.op_id != op_id {
            return;
        }
        let buf = if stream == "stderr" { &mut cap.stderr } else { &mut cap.stdout };
        let room = CAPTURE_MAX.saturating_sub(buf.len());
        if text.len() <= room {
            buf.push_str(text);
        } else {
            let mut cut = room;
            while cut > 0 && !text.is_char_boundary(cut) {
                cut -= 1;
            }
            buf.push_str(&text[..cut]);
            cap.truncated = true;
        }
    });
}

/// The final response in curl's `-i` output: `(status line, status, headers, body)`. Earlier
/// answers (redirects followed with `-L`, `100 Continue`) are skipped; `None` without a status line.
pub(crate) fn parse(out: &str) -> Option<(String, u16, Vec<(String, String)>, String)> {
    let mut rest = out;
    // Anything before the first status line (none with `-sS`) is not part of the response.
    let start = if rest.starts_with("HTTP/") { 0 } else { rest.find("\nHTTP/").map(|i| i + 1)? };
    rest = &rest[start..];
    loop {
        let (head, body) = match rest.find("\r\n\r\n") {
            Some(i) => (&rest[..i], &rest[i + 4..]),
            None => match rest.find("\n\n") {
                Some(i) => (&rest[..i], &rest[i + 2..]),
                None => (rest, ""),
            },
        };
        let mut lines = head.lines();
        let status_line = lines.next()?.trim().to_string();
        let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
        let headers: Vec<(String, String)> = lines
            .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
            .collect();
        // Another answer follows (a redirect followed, 100 Continue, a proxy's CONNECT answer):
        // that one counts.
        let next_is_status = body.starts_with("HTTP/") && body.lines().next().and_then(|l| l.split_whitespace().nth(1)).is_some_and(|s| s.len() == 3 && s.parse::<u16>().is_ok());
        if next_is_status {
            rest = body;
            continue;
        }
        return Some((status_line, status, headers, body.to_string()));
    }
}

/// The run of `config_id` ended: its response goes to the window (which comes up).
pub fn finish(root: &str, config_id: &str, op_id: &str, exit: Option<i32>) {
    let cap = CAPTURES.with(|c| {
        let mut c = c.borrow_mut();
        let key = (root.to_string(), config_id.to_string());
        if c.get(&key).is_some_and(|cap| cap.op_id == op_id) {
            c.remove(&key)
        } else {
            None
        }
    });
    let Some(cap) = cap else { return };
    let response = response_of(&cap, exit);
    RESPONSES.with(|r| {
        let mut r = r.borrow_mut();
        let (list, selected) = r.entry(root.to_string()).or_default();
        *selected = response["id"].as_str().map(str::to_string);
        list.insert(0, response);
        list.truncate(HISTORY);
    });
    post_state(root);
    if let Err(e) = host::reveal_view(VIEW) {
        host::log(LogLevel::Debug, &format!("response view not revealed: {e}"));
    }
}

fn response_of(cap: &Capture, exit: Option<i32>) -> Value {
    let id = NEXT.with(|n| {
        *n.borrow_mut() += 1;
        format!("r{}", *n.borrow())
    });
    let base = json!({
        "id": id, "configId": cap.config_id, "name": cap.name, "method": cap.method, "url": cap.url,
        "time": now_ms(), "durationMs": now_ms().saturating_sub(cap.started_ms),
    });
    let mut v = base;
    match parse(&cap.stdout) {
        Some((status_line, status, headers, body)) => {
            let content_type = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.clone()).unwrap_or_default();
            v["statusLine"] = json!(status_line);
            v["status"] = json!(status);
            v["headers"] = json!(headers.iter().map(|(k, val)| json!([k, val])).collect::<Vec<_>>());
            v["contentType"] = json!(content_type);
            v["size"] = json!(body.len());
            v["body"] = json!(body);
            v["truncated"] = json!(cap.truncated);
        }
        None => {
            let err = cap.stderr.trim();
            let err = if err.is_empty() { format!("No response (curl exit code {}).", exit.map_or("?".into(), |c| c.to_string())) } else { err.to_string() };
            v["error"] = json!(err);
        }
    }
    v
}

fn summary(r: &Value) -> Value {
    json!({
        "id": r["id"], "name": r["name"], "method": r["method"], "url": r["url"], "status": r["status"],
        "error": r.get("error").is_some(), "time": r["time"],
    })
}

fn post_state(root: &str) {
    let msg = RESPONSES.with(|r| {
        let r = r.borrow();
        let (list, selected) = r.get(root).cloned().unwrap_or_default();
        let shown = selected.as_deref().and_then(|s| list.iter().find(|x| x["id"] == s)).or(list.first()).cloned();
        json!({
            "cmd": "responses", "root": root, "items": list.iter().map(summary).collect::<Vec<_>>(),
            "selected": shown.as_ref().map(|s| s["id"].clone()), "response": shown,
        })
    });
    if let Err(e) = host::post_view_message(VIEW, &msg.to_string()) {
        host::log(LogLevel::Debug, &format!("response view message not delivered: {e}"));
    }
}

fn find(root: &str, id: &str) -> Option<Value> {
    RESPONSES.with(|r| r.borrow().get(root).and_then(|(l, _)| l.iter().find(|x| x["id"] == id).cloned()))
}

fn open_in_editor(r: &Value) -> Result<(), String> {
    let body = r["body"].as_str().ok_or("This response has no body.")?;
    let ct = r["contentType"].as_str().unwrap_or("").to_ascii_lowercase();
    let (language, ext, content) = if ct.contains("json") {
        let pretty = serde_json::from_str::<Value>(body).ok().and_then(|v| serde_json::to_string_pretty(&v).ok());
        ("json", "json", pretty.unwrap_or_else(|| body.to_string()))
    } else if ct.contains("xml") {
        ("xml", "xml", body.to_string())
    } else if ct.contains("html") {
        ("html", "html", body.to_string())
    } else {
        ("plaintext", "txt", body.to_string())
    };
    let name = r["name"].as_str().unwrap_or("response");
    host::open_content_tab(&ContentTab {
        key: format!("http-response-{}", r["id"].as_str().unwrap_or("")),
        title: format!("Response: {name}"),
        file_name: Some(format!("response.{ext}")),
        language: Some(language.into()),
        content,
        read_only: true,
        actions: Vec::new(),
    })
    .map_err(|e| e.to_string())
}

pub fn on_view_event(event: ViewEvent, ctx: &Invocation) {
    let ViewEvent::Message(text) = event else { return };
    let Ok(msg) = serde_json::from_str::<Value>(&text) else { return };
    let Some(root) = ctx.project().and_then(|p| p.root().ok()) else { return };
    let id = msg["id"].as_str().unwrap_or("").to_string();
    let result = match msg["cmd"].as_str().unwrap_or("") {
        "ready" => {
            post_state(&root);
            Ok(())
        }
        "select" => {
            RESPONSES.with(|r| {
                if let Some((_, sel)) = r.borrow_mut().get_mut(&root) {
                    *sel = Some(id.clone());
                }
            });
            post_state(&root);
            Ok(())
        }
        "copyBody" => match find(&root, &id).and_then(|r| r["body"].as_str().map(str::to_string)) {
            Some(body) => host::copy_to_clipboard(&body)
                .map(|_| host::notify(NotificationLevel::Info, TITLE, "Body copied"))
                .map_err(|e| format!("The body could not be copied ({e}). Allow the Clipboard permission of the plugin in Settings › Plugins.")),
            None => Err("This response has no body.".into()),
        },
        "openInEditor" => find(&root, &id).ok_or_else(|| "This response is gone.".to_string()).and_then(|r| open_in_editor(&r)),
        _ => Ok(()),
    };
    if let Err(e) = result {
        host::notify(NotificationLevel::Error, TITLE, &e);
    }
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    CAPTURES.with(|c| c.borrow_mut().clear());
    RESPONSES.with(|r| r.borrow_mut().clear());
}

#[cfg(test)]
mod tests;
