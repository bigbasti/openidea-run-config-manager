//! Run with Monitoring: the JMX branch of the script, the agent's life, the view and the tree.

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
    let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    platform::set_for_test(Platform::Mac);
    host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":configs}).to_string());
    let project = host.invocation().project().expect("project");
    host.set_execution_configurations(execution_list(&project));
    (host, project)
}

/// A scripted agent: what it prints per poll, what it was told, whether it was killed.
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
    TEST_AGENT.with(|t| {
        *t.borrow_mut() = Some(Box::new(move |script: &str| {
            f.scripts.borrow_mut().push(script.to_string());
            Box::new(f.clone()) as Box<dyn Agent>
        }))
    });
    fake
}

fn line(v: Value) -> Chunk {
    Chunk { stdout: format!("{v}\n"), stderr: String::new(), status: None }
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

fn batches(host: &MockHost) -> Vec<Value> {
    host.view_messages()
        .into_iter()
        .filter(|(v, _)| v == view::VIEW)
        .map(|(_, t)| serde_json::from_str::<Value>(&t).unwrap())
        .filter(|m| m["cmd"] == "batch")
        .flat_map(|m| m["messages"].as_array().cloned().unwrap_or_default())
        .collect()
}

#[test]
fn the_agent_script_uses_the_configurations_java() {
    let s = agent_script(Platform::Mac, "'/opt/jdk/bin/java'", "/d/rcm-monitor.jar", 41000, Some(8080));
    assert_eq!(s, "j='/opt/jdk/bin/java'; exec \"$j\" -jar '/d/rcm-monitor.jar' 41000 --app-port=8080");
    let s = agent_script(Platform::Linux, "", "/d/a b.jar", 41000, None);
    assert_eq!(s, "j=java; [ -n \"${JAVA_HOME:-}\" ] && j=\"$JAVA_HOME/bin/java\"; exec \"$j\" -jar '/d/a b.jar' 41000");
    let w = agent_script(Platform::Windows, "", "C:\\d\\rcm.jar", 41000, None);
    assert!(w.starts_with("$j = 'java'; if ($env:JAVA_HOME)") && w.ends_with("& $j -jar 'C:\\d\\rcm.jar' 41000"), "{w}");
}

#[test]
fn own_package_is_the_main_class_prefix() {
    let c = |v: Value| crate::model::RunConfig::from_value(v).unwrap();
    assert_eq!(own_package(&c(spring("s", "java-main"))), "de.acme.shop");
    assert_eq!(own_package(&c(base("t", "tomcat", json!({})))), "");
}

#[test]
fn run_with_monitoring_opens_jmx_in_the_start_branch() {
    let (host, project) = setup(vec![spring("s", "java-main"), spring("m", "maven")]);
    install_fake();
    start_with(&project, "s", false, Watch::Jmx).unwrap();
    let port = RunState::load(ROOT).get("s").unwrap().monitor_port.expect("a JMX port");
    assert!((40000..60000).contains(&port));
    assert_eq!(starts(&host), vec![("rcm-s".to_string(), vec!["--rcm-debug".to_string()])]);
    let script = script_of("rcm-s");
    assert!(script.contains(&format!("'-Dcom.sun.management.jmxremote.port={port}'")), "{script}");
    assert!(!script.contains("jdwp"), "monitoring without debug: no agent\n{script}");
    // A listing during the run writes the same script (the variant comes from the run record).
    execution_list(&project);
    assert_eq!(script_of("rcm-s"), script);
    assert!(host.revealed_views().contains(&view::VIEW.to_string()), "the Monitor window comes up");
    // Maven: the JMX flags join the forked application JVM's arguments, with the debug agent.
    start_with(&project, "m", true, Watch::Jmx).unwrap();
    let mport = RunState::load(ROOT).get("m").unwrap().monitor_port.unwrap();
    let m = script_of("rcm-m");
    assert!(m.contains("-Dspring-boot.run.jvmArguments=-agentlib:jdwp=") && m.contains(&format!("jmxremote.rmi.port={mport}")), "{m}");
}

#[test]
fn quarkus_and_tomcat_take_their_own_channels() {
    let q = base("q", "quarkus", json!({"launchMode":"maven","profile":"","jdkPath":"","mavenPath":"","gradleCommand":"./gradlew","gradlePath":"","buildRoot":"","debugPort":5005}));
    let t = base("t", "tomcat", json!({"tomcatHome":"/opt/tomcat","jdkPath":"","httpPort":8080,"jmxPort":9010,"buildProjectPath":"","buildRoot":"","buildTool":"none","artifactPath":"/p/app.war","artifactKind":"war","applicationContext":"/","vmOptions":""}));
    let (_host, project) = setup(vec![q, t]);
    install_fake();
    start_with(&project, "q", false, Watch::Jmx).unwrap();
    let qport = RunState::load(ROOT).get("q").unwrap().monitor_port.unwrap();
    let qs = script_of("rcm-q");
    assert!(qs.contains(&format!("-Djvm.args=-Dcom.sun.management.jmxremote=true -Dcom.sun.management.jmxremote.port={qport}")), "{qs}");
    // Tomcat with its own jmxPort: monitored there, no second set of flags.
    start_with(&project, "t", false, Watch::Jmx).unwrap();
    assert_eq!(RunState::load(ROOT).get("t").unwrap().monitor_port, Some(9010));
    let ts = script_of("rcm-t");
    assert!(!ts.contains("jmxremote.rmi.port"), "{ts}");
}

#[test]
fn types_without_a_jvm_cannot_be_monitored() {
    let (host, project) = setup(vec![base("n", "npm", json!({"scriptName":"dev","packageManager":"npm","nodePath":""}))]);
    assert_eq!(start_with(&project, "n", false, Watch::Jmx).unwrap_err(), "Monitoring is not supported for npm / Node.js configurations.");
    assert!(starts(&host).is_empty());
}

#[test]
fn the_agent_feeds_the_view_and_the_tree_and_ends_with_the_run() {
    let (host, project) = setup(vec![spring("s", "java-main")]);
    let fake = install_fake();
    let op = start_with(&project, "s", false, Watch::Jmx).unwrap();
    let port = RunState::load(ROOT).get("s").unwrap().monitor_port.unwrap();
    on_event(&ev("run-started", json!({"id":op,"config":"rcm-s","debug":false})));
    fake.out.borrow_mut().push_back(line(json!({"type":"metrics","t":1,"heapUsed":256.0*1024.0*1024.0,"cpuLoad":0.125})));
    fake.out.borrow_mut().push_back(line(json!({"type":"histogram","rows":[]})));
    on_timer(); // starts the agent
    let script = fake.scripts.borrow()[0].clone();
    assert!(script.starts_with("j='/opt/jdk/bin/java'; exec \"$j\" -jar ") && script.ends_with(&format!(" {port}")), "{script}");
    on_timer(); // the fake prints one line per poll
    on_timer();
    let msgs = batches(&host);
    assert!(msgs.iter().any(|m| m["cmd"] == "monitor.tick" && m["metrics"]["cpuLoad"] == 0.125), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m["cmd"] == "monitor.histogram"));
    assert!(msgs.iter().any(|m| m["cmd"] == "monitor.status" && m["status"] == "live"));
    assert_eq!(summary(ROOT, "s").as_deref(), Some("256 MB  12.5%"));
    let tree = crate::view::tree::tree_model(&project);
    let row = tree["nodes"].as_array().unwrap().iter().find(|n| n["key"] == "cfg:s").unwrap().clone();
    assert_eq!(row["monitored"], true);
    assert!(row["description"].as_str().unwrap_or("").ends_with("256 MB  12.5%"), "{row}");

    // The view's commands reach the agent's stdin.
    let send_view = |msg: Value| Main.handle(view::VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
    send_view(json!({"cmd":"monitor.requestThreadDump","configId":"s","tid":7}));
    send_view(json!({"cmd":"monitor.setLogLevel","configId":"s","name":"de.acme","level":"DEBUG"}));
    send_view(json!({"cmd":"monitor.setHistogramPaused","configId":"s","paused":true}));
    assert_eq!(*fake.written.borrow(), vec!["thread-dump 7\n", "set-log-level de.acme DEBUG\n", "histogram-pause\n"]);
    // A heap dump asks where to save it.
    host.answer_next_prompt(Some(&["/tmp/x.hprof"]));
    send_view(json!({"cmd":"monitor.saveHeapDump","configId":"s"}));
    assert_eq!(fake.written.borrow().last().unwrap(), "dump /tmp/x.hprof\n");

    // The run ends: the agent is stopped and the view told.
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-s","status":0,"killed":false})));
    on_timer();
    assert!(*fake.killed.borrow());
    assert!(!is_monitored(ROOT, "s"));
    assert!(batches(&host).iter().any(|m| m["cmd"] == "monitor.ended"));
}

#[test]
fn an_agent_that_gives_up_is_started_again_while_the_run_is_up() {
    let (_host, project) = setup(vec![spring("s", "java-main")]);
    let fake = install_fake();
    start_with(&project, "s", false, Watch::Jmx).unwrap();
    on_timer();
    assert_eq!(fake.scripts.borrow().len(), 1);
    // JMX not up within the agent's 10 s: it reports and exits.
    fake.out.borrow_mut().push_back(Chunk { stdout: format!("{}\n", json!({"type":"error","message":"connect refused"})), stderr: String::new(), status: Some(1) });
    on_timer();
    with_entries(|es| es[0].last_spawn_ms = 0);
    on_timer();
    assert_eq!(fake.scripts.borrow().len(), 2, "started again");
}

#[test]
fn restart_monitors_again() {
    let (host, project) = setup(vec![spring("s", "java-main")]);
    install_fake();
    let op = start_with(&project, "s", false, Watch::Jmx).unwrap();
    on_event(&ev("run-started", json!({"id":op,"config":"rcm-s","debug":false})));
    restart(&project, "s").unwrap();
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-s","status":143,"killed":true})));
    let all = starts(&host);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1].1, vec!["--rcm-debug".to_string()]);
    assert!(RunState::load(ROOT).get("s").unwrap().monitor_port.is_some());
}

