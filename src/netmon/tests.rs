//! Run with Network Monitor: the agent in the start branch, the relay, the exchanges, the view.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use openidea_plugin::host::{self, Chunk};
use openidea_plugin::mock::MockHost;
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{Error, Event, Project};
use serde_json::{json, Value};

use super::*;
use crate::caps;
use crate::launch::scripts::{execution_list, script_path};
use crate::runs::{on_event, restart, start_with, RunState, Watch};
use crate::util::platform::Platform;
use crate::Main;

const ROOT: &str = "/p";

fn base(id: &str, kind: &str, to: Value) -> Value {
    json!({"id":id,"name":format!("App {id}"),"type":kind,"projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":to})
}

fn spring(id: &str, mode: &str) -> Value {
    base(id, "spring-boot", json!({"launchMode":mode,"buildTool":"maven","gradleCommand":"./gradlew","profiles":"","mainClass":"de.acme.shop.App","classpath":"c","jdkPath":"/opt/jdk","module":"","gradlePath":"","mavenPath":"","buildRoot":"","debugPort":5005}))
}

fn setup(configs: Vec<Value>) -> (MockHost, Project) {
    let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage", "clipboard"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    platform::set_for_test(Platform::Mac);
    host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":configs}).to_string());
    let project = host.invocation().project().expect("project");
    host.set_execution_configurations(execution_list(&project));
    (host, project)
}

/// A scripted relay: what it prints per poll, what it was told, whether it was killed.
#[derive(Clone, Default)]
struct Fake {
    out: Rc<RefCell<VecDeque<Chunk>>>,
    written: Rc<RefCell<Vec<String>>>,
    killed: Rc<RefCell<bool>>,
    scripts: Rc<RefCell<Vec<String>>>,
}

impl Agent for Fake {
    fn poll(&self) -> Result<Chunk, Error> {
        Ok(self.out.borrow_mut().pop_front().unwrap_or(Chunk { stdout: String::new(), stderr: String::new(), status: None }))
    }
    fn write(&self, text: &str) -> Result<(), Error> {
        self.written.borrow_mut().push(text.to_string());
        Ok(())
    }
    fn kill(&self) {
        *self.killed.borrow_mut() = true;
    }
}

fn install_fake() -> Fake {
    with_entries(|es| es.clear());
    let fake = Fake::default();
    let f = fake.clone();
    TEST_RELAY.with(|t| {
        *t.borrow_mut() = Some(Box::new(move |script: &str| {
            f.scripts.borrow_mut().push(script.to_string());
            Box::new(f.clone()) as Box<dyn Agent>
        }))
    });
    fake
}

/// The relay printing `lines` (one chunk).
fn relay(fake: &Fake, lines: &[String]) {
    let stdout = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
    fake.out.borrow_mut().push_back(Chunk { stdout, stderr: String::new(), status: None });
}

fn data(conn: u64, v: Value) -> String {
    format!("{conn}\t{v}")
}

fn ev(kind: &str, data: Value) -> Event {
    Event::Other { kind: kind.into(), data: data.to_string() }
}

fn starts(host: &MockHost) -> Vec<(String, Vec<String>)> {
    host.configuration_run_options().into_iter().map(|(_, c, args, _, _)| (c, args)).collect()
}

fn script_of(id: &str) -> String {
    host::fs::read_file(&script_path(ROOT, id, Platform::Mac).unwrap()).unwrap()
}

fn page(host: &MockHost) -> Vec<Value> {
    host.view_messages().into_iter().filter(|(v, _)| v == view::VIEW).map(|(_, t)| serde_json::from_str::<Value>(&t).unwrap()).collect()
}

fn hello(id: &str) -> Value {
    json!({"type":"hello","id":id,"pid":42,"javaVersion":"21","springBootVersion":"3.3.1","agentVersion":"1.0.0"})
}

fn start_msg(x: &str, method: &str, url: &str) -> Value {
    json!({"type":"start","x":x,"parentId":null,"direction":"inbound","client":"servlet","method":method,"url":url,"startTime":1796975846419u64,"thread":"http-nio-8080-exec-1","requestHeaders":[["Accept","application/json"],["Host","localhost:8080"]],"timeouts":null})
}

