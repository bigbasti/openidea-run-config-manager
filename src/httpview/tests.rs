//! The HTTP Response window: reading curl's `-i` output and the run's life.

use openidea_plugin::mock::MockHost;
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{Event, Project};
use serde_json::{json, Value};

use super::*;
use crate::caps;
use crate::launch::scripts::execution_list;
use crate::runs::{on_event, start};
use crate::util::platform::{self, Platform};
use crate::Main;

const ROOT: &str = "/p";

fn request(id: &str, sink: &str) -> Value {
    json!({"id":id,"name":format!("Req {id}"),"type":"http-request","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
        "typeOptions":{"url":"https://api.example.com/orders","method":"POST","queryParams":[{"key":"page","value":"2","enabled":true},{"key":"off","value":"x","enabled":false}],
        "headers":[],"bodyKind":"json","bodyRaw":"{}","bodyForm":[],"authKind":"none","authBasic":{"username":"","password":""},"authBearer":{"token":""},
        "authApiKey":{"name":"","value":"","location":"header"},"authOAuthClientCredentials":{"tokenUrl":"","clientId":"","clientSecret":"","scope":"","clientAuth":"header"},
        "timeoutMs":30000,"followRedirects":true,"verifyTls":true,"assertScript":"","responseSink":sink}})
}

fn setup(configs: Vec<Value>, caps_granted: &[&str]) -> (MockHost, Project) {
    reset_for_test();
    let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage", "run.output", "clipboard"]);
    host.set_project_root(Some(ROOT));
    caps::set(&caps_granted.iter().map(|c| c.to_string()).collect::<Vec<_>>());
    platform::set_for_test(Platform::Mac);
    host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":configs}).to_string());
    let project = host.invocation().project().expect("project");
    host.set_execution_configurations(execution_list(&project));
    (host, project)
}

fn ev(kind: &str, data: Value) -> Event {
    Event::Other { kind: kind.into(), data: data.to_string() }
}

fn page(host: &MockHost) -> Vec<Value> {
    host.view_messages().into_iter().filter(|(v, _)| v == VIEW).map(|(_, t)| serde_json::from_str::<Value>(&t).unwrap()).collect()
}

#[test]
fn the_final_answer_is_the_response() {
    let (line, status, headers, body) = parse("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-A: b: c\r\n\r\n{\"a\":1}\n").unwrap();
    assert_eq!((line.as_str(), status, body.as_str()), ("HTTP/1.1 200 OK", 200, "{\"a\":1}\n"));
    assert_eq!(headers, vec![("Content-Type".to_string(), "application/json".to_string()), ("X-A".to_string(), "b: c".to_string())]);
    // A followed redirect, 100 Continue and a proxy's CONNECT answer come first.
    let out = "HTTP/1.1 200 Connection established\r\n\r\nHTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 302 Found\r\nLocation: /x\r\n\r\nHTTP/2 404 \r\ncontent-type: text/plain\r\n\r\nnope";
    let (line, status, headers, body) = parse(out).unwrap();
    assert_eq!((line.as_str(), status, body.as_str()), ("HTTP/2 404", 404, "nope"));
    assert_eq!(headers.len(), 1);
    // A body that is just text starting with "HTTP" is a body.
    assert_eq!(parse("HTTP/1.1 200 OK\n\nHTTP is fine").unwrap().3, "HTTP is fine");
    // No status line: no response (curl failed).
    assert!(parse("").is_none());
    assert!(parse("curl: (6) Could not resolve host").is_none());
}

#[test]
fn the_url_has_the_enabled_query_rows() {
    let (_h, _p) = setup(vec![], &[]);
    let cfg = RunConfig::from_value(request("a", "panel")).unwrap();
    assert_eq!(url_of(&cfg), "https://api.example.com/orders?page=2");
}