#[test]
fn the_tree_offers_monitoring_in_the_menu_only() {
    let (host, _project) = setup(vec![spring("s", "java-main"), base("c", "custom-command", json!({"command":"echo","cwd":"","shell":"default","interactive":false}))]);
    install_fake();
    let send = |msg: Value| Main.handle(crate::view::VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
    send(json!({"cmd":"ready"}));
    let nodes = || {
        let (_, t) = host.view_messages().into_iter().rev().find(|(v, _)| v == crate::view::VIEW).unwrap();
        serde_json::from_str::<Value>(&t).unwrap()["model"]["nodes"].clone()
    };
    let row = |nodes: &Value, k: &str| nodes.as_array().unwrap().iter().find(|n| n["key"] == k).unwrap().clone();
    let n = nodes();
    assert_eq!(row(&n, "cfg:s")["monitorable"], true);
    assert!(!row(&n, "cfg:s")["actions"].as_array().unwrap().iter().any(|a| a.as_str().unwrap().contains("monitor")));
    assert!(row(&n, "cfg:c").get("monitorable").is_none());
    send(json!({"cmd":"action","action":"run-monitored","key":"cfg:s"}));
    assert_eq!(starts(&host), vec![("rcm-s".to_string(), vec!["--rcm-debug".to_string()])]);
    assert!(RunState::load(ROOT).get("s").unwrap().monitor_port.is_some());
    send(json!({"cmd":"action","action":"open-monitor","key":"cfg:s"}));
}