fn body(text: &str) -> Value {
    json!({"contentType":"application/json","size":text.len(),"captured":text.len(),"truncated":false,"encoding":"utf8","text":text,"skipped":null})
}

fn end_msg(x: &str, status: u16, text: Option<&str>) -> Value {
    json!({"type":"end","x":x,"status":status,"error":null,"durationMs":12.5,"ttfbMs":10.0,"responseHeaders":[["Content-Type","application/json"]],"requestBody":null,"responseBody":text.map(body),"remoteAddress":"127.0.0.1"})
}

#[test]
fn the_agent_option_names_the_run_and_its_port() {
    let (_host, _project) = setup(vec![]);
    let arg = agent_arg("cfg-1_a", 47000).unwrap();
    assert!(arg.starts_with("-javaagent:") && arg.ends_with(".jar=port=47000,id=cfg-1_a,mask=1"), "{arg}");
    assert!(arg.contains("rcm-network-agent-"), "{arg}");
    assert!(agent_arg("a,b", 47000).is_err(), "an id the agent's argument parser would split");
    assert!(agent_arg("", 47000).is_err());
}

#[test]
fn maven_quotes_an_argument_with_spaces_for_plexus() {
    use crate::adapters::spring_boot::quote_for_maven_jvm_arguments as q;
    assert_eq!(q("-javaagent:/a b/x.jar=port=1,id=c,mask=1"), "\"-javaagent:/a b/x.jar=port=1,id=c,mask=1\"");
    assert_eq!(q("-Dx=1"), "-Dx=1");
}

#[test]
fn the_relay_script_uses_the_configurations_java() {
    let s = relay_script(Platform::Mac, "'/opt/jdk/bin/java'", "/d/rcm-net-relay.jar", 47000);
    assert_eq!(s, "j='/opt/jdk/bin/java'; exec \"$j\" -jar '/d/rcm-net-relay.jar' 47000");
    let w = relay_script(Platform::Windows, "", "C:\\d\\relay.jar", 47000);
    assert!(w.starts_with("$j = 'java'; if ($env:JAVA_HOME)") && w.ends_with("& $j -jar 'C:\\d\\relay.jar' 47000"), "{w}");
}

#[test]
fn run_with_network_monitor_puts_the_agent_in_the_application_jvm() {
    let (host, project) = setup(vec![spring("s", "java-main"), spring("m", "maven"), spring("g", "gradle")]);
    let fake = install_fake();
    start_with(&project, "s", false, Watch::Network).unwrap();
    let rec = RunState::load(ROOT).get("s").cloned().unwrap();
    let port = rec.net_port.expect("a relay port");
    assert_eq!(rec.monitor_port, None, "never together with JMX monitoring");
    assert_eq!(starts(&host), vec![("rcm-s".to_string(), vec!["--rcm-debug".to_string()])]);
    let script = script_of("rcm-s");
    assert!(script.contains(&format!("=port={port},id=s,mask=1")) && script.contains("-javaagent:"), "{script}");
    assert!(!script.contains("jdwp"), "{script}");
    // The relay listens right away, on the run's port, with the configuration's java.
    assert_eq!(fake.scripts.borrow().len(), 1);
    assert!(fake.scripts.borrow()[0].ends_with(&format!(" {port}")) && fake.scripts.borrow()[0].starts_with("j='/opt/jdk/bin/java'"));
    assert!(host.revealed_views().contains(&view::VIEW.to_string()), "the Network window comes up");
    // A listing during the run writes the same script.
    execution_list(&project);
    assert_eq!(script_of("rcm-s"), script);

    // Maven: the agent joins the forked JVM's arguments (with the debug agent when debugged).
    start_with(&project, "m", true, Watch::Network).unwrap();
    let m = script_of("rcm-m");
    assert!(m.contains("-Dspring-boot.run.jvmArguments=-agentlib:jdwp=") && m.contains("-javaagent:"), "{m}");
    // Gradle: through the bootRun init script.
    start_with(&project, "g", false, Watch::Network).unwrap();
    let g = script_of("rcm-g");
    // The init script is written by the launch script itself, before Gradle runs.
    let (init, run) = g.split_once("exec './gradlew' '--init-script'").expect("the debug branch runs bootRun with an init script");
    assert!(init.contains("jvmArgs") && init.contains("-javaagent:") && init.contains(".debug.gradle"), "{g}");
    assert!(run.contains("'bootRun'"), "{g}");
}

