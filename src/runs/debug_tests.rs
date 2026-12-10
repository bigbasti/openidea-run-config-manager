//! Debug starts: what the IDE is asked to start, the script branch, restarts and chains.

use openidea_plugin::mock::MockHost;
use openidea_plugin::{Debugger, Event, NotificationLevel, Project, host};
use serde_json::{Value, json};

use super::controller::{on_event, restart, start, start_as};
use super::orchestrator::start_with_deps_as;
use super::state::RunState;
use crate::caps;
use crate::launch::scripts::{execution_list, script_path};
use crate::util::platform::Platform;

const ROOT: &str = "/p";

fn base(id: &str, kind: &str, to: Value) -> Value {
    json!({"id":id,"name":id,"type":kind,"projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":to})
}

fn configs() -> Vec<Value> {
    vec![
        base("n", "npm", json!({"scriptName":"dev","packageManager":"npm","nodePath":""})),
        base("s", "spring-boot", json!({"launchMode":"java-main","buildTool":"maven","gradleCommand":"./gradlew","profiles":"","mainClass":"a.App","classpath":"c","jdkPath":"","module":"","gradlePath":"","mavenPath":"","buildRoot":""})),
        base("py", "python", json!({"launchMode":"script","pythonPath":"","scriptPath":"main.py","moduleName":"","framework":"","frameworkCommand":"","pytestArgs":"","customArgs":"","buildRoot":""})),
        base("c", "custom-command", json!({"command":"echo","cwd":"","shell":"default","interactive":false})),
    ]
}

fn setup(configs: Vec<Value>) -> (MockHost, Project) {
    let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":configs}).to_string());
    let project = host.invocation().project().expect("project");
    host.set_execution_configurations(execution_list(&project));
    (host, project)
}

fn ev(kind: &str, data: Value) -> Event {
    Event::Other { kind: kind.into(), data: data.to_string() }
}

/// `(config, args, debug)` of every start the IDE was asked for.
fn starts(host: &MockHost) -> Vec<(String, Vec<String>, bool)> {
    host.configuration_run_options().into_iter().map(|(_, c, args, o, _)| (c, args, o.debug)).collect()
}

#[test]
fn the_ide_list_carries_the_debugger_of_each_type() {
    let (_h, project) = setup(configs());
    let list = execution_list(&project);
    let debugger = |id: &str| list.iter().find(|e| e.launch.config.id == id).unwrap().launch.debugger.clone();
    assert_eq!(debugger("rcm-n"), Some(Debugger::Launch { language: "javascript".into() }));
    assert_eq!(debugger("rcm-s"), None, "the IDE's Debug cannot debug a JVM the script starts");
    assert_eq!(debugger("rcm-py"), Some(Debugger::AttachChild { kind: "python".into(), command_contains: None }));
    assert_eq!(debugger("rcm-c"), None);
}

#[test]
fn the_script_has_the_debug_branches_of_its_type() {
    let (_h, project) = setup(configs());
    execution_list(&project);
    let script = |id: &str| host::fs::read_file(&script_path(ROOT, id, Platform::Mac).unwrap()).unwrap();
    let s = script("rcm-s");
    assert!(s.contains("= '--rcm-debug' ]; then") && s.contains("suspend=n,address=127.0.0.1:5005"), "{s}");
    let py = script("rcm-py");
    assert!(py.contains("'debugpy' '--listen' '127.0.0.1:5678'"), "{py}");
    for plain in ["rcm-n", "rcm-c"] {
        assert!(!script(plain).contains("rcm-debug"), "{plain}");
    }
}

#[test]
fn debug_of_npm_is_a_host_debug_start() {
    let (host, project) = setup(configs());
    start_as(&project, "n", true).unwrap();
    assert_eq!(starts(&host), vec![("rcm-n".to_string(), vec![], true)]);
    assert!(RunState::load(ROOT).get("n").unwrap().debug);
    assert!(host.notifications().is_empty(), "nothing to attach by hand");
}

#[test]
fn debug_of_a_jvm_runs_the_listen_branch_and_says_where_to_attach() {
    let (host, project) = setup(configs());
    start_as(&project, "s", true).unwrap();
    assert_eq!(starts(&host), vec![("rcm-s".to_string(), vec!["--rcm-debug".to_string()], false)]);
    let n = host.notifications();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].level, NotificationLevel::Info);
    assert!(n[0].body.contains("127.0.0.1:5005") && n[0].body.contains("Attach to Process"), "{}", n[0].body);
}

#[test]
fn debug_of_a_type_without_debugger_is_refused() {
    let (host, project) = setup(configs());
    assert_eq!(start_as(&project, "c", true).unwrap_err(), "Debug is not supported for Custom Command configurations.");
    assert!(starts(&host).is_empty());
    assert!(RunState::load(ROOT).get("c").is_none());
}

#[test]
fn a_listen_branch_that_cannot_be_built_fails_the_start() {
    let go = base("g", "go", json!({"launchMode":"test","goPath":"","packagePath":"","testArgs":"./...","outputPath":"","customArgs":"","buildRoot":"","race":false}));
    let (host, project) = setup(vec![go]);
    let e = start_as(&project, "g", true).unwrap_err();
    assert!(e.contains("IDE's Debug action"), "{e}");
    assert!(starts(&host).is_empty());
    assert!(RunState::load(ROOT).get("g").is_none());
}

#[test]
fn restart_debugs_again_and_a_plain_start_does_not() {
    let (host, project) = setup(configs());
    let op = start_as(&project, "s", true).unwrap();
    on_event(&ev("run-started", json!({"id":op,"config":"rcm-s","debug":false})));
    restart(&project, "s").unwrap();
    on_event(&ev("run-exited", json!({"id":op,"config":"rcm-s","status":143,"killed":true})));
    let all = starts(&host);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1].1, vec!["--rcm-debug".to_string()]);
    assert!(RunState::load(ROOT).get("s").unwrap().debug);
    start(&project, "c").unwrap();
    assert!(!RunState::load(ROOT).get("c").unwrap().debug);
}

#[test]
fn a_debug_run_started_by_the_ide_is_marked() {
    let (_h, project) = setup(configs());
    let op = start(&project, "py").unwrap();
    on_event(&ev("run-started", json!({"id":op,"config":"rcm-py","debug":true})));
    assert!(RunState::load(ROOT).get("py").unwrap().debug);
}

#[test]
fn debug_with_dependencies_debugs_only_the_configuration_itself() {
    let mut s = configs().remove(1);
    s["dependsOn"] = json!([{"ref":"rcm:c","delaySeconds":0}]);
    let c = configs().remove(3);
    let (host, project) = setup(vec![s, c]);
    start_with_deps_as(&project, "s", true).unwrap();
    assert_eq!(starts(&host), vec![("rcm-c".to_string(), vec![], false)], "the dependency runs plainly first");
    let op = host.configuration_run_options()[0].0.clone();
    on_event(&ev("run-started", json!({"id":op,"config":"rcm-c","debug":false})));
    let all = starts(&host);
    assert_eq!(all.last().unwrap(), &("rcm-s".to_string(), vec!["--rcm-debug".to_string()], false), "{all:?}");
}