#[test]
fn a_panel_request_shows_its_response_when_curl_ends() {
    let (host, project) = setup(vec![request("a", "panel"), request("b", "output")], &["process:sh", "run.output"]);
    let op = start(&project, "a").unwrap();
    let out = |text: &str, stream: &str| on_event(&ev("run-output", json!({"runId":op,"configId":"rcm-a","stream":stream,"text":text})));
    out("HTTP/1.1 201 Created\r\nContent-Type: application/json\r\n", "stdout");
    out("\r\n{\"id\":4711,\"items\":[1,2]}", "stdout");
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-a","status":0,"killed":false})));
    assert!(host.revealed_views().contains(&VIEW.to_string()), "the window comes up");
    let msg = page(&host).into_iter().rev().find(|m| m["cmd"] == "responses").unwrap();
    let r = &msg["response"];
    assert_eq!((r["status"].as_u64(), r["method"].as_str(), r["url"].as_str()), (Some(201), Some("POST"), Some("https://api.example.com/orders?page=2")));
    assert_eq!(r["body"], "{\"id\":4711,\"items\":[1,2]}");
    assert_eq!(r["contentType"], "application/json");
    assert_eq!(r["size"], 25);
    assert_eq!(msg["items"].as_array().unwrap().len(), 1);

    // An output-only request shows nothing here.
    let op_b = start(&project, "b").unwrap();
    on_event(&ev("run-output", json!({"runId":op_b,"configId":"rcm-b","stream":"stdout","text":"HTTP/1.1 200 OK\r\n\r\n"})));
    on_event(&ev("run-exited", json!({"id":op_b,"config":"rcm-b","status":0,"killed":false})));
    let msg = page(&host).into_iter().rev().find(|m| m["cmd"] == "responses").unwrap();
    assert_eq!(msg["items"].as_array().unwrap().len(), 1);

    // The page asks: ready, then open the body in an editor tab.
    let send = |m: Value| Main.handle(VIEW, ViewEvent::Message(m.to_string()), &host.invocation()).unwrap();
    send(json!({"cmd":"ready"}));
    let id = page(&host).last().unwrap()["selected"].as_str().unwrap().to_string();
    send(json!({"cmd":"copyBody","id":id}));
    assert_eq!(host.clipboard().as_deref(), Some("{\"id\":4711,\"items\":[1,2]}"));
}

/// The host names a run's output by its run id (`run-<n>`), not by the operation id that
/// `start` returned and `run-exited` carries; the IDE's own lines come as `system`.
#[test]
fn output_under_the_hosts_run_id_is_the_response() {
    let (host, project) = setup(vec![request("a", "panel")], &["process:sh", "run.output"]);
    let op = start(&project, "a").unwrap();
    assert_ne!(op, "run-7");
    let out = |text: &str, stream: &str| on_event(&ev("run-output", json!({"runId":"run-7","configId":"rcm-a","stream":stream,"text":text})));
    out("/usr/bin/curl -sS -i https://api.example.com/orders", "system");
    out("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true}", "stdout");
    out("\nProcess finished with exit code 0\n", "system");
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-a","status":0,"killed":false})));
    let r = page(&host).into_iter().rev().find(|m| m["cmd"] == "responses").unwrap()["response"].clone();
    assert!(r["error"].is_null(), "{r}");
    assert_eq!((r["status"].as_u64(), r["body"].as_str()), (Some(200), Some("{\"ok\":true}")));
}

#[test]
fn a_request_without_an_answer_shows_curls_error() {
    let (host, project) = setup(vec![request("a", "panel")], &["process:sh", "run.output"]);
    let op = start(&project, "a").unwrap();
    on_event(&ev("run-output", json!({"runId":op,"configId":"rcm-a","stream":"stderr","text":"curl: (7) Failed to connect to api.example.com port 443\n"})));
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-a","status":7,"killed":false})));
    let r = page(&host).into_iter().rev().find(|m| m["cmd"] == "responses").unwrap()["response"].clone();
    assert_eq!(r["error"], "curl: (7) Failed to connect to api.example.com port 443");
    assert!(r["status"].is_null());
}