#[test]
fn only_spring_boot_has_the_network_monitor() {
    let t = base("t", "tomcat", json!({"tomcatHome":"/opt/tomcat","jdkPath":"","httpPort":8080,"buildProjectPath":"","buildRoot":"","buildTool":"none","artifactPath":"/p/app.war","artifactKind":"war","applicationContext":"/","vmOptions":""}));
    let (host, project) = setup(vec![t]);
    install_fake();
    assert_eq!(start_with(&project, "t", false, Watch::Network).unwrap_err(), "The network monitor is not supported for Tomcat configurations.");
    assert!(starts(&host).is_empty());
}

#[test]
fn the_agents_exchanges_feed_the_view_and_the_tree() {
    let (host, project) = setup(vec![spring("s", "java-main")]);
    let fake = install_fake();
    let op = start_with(&project, "s", false, Watch::Network).unwrap();
    on_event(&ev("run-started", json!({"id":op,"config":"rcm-s","debug":false})));
    // Another process on the port says hello for another run: closed.
    relay(&fake, &["!listening 47000".into(), "1\t!open".into(), data(1, hello("other"))]);
    on_timer();
    assert_eq!(fake.written.borrow().as_slice(), ["close 1\n"]);
    assert_eq!(with_entry(ROOT, "s", |e| e.status).unwrap(), Status::Connecting);
    // The run's agent binds; its exchanges arrive.
    relay(
        &fake,
        &[
            "2\t!open".into(),
            data(2, hello("s")),
            data(2, json!({"type":"config","springBootVersion":"3.3.1","serverPort":"8080","contextPath":null,"properties":[],"system":[]})),
            data(2, start_msg("1", "GET", "http://localhost:8080/api/orders?page=2&q=a+b")),
            data(2, end_msg("1", 200, Some("{\"orders\":[]}"))),
            data(2, start_msg("2", "POST", "http://localhost:8080/api/orders")),
            data(2, end_msg("2", 500, None)),
            data(2, start_msg("3", "GET", "http://localhost:8080/slow")),
        ],
    );
    on_timer();
    assert_eq!(with_entry(ROOT, "s", |e| e.status).unwrap(), Status::Live);
    assert_eq!(summary(ROOT, "s").as_deref(), Some("\u{21c5} 3 req, 1 err"));
    let tree = crate::view::tree::tree_model(&project);
    let row = tree["nodes"].as_array().unwrap().iter().find(|n| n["key"] == "cfg:s").unwrap().clone();
    assert_eq!(row["netMonitored"], true);
    assert!(row["description"].as_str().unwrap_or("").ends_with("\u{21c5} 3 req, 1 err"), "{row}");

    // The page got the exchanges without body text, the meta with the agent's hello.
    let msgs = page(&host);
    let updates: Vec<&Value> = msgs.iter().filter(|m| m["cmd"] == "net.update").collect();
    let first = updates.iter().flat_map(|u| u["upserts"].as_array().unwrap().iter()).find(|x| x["id"] == "1").unwrap();
    assert_eq!(first["responseBody"]["textOmitted"], true);
    assert!(first["responseBody"]["text"].is_null());
    assert_eq!(first["status"], 200);
    assert_eq!(updates.last().unwrap()["meta"]["status"], "live");
    assert_eq!(updates.last().unwrap()["meta"]["hello"]["springBootVersion"], "3.3.1");

    // The detail pane asks for the bodies.
    let send_view = |msg: Value| Main.handle(view::VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
    send_view(json!({"cmd":"net.getExchange","configId":"s","exchangeId":"1","revision":"r1"}));
    let reply = page(&host).into_iter().rev().find(|m| m["cmd"] == "net.exchange").unwrap();
    assert_eq!(reply["exchange"]["responseBody"]["text"], "{\"orders\":[]}");
    assert_eq!(reply["revision"], "r1");

    // Copy as cURL.
    send_view(json!({"cmd":"net.copyCurl","configId":"s","exchangeId":"1"}));
    let clip = host.clipboard().unwrap_or_default();
    assert!(clip.starts_with("curl -X 'GET' 'http://localhost:8080/api/orders?page=2&q=a+b'") && clip.contains("-H 'Accept: application/json'") && !clip.contains("Host:"), "{clip}");

    // Clear empties the list and starts the page over; new traffic keeps coming.
    send_view(json!({"cmd":"net.clear","configId":"s"}));
    assert_eq!(summary(ROOT, "s").as_deref(), Some("\u{21c5} 0 req"));
    assert!(page(&host).iter().rev().any(|m| m["cmd"] == "net.reset"));

    // The agent's connection drops: lost until it reconnects.
    relay(&fake, &["2\t!close".into()]);
    on_timer();
    assert_eq!(with_entry(ROOT, "s", |e| e.status).unwrap(), Status::Lost);
    relay(&fake, &["3\t!open".into(), data(3, hello("s"))]);
    on_timer();
    assert_eq!(with_entry(ROOT, "s", |e| e.status).unwrap(), Status::Live);

    // The run ends: the relay is stopped and the view told.
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-s","status":0,"killed":false})));
    on_timer();
    assert!(*fake.killed.borrow());
    assert!(!is_monitored(ROOT, "s"));
    assert!(page(&host).iter().any(|m| m["cmd"] == "net.ended"));
}

#[test]
fn a_relay_that_ends_is_started_again_on_the_same_port() {
    let (_host, project) = setup(vec![spring("s", "java-main")]);
    let fake = install_fake();
    start_with(&project, "s", false, Watch::Network).unwrap();
    let port = RunState::load(ROOT).get("s").unwrap().net_port.unwrap();
    fake.out.borrow_mut().push_back(Chunk { stdout: "!listening 1\n".into(), stderr: String::new(), status: Some(0) });
    on_timer();
    with_entries(|es| es[0].last_spawn_ms = 0);
    on_timer();
    assert_eq!(fake.scripts.borrow().len(), 2, "started again");
    assert!(fake.scripts.borrow()[1].ends_with(&format!(" {port}")));
}

#[test]
fn a_port_the_relay_cannot_listen_on_is_reported() {
    let (_host, project) = setup(vec![spring("s", "java-main")]);
    let fake = install_fake();
    start_with(&project, "s", false, Watch::Network).unwrap();
    relay(&fake, &["!error Address already in use".into()]);
    on_timer();
    let err = with_entry(ROOT, "s", |e| e.last_error.clone()).flatten().unwrap();
    assert!(err.contains("could not listen") && err.contains("Address already in use"), "{err}");
}

#[test]
fn limits_keep_the_newest_exchanges_and_evict_old_bodies() {
    let (_host, project) = setup(vec![spring("s", "java-main")]);
    install_fake();
    start_with(&project, "s", false, Watch::Network).unwrap();
    with_entry(ROOT, "s", |e| {
        for i in 0..(MAX_EXCHANGES + 5) {
            apply(e, start_msg(&i.to_string(), "GET", "http://x/"));
        }
        assert_eq!(e.exchanges.len(), MAX_EXCHANGES);
        assert!(!e.exchanges.contains_key("0") && e.exchanges.contains_key("5"));
        assert_eq!(e.removed.len(), 5);
        // Bodies over the budget: the oldest lose their text first.
        let big = "x".repeat(MAX_BODY_BYTES / 3 + 1);
        for x in ["5", "6", "7"] {
            apply(e, end_msg(x, 200, Some(&big)));
        }
        assert!(e.body_bytes <= MAX_BODY_BYTES);
        assert_eq!(e.exchanges["5"]["responseBody"]["evicted"], true);
        assert!(e.exchanges["5"]["responseBody"]["text"].is_null());
        assert!(e.exchanges["7"]["responseBody"]["text"].is_string());
    })
    .unwrap();
}

#[test]
fn restart_keeps_the_network_monitor() {
    let (host, project) = setup(vec![spring("s", "java-main")]);
    install_fake();
    let op = start_with(&project, "s", false, Watch::Network).unwrap();
    on_event(&ev("run-started", json!({"id":op,"config":"rcm-s","debug":false})));
    restart(&project, "s").unwrap();
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-s","status":143,"killed":true})));
    assert_eq!(starts(&host).len(), 2);
    let rec = RunState::load(ROOT).get("s").cloned().unwrap();
    assert!(rec.net_port.is_some() && rec.monitor_port.is_none());
}

#[test]
fn the_tree_offers_the_network_monitor_for_spring_boot_only() {
    let (_host, project) = setup(vec![spring("s", "java-main"), base("c", "custom-command", json!({"command":"echo","cwd":"","shell":"default","interactive":false}))]);
    install_fake();
    let tree = crate::view::tree::tree_model(&project);
    let row = |k: &str| tree["nodes"].as_array().unwrap().iter().find(|n| n["key"] == k).unwrap().clone();
    assert_eq!(row("cfg:s")["netMonitorable"], true);
    assert!(row("cfg:c").get("netMonitorable").is_none());
}

// ---- export ----

#[test]
fn har_has_the_finished_exchanges() {
    let mut a = json!({"id":"1","method":"POST","url":"http://h/p?x=1&y=a%20b+c","startTime":0,"durationMs":20.0,"ttfbMs":5.0,"status":201,
        "requestHeaders":[["Content-Type","application/json"]],"responseHeaders":[["A","b"]],"state":"complete","direction":"outbound","client":"okhttp","error":null,
        "requestBody":body("{}"),"responseBody":{"contentType":"text/plain","size":10,"captured":4,"truncated":true,"encoding":"utf8","text":"abcd","skipped":null}});
    let pending = json!({"id":"2","state":"pending","url":"http://h/","method":"GET"});
    let har = export::to_har(&[&a, &pending], "0.1.3");
    let entries = har["log"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e["startedDateTime"], "1970-01-01T00:00:00.000Z");
    assert_eq!(e["request"]["queryString"], json!([{"name":"x","value":"1"},{"name":"y","value":"a b c"}]));
    assert_eq!(e["request"]["postData"]["text"], "{}");
    assert_eq!(e["response"]["content"]["comment"], "truncated");
    assert_eq!(e["timings"], json!({"send":0,"wait":5.0,"receive":15.0}));
    assert_eq!(har["log"]["creator"]["version"], "0.1.3");
    a["startTime"] = json!(1796975846419u64);
    assert_eq!(export::iso(1796975846419.0), "2026-12-11T07:57:26.419Z");
}

#[test]
fn curl_quotes_everything_and_notes_an_omitted_body() {
    let ex = json!({"method":"PUT","url":"http://h/it's","requestHeaders":[["Host","h"],["X-A","1"]],
        "requestBody":{"text":null,"truncated":false,"skipped":"binary"}});
    assert_eq!(export::to_curl(&ex), "curl -X 'PUT' 'http://h/it'\\''s' \\\n  -H 'X-A: 1'\n# body omitted (binary)");
}

/// Real relay output: the Boot 3 fixture of `network-agent/it` run with the agent through Maven's
/// `jvmArguments` (jar under a path with a space), `/hello`, `POST /echo`, `/outbound` (RestTemplate).
#[test]
fn a_recorded_spring_boot_session_becomes_exchanges() {
    let (_host, project) = setup(vec![spring("s", "java-main")]);
    install_fake();
    start_with(&project, "s", false, Watch::Network).unwrap();
    let text = std::fs::read_to_string("tests/fixtures/netmon/boot3-relay.out").unwrap();
    with_entry(ROOT, "s", |e| {
        for line in text.lines() {
            relay_line(e, line);
        }
        assert_eq!(e.status, Status::Lost, "the session ended with the app");
        assert_eq!(e.config.as_ref().unwrap()["springBootVersion"], "3.2.12");
        let all = ordered(e);
        assert_eq!(all.len(), 6);
        assert!(all.iter().all(|x| x["state"] == "complete"));
        let echo = all.iter().find(|x| x["method"] == "POST").unwrap();
        assert_eq!(echo["requestBody"]["text"], "{\"a\":1}");
        assert_eq!(echo["responseBody"]["text"], "{\"a\":1}");
        let auth = echo["requestHeaders"].as_array().unwrap().iter().find(|h| h[0].as_str().unwrap().eq_ignore_ascii_case("authorization")).unwrap();
        assert_eq!(auth[1], "***", "masked by the agent");
        let out = all.iter().find(|x| x["direction"] == "outbound").unwrap();
        assert_eq!(out["client"], "spring-http-client");
        let parent = all.iter().find(|x| x["id"] == out["parentId"]).unwrap();
        assert!(parent["url"].as_str().unwrap().contains("/outbound?target="));
    })
    .unwrap();
}