#[test]
fn without_run_output_the_user_is_told() {
    let (host, project) = setup(vec![request("a", "panel")], &["process:sh"]);
    start(&project, "a").unwrap();
    assert!(host.notifications().iter().any(|n| n.body.contains("Run output")), "{:?}", host.notifications());
}

#[test]
fn big_output_is_cut_and_old_responses_go() {
    let (host, project) = setup(vec![request("a", "panel")], &["process:sh", "run.output"]);
    for i in 0..(HISTORY + 2) {
        let op = start(&project, "a").unwrap();
        let body = if i == 0 { "x".repeat(CAPTURE_MAX + 10) } else { "ok".into() };
        on_event(&ev("run-output", json!({"runId":op,"configId":"rcm-a","stream":"stdout","text":format!("HTTP/1.1 200 OK\r\n\r\n{body}")})));
        on_event(&ev("run-exited", json!({"id":op,"config":"rcm-a","status":0,"killed":false})));
    }
    let msg = page(&host).into_iter().rev().find(|m| m["cmd"] == "responses").unwrap();
    assert_eq!(msg["items"].as_array().unwrap().len(), HISTORY);
    let first = RESPONSES.with(|r| r.borrow()[ROOT].0.last().cloned().unwrap());
    assert_eq!(first["body"], "ok", "the oldest kept is the third");
}

#[test]
fn a_cut_body_says_so() {
    let (host, project) = setup(vec![request("a", "panel")], &["process:sh", "run.output"]);
    let op = start(&project, "a").unwrap();
    let big = format!("HTTP/1.1 200 OK\r\n\r\n{}", "y".repeat(CAPTURE_MAX));
    on_event(&ev("run-output", json!({"runId":op,"configId":"rcm-a","stream":"stdout","text":big})));
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-a","status":0,"killed":false})));
    let r = page(&host).into_iter().rev().find(|m| m["cmd"] == "responses").unwrap()["response"].clone();
    assert_eq!(r["truncated"], true);
}

/// Real `curl -sS -i -L` output through a 301 (Python's http.server redirecting a directory).
#[test]
fn a_recorded_redirect_ends_in_the_final_answer() {
    let out = std::fs::read_to_string("tests/fixtures/http/curl-i-redirect.out").unwrap();
    let (line, status, headers, body) = parse(&out).unwrap();
    assert_eq!((line.as_str(), status), ("HTTP/1.0 200 OK", 200));
    assert!(headers.iter().any(|(k, v)| k == "Content-type" && v.starts_with("text/html")), "{headers:?}");
    assert!(body.starts_with("<!DOCTYPE HTML") && body.len() == 350, "{}", body.len());
}

#[test]
fn the_response_shows_the_filled_in_url() {
    let mut r = request("a", "panel");
    r["typeOptions"]["url"] = json!("https://api-{ENV:dev}.example.com/orders");
    let (host, project) = setup(vec![r], &["process:sh", "run.output"]);
    let op = start(&project, "a").unwrap();
    on_event(&ev("run-output", json!({"runId":op,"configId":"rcm-a","stream":"stdout","text":"HTTP/1.1 200 OK\r\n\r\n"})));
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-a","status":0,"killed":false})));
    let r = page(&host).into_iter().rev().find(|m| m["cmd"] == "responses").unwrap()["response"].clone();
    assert_eq!(r["url"], "https://api-dev.example.com/orders?page=2");
}

mod placeholder_dialog {
    use super::*;
    use crate::adapters::http_request::dialog::{self as pd, DIALOG as PD};
    use crate::adapters::http_request::placeholders::{remember, remembered};
    use crate::runs::RunState;
    use std::collections::HashMap;

    fn with_placeholders(id: &str) -> Value {
        let mut r = request(id, "output");
        r["typeOptions"]["url"] = json!("https://api-{ENV:dev}.example.com/{PATH:orders}");
        r
    }

    fn tree_run(host: &MockHost, id: &str) {
        let msg = json!({"cmd":"action","action":"run","key":format!("cfg:{id}")});
        Main.handle(crate::view::VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
    }

    fn send(host: &MockHost, m: Value) {
        Main.handle(PD, ViewEvent::Message(m.to_string()), &host.invocation()).unwrap();
    }

    fn rows(host: &MockHost) -> Value {
        host.view_messages().into_iter().filter(|(v, _)| v == PD).map(|(_, t)| serde_json::from_str::<Value>(&t).unwrap()).last().unwrap()
    }

    #[test]
    fn a_run_with_placeholders_asks_first() {
        let (host, _p) = setup(vec![with_placeholders("a")], &["process:sh"]);
        remember(ROOT, &HashMap::from([("ENV".to_string(), "prod".to_string())]));
        tree_run(&host, "a");
        assert!(host.revealed_views().contains(&PD.to_string()));
        assert!(RunState::load(ROOT).get("a").is_none(), "nothing started yet");
        send(&host, json!({"cmd":"ready"}));
        let m = rows(&host);
        assert_eq!(m["cmd"], "placeholders");
        assert_eq!(m["name"], "Req a");
        assert_eq!(
            m["rows"],
            json!([{"name":"ENV","default":"dev","value":"prod"},{"name":"PATH","default":"orders","value":"orders"}])
        );
    }

    #[test]
    fn run_remembers_the_values_and_starts() {
        let (host, _p) = setup(vec![with_placeholders("a")], &["process:sh"]);
        tree_run(&host, "a");
        send(&host, json!({"cmd":"run","values":{"ENV":"test","PATH":"items"}}));
        assert!(RunState::load(ROOT).get("a").is_some(), "started");
        assert_eq!(rows(&host), json!({"cmd":"close"}), "the page closes once the run started");
        let kept = remembered(ROOT);
        assert_eq!((kept["ENV"].as_str(), kept["PATH"].as_str()), ("test", "items"));
        let path = crate::launch::scripts::script_path(ROOT, "rcm-a", Platform::Mac).unwrap();
        let script = openidea_plugin::host::fs::read_file(&path).unwrap();
        assert!(script.contains("https://api-test.example.com/items"), "{script}");
        // A second run message (double click) does not start twice.
        send(&host, json!({"cmd":"run","values":{"ENV":"x"}}));
        assert_eq!(remembered(ROOT)["ENV"], "test");
    }

    #[test]
    fn cancel_or_close_starts_nothing() {
        let (host, _p) = setup(vec![with_placeholders("a")], &["process:sh"]);
        remember(ROOT, &HashMap::from([("ENV".to_string(), "prod".to_string())]));
        tree_run(&host, "a");
        send(&host, json!({"cmd":"cancel"}));
        send(&host, json!({"cmd":"run","values":{"ENV":"x"}}));
        assert!(RunState::load(ROOT).get("a").is_none());
        assert_eq!(remembered(ROOT)["ENV"], "prod");
        tree_run(&host, "a");
        Main.handle(PD, ViewEvent::Other { kind: "closed".into(), data: "{}".into() }, &host.invocation()).unwrap();
        send(&host, json!({"cmd":"run","values":{"ENV":"x"}}));
        assert!(RunState::load(ROOT).get("a").is_none());
    }

    #[test]
    fn a_page_without_a_request_closes() {
        let (host, _p) = setup(vec![with_placeholders("a")], &["process:sh"]);
        send(&host, json!({"cmd":"ready"}));
        assert_eq!(rows(&host), json!({"cmd":"close"}));
    }

    #[test]
    fn a_request_without_placeholders_starts_right_away() {
        let (host, _p) = setup(vec![request("a", "output")], &["process:sh"]);
        tree_run(&host, "a");
        assert!(!host.revealed_views().contains(&PD.to_string()));
        assert!(RunState::load(ROOT).get("a").is_some());
        let _ = pd::DIALOG;
    }
}
