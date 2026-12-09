//! Tool window tests: the tree model the page receives and the page's actions.

use openidea_plugin::mock::MockHost;
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{Event, FilesChanged, Plugin, Project};
use serde_json::{json, Value};

use super::*;
use crate::caps;
use crate::model::RunFile;
use crate::runs::{RunPhase, RunRecord, RunState};
use crate::util::hash::fnv1a64_hex;
use crate::util::platform::{self, Platform};
use crate::Main;

const ROOT: &str = "/p";

fn cc(id: &str, group: Option<&str>) -> Value {
    let mut v = json!({"id":id,"name":format!("Cfg {id}"),"type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":"echo","cwd":"","shell":"default","interactive":false}});
    if let Some(g) = group {
        v["group"] = json!(g);
    }
    v
}

fn of_type(id: &str, kind: &str) -> Value {
    let mut v = cc(id, None);
    v["type"] = json!(kind);
    v["typeOptions"] = json!({});
    v
}

fn host_with(file: Value) -> (MockHost, Project) {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "events", "storage", "process:sh"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    platform::set_for_test(Platform::Mac);
    host.add_file(".vscode/run.json", &format!("{}\n", serde_json::to_string_pretty(&file).unwrap()));
    let project = host.invocation().project().expect("project");
    (host, project)
}

fn setup(configs: Vec<Value>) -> (MockHost, Project) {
    host_with(json!({"version":"1.1.0","configurations":configs}))
}

/// The model of the last `tree` message posted to the tool window.
fn last_tree(host: &MockHost) -> Value {
    let (view, text) = host.view_messages().into_iter().rev().find(|(v, _)| v == VIEW).expect("a message to the tree");
    assert_eq!(view, "configs");
    let msg: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(msg["cmd"], "tree");
    msg["model"].clone()
}

fn nodes(model: &Value) -> Vec<Value> {
    model["nodes"].as_array().unwrap().clone()
}

fn node(model: &Value, key: &str) -> Value {
    nodes(model).into_iter().find(|n| n["key"] == key).unwrap_or_else(|| panic!("no node {key} in {model:#}"))
}

fn keys(model: &Value) -> Vec<String> {
    nodes(model).iter().map(|n| n["key"].as_str().unwrap().to_string()).collect()
}

fn send(host: &MockHost, msg: Value) {
    Main.handle(VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
}

fn action(host: &MockHost, action: &str, key: &str) {
    send(host, json!({"cmd":"action","action":action,"key":key}));
}

fn file(project: &Project) -> RunFile {
    RunFile::parse(&project.read_file(".vscode/run.json").unwrap()).unwrap()
}

fn set_phase(id: &str, phase: RunPhase, exit_status: Option<i32>) {
    let mut st = RunState::load(ROOT);
    let mut rec = RunRecord::new(id, &format!("rcm-{id}"), phase);
    rec.op_id = format!("op-{id}");
    rec.exit_status = exit_status;
    st.upsert(rec);
    st.save();
}

#[test]
fn tree_groups_nested_and_ordered() {
    let (host, project) = host_with(json!({
        "version": "1.1.0",
        "groups": ["Empty"],
        "configurations": [cc("a", None), of_type("s", "spring-boot"), cc("d", Some("Backend")), cc("b", None), cc("e", Some("Backend/API"))]
    }));
    let m = tree_model(&project);
    assert_eq!(
        keys(&m),
        ["type:custom-command", "cfg:a", "cfg:b", "cfg:s", "grp:Backend", "grp:Backend/API", "cfg:e", "cfg:d", "grp:Empty"]
    );
    let t = node(&m, "type:custom-command");
    assert_eq!((t["kind"].as_str(), t["label"].as_str(), t["description"].as_str()), (Some("type"), Some("Custom Command"), Some("(2)")));
    assert_eq!(t["icon"], "bash");
    assert_eq!(t["expanded"], true);
    assert_eq!(node(&m, "cfg:a")["parent"], "type:custom-command");
    assert!(node(&m, "cfg:s").get("parent").is_none());
    let backend = node(&m, "grp:Backend");
    assert_eq!((backend["label"].as_str(), backend["description"].as_str(), backend["icon"].as_str()), (Some("Backend"), Some("(2)"), Some("folder")));
    assert_eq!(backend["actions"], json!(["add-item", "run-group-sequential"]));
    assert_eq!(backend["children"], true);
    let api = node(&m, "grp:Backend/API");
    assert_eq!((api["label"].as_str(), api["parent"].as_str(), api["description"].as_str()), (Some("API"), Some("grp:Backend"), Some("(1)")));
    assert_eq!(node(&m, "cfg:e")["parent"], "grp:Backend/API");
    assert_eq!(node(&m, "grp:Empty")["description"], "(0)");
    assert_eq!(node(&m, "cfg:a")["buildActions"], json!([]));
    assert_eq!(m["status"]["kind"], "ok");
    assert_eq!(m["platform"], "mac");
    assert_eq!(m["anyRunning"], false);
    assert_eq!(m["root"], ROOT);
    drop(host);
}

#[test]
fn tree_shows_invalid_and_broken() {
    let mut bad = cc("x", None);
    bad["type"] = json!("nope");
    let (host, project) = setup(vec![cc("a", None), bad]);
    let m = tree_model(&project);
    let n = node(&m, "bad:1");
    assert_eq!(n["kind"], "invalid");
    assert_eq!(n["label"], "Cfg x");
    assert_eq!(n["description"], "(invalid — unknown type \"nope\")");
    assert_eq!(n["icon"], "warning");
    assert_eq!(n["actions"], json!(["fix", "open", "edit", "delete"]));
    let tip = n["tooltip"].as_str().unwrap();
    assert!(tip.starts_with("unknown type \"nope\"\n\n{"), "{tip}");
    assert_eq!(keys(&m), ["cfg:a", "bad:1"]);

    host.add_file(".vscode/run.json", "{");
    let m = tree_model(&project);
    assert_eq!(m["status"]["kind"], "broken");
    assert!(m["status"]["error"].as_str().unwrap().starts_with("Invalid JSON"));
    // The last good list stays shown (and runnable).
    assert_eq!(node(&m, "cfg:a")["actions"], json!(["run", "edit", "clone", "delete"]));
}

#[test]
fn missing_file_status() {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "events", "storage", "process:sh"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    let project = host.invocation().project().unwrap();
    let m = tree_model(&project);
    assert_eq!(m["status"]["kind"], "missing");
    assert_eq!(m["nodes"], json!([]));
}

#[test]
fn no_shell_status_when_capability_missing() {
    let (host, project) = setup(vec![cc("a", None)]);
    caps::set(&[]);
    let m = tree_model(&project);
    assert_eq!(m["status"]["kind"], "no-shell");
    assert_eq!(keys(&m), ["cfg:a"]);
    platform::set_for_test(Platform::Windows);
    caps::set(&["process:sh".to_string()]);
    let m = tree_model(&project);
    assert_eq!((m["status"]["kind"].as_str(), m["platform"].as_str()), (Some("no-shell"), Some("windows")));
    caps::set(&["process:powershell".to_string()]);
    assert_eq!(tree_model(&project)["status"]["kind"], "ok");
    send(&host, json!({"cmd":"toolbar","id":"permissions"}));
    assert_eq!(host.opened_permissions(), 1);
}

#[test]
fn state_descriptions_match_vscode() {
    let idle = json!(["run", "edit", "clone", "delete"]);
    let live = json!(["restart", "stop", "edit", "clone", "delete"]);
    let cases = [
        (RunPhase::Queued, None, Some("Queued"), &idle),
        (RunPhase::Preparing, None, Some("Preparing…"), &live),
        (RunPhase::Starting, None, Some("Starting…"), &live),
        (RunPhase::Running, None, None, &live),
        (RunPhase::Rebuilding, None, Some("Rebuilding…"), &live),
        (RunPhase::Failed, None, Some("Failed"), &live),
        (RunPhase::Failed, Some(3), Some("Failed"), &idle),
        (RunPhase::Skipped, None, Some("Skipped"), &idle),
    ];
    for (phase, exit, desc, actions) in cases {
        let (_host, project) = setup(vec![cc("a", None), cc("b", Some("G"))]);
        set_phase("a", phase, exit);
        let m = tree_model(&project);
        let n = node(&m, "cfg:a");
        let state = serde_json::to_value(phase).unwrap();
        assert_eq!(n["state"], state, "{phase:?}");
        assert_eq!(n["description"].as_str(), desc, "{phase:?}");
        assert_eq!(&n["actions"], actions, "{phase:?}");
        assert_eq!(m["anyRunning"], *actions == live, "{phase:?}");
        assert!(node(&m, "cfg:b").get("state").is_none());
        assert_eq!(node(&m, "grp:G")["description"], "(1)");
    }
}

#[test]
fn exited_failure_shows_once_live_failure_stays() {
    let (host, project) = setup(vec![cc("a", None), cc("b", None)]);
    set_phase("a", RunPhase::Failed, Some(1));
    set_phase("b", RunPhase::Failed, None);
    push_tree(&project);
    let m = last_tree(&host);
    assert_eq!(node(&m, "cfg:a")["description"], "Failed");
    assert_eq!(node(&m, "cfg:b")["description"], "Failed");
    push_tree(&project);
    let m = last_tree(&host);
    assert!(node(&m, "cfg:a").get("state").is_none());
    assert_eq!(node(&m, "cfg:b")["description"], "Failed");
}

#[test]
fn npm_brand_from_package_json() {
    let mut web = of_type("w", "npm");
    web["projectPath"] = json!("web");
    web["typeOptions"] = json!({"scriptName":"start"});
    let mut api = of_type("n", "npm");
    api["projectPath"] = json!("api");
    api["typeOptions"] = json!({"scriptName":"dev"});
    let mut vite = of_type("v", "npm");
    vite["projectPath"] = json!("ui");
    let (host, project) = setup(vec![web, api, vite, of_type("m", "maven-goal"), of_type("g", "gradle-task")]);
    host.add_file("web/package.json", r#"{"dependencies":{"react":"18"},"scripts":{"start":"serve"}}"#);
    host.add_file("api/package.json", r#"{"scripts":{"dev":"nodemon index.js"}}"#);
    host.add_file("ui/vite.config.ts", "export default {}");
    let m = tree_model(&project);
    assert_eq!(node(&m, "cfg:w")["icon"], "react");
    assert_eq!(node(&m, "cfg:n")["icon"], "node");
    assert_eq!(node(&m, "cfg:v")["icon"], "vite");
    assert_eq!(node(&m, "cfg:m")["icon"], "maven");
    assert_eq!(node(&m, "cfg:g")["icon"], "gradle");
    assert_eq!(node(&m, "type:npm")["icon"], "npm");
    assert_eq!(node(&m, "type:npm")["label"], "npm / Node.js");
}

#[test]
fn dep_rows_under_config() {
    let mut a = cc("a", None);
    a["dependsOn"] = json!([{"ref":"rcm:b","delaySeconds":5},{"ref":"launch:Attach"},{"ref":"rcm:gone"}]);
    let (_host, project) = setup(vec![a, of_type("b", "docker")]);
    set_phase("b", RunPhase::Running, None);
    let m = tree_model(&project);
    let parent = node(&m, "cfg:a");
    assert_eq!((parent["children"].as_bool(), parent["expanded"].as_bool()), (Some(true), Some(false)));
    let d = node(&m, "dep:a:0");
    assert_eq!((d["kind"].as_str(), d["parent"].as_str(), d["label"].as_str()), (Some("dep"), Some("cfg:a"), Some("Cfg b")));
    assert_eq!((d["icon"].as_str(), d["state"].as_str()), (Some("docker"), Some("running")));
    assert_eq!(d["description"], "docker · +5s · running");
    assert_eq!(d["actions"], json!(["stop"]));
    let l = node(&m, "dep:a:1");
    assert_eq!((l["label"].as_str(), l["description"].as_str(), l["actions"].clone()), (Some("launch:Attach"), Some("Not supported in OpenIDEA"), json!([])));
    let g = node(&m, "dep:a:2");
    assert_eq!((g["description"].as_str(), g["icon"].as_str()), (Some("missing dependency"), Some("warning")));
    assert_eq!(node(&m, "cfg:b")["children"], false);
}

#[test]
fn dep_row_actions_target_the_referenced_config() {
    let mut a = cc("a", None);
    a["dependsOn"] = json!([{"ref":"rcm:b"}]);
    let (host, _project) = setup(vec![a, cc("b", None)]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&host.invocation().project().unwrap()));
    action(&host, "run", "dep:a:0");
    assert_eq!(host.configuration_runs()[0].1, "rcm-b");
    assert_eq!(node(&last_tree(&host), "dep:a:0")["actions"], json!(["stop"]));
}

#[test]
fn clone_creates_copy_with_new_id() {
    let (host, project) = setup(vec![cc("a", Some("G"))]);
    host.answer_next_prompt(Some(&["Copy A"]));
    action(&host, "clone", "cfg:a");
    let (configs, _) = file(&project).configs();
    assert_eq!(configs.len(), 2);
    let copy = &configs[1];
    assert_eq!(copy.name(), "Copy A");
    assert_ne!(copy.id(), "a");
    assert_eq!(copy.id().len(), 36);
    assert_eq!(copy.id().as_bytes()[14], b'4');
    assert_eq!(copy.group(), Some("G"));
    assert_eq!(copy.opt_str("command"), "echo");
    assert!(keys(&last_tree(&host)).contains(&format!("cfg:{}", copy.id())));
    // Dismissed: nothing happens.
    action(&host, "clone", "cfg:a");
    assert_eq!(file(&project).configs().0.len(), 2);
}

#[test]
fn delete_requires_confirm() {
    let mut bad = cc("x", None);
    bad["type"] = json!("nope");
    let (host, project) = setup(vec![cc("a", None), cc("b", None), bad]);
    action(&host, "delete", "cfg:a");
    assert_eq!(file(&project).configs().0.len(), 2);
    host.answer_next_prompt(Some(&["ok"]));
    action(&host, "delete", "cfg:a");
    assert_eq!(file(&project).configs().0.iter().map(|c| c.id().to_string()).collect::<Vec<_>>(), ["b"]);
    assert!(!keys(&last_tree(&host)).contains(&"cfg:a".to_string()));
    host.answer_next_prompt(Some(&["ok"]));
    action(&host, "delete", "bad:1");
    assert!(file(&project).configs().1.is_empty());
}

#[test]
fn group_rename_moves_subgroups() {
    let (host, project) = setup(vec![cc("d", Some("Backend")), cc("e", Some("Backend/API"))]);
    host.answer_next_prompt(Some(&["Server"]));
    action(&host, "rename-group", "grp:Backend");
    let f = file(&project);
    assert_eq!(f.groups(), ["Server", "Server/API"]);
    assert_eq!(f.find("e").unwrap().group(), Some("Server/API"));
    assert!(keys(&last_tree(&host)).contains(&"grp:Server/API".to_string()));
    // A sub-folder renames its last segment only.
    host.answer_next_prompt(Some(&["Rest"]));
    action(&host, "rename-group", "grp:Server/API");
    assert_eq!(file(&project).find("e").unwrap().group(), Some("Server/Rest"));
}

#[test]
fn group_add_to_and_remove_from() {
    let (host, project) = host_with(json!({"version":"1.1.0","groups":["Ops"],"configurations":[cc("a", None)]}));
    host.answer_next_prompt(Some(&["Ops"]));
    action(&host, "add-to-group", "cfg:a");
    assert_eq!(file(&project).find("a").unwrap().group(), Some("Ops"));
    action(&host, "remove-from-group", "cfg:a");
    assert_eq!(file(&project).find("a").unwrap().group(), None);
    host.answer_next_prompt(Some(&[NEW_GROUP_KEY]));
    host.answer_next_prompt(Some(&["Ops/Night"]));
    action(&host, "add-to-group", "cfg:a");
    assert_eq!(file(&project).find("a").unwrap().group(), Some("Ops/Night"));
    host.answer_next_prompt(Some(&["ok"]));
    action(&host, "delete-group", "grp:Ops");
    let f = file(&project);
    assert_eq!(f.find("a").unwrap().group(), None);
    assert!(f.groups().is_empty());
}

#[test]
fn stop_all_confirms_and_stops_live_runs() {
    let (host, project) = setup(vec![cc("a", None), cc("b", None)]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    send(&host, json!({"cmd":"toolbar","id":"stop-all"}));
    assert!(host.notifications().is_empty(), "nothing running: no prompt, no error");
    action(&host, "run", "cfg:a");
    let op = RunState::load(ROOT).get("a").unwrap().op_id.clone();
    set_phase("b", RunPhase::Failed, Some(2));
    assert_eq!(last_tree(&host)["anyRunning"], true);
    send(&host, json!({"cmd":"toolbar","id":"stop-all"}));
    assert!(host.stopped_runs().is_empty(), "dismissed confirm");
    host.answer_next_prompt(Some(&["ok"]));
    send(&host, json!({"cmd":"toolbar","id":"stop-all"}));
    assert_eq!(host.stopped_runs(), [op]);
}

#[test]
fn open_run_json_selects_entry() {
    let mut bad = cc("x", None);
    bad["type"] = json!("nope");
    let (host, project) = setup(vec![cc("a", None), bad]);
    action(&host, "open", "bad:1");
    assert!(host.editor_text().contains("\"nope\""));
    assert!(host.notifications().is_empty());
    let text = project.read_file(".vscode/run.json").unwrap();
    assert_eq!(super::commands::entry_line_for_test(&text, 1), Some(text.lines().position(|l| l.contains("\"id\": \"x\"")).unwrap() as u32 - 1));
    // A missing run.json is created as an empty skeleton first.
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "events", "storage", "process:sh"]);
    host.set_project_root(Some(ROOT));
    send(&host, json!({"cmd":"toolbar","id":"open-run-json"}));
    assert_eq!(host.editor_text(), RunFile::empty().to_text());
}

#[test]
fn files_changed_pushes_tree() {
    let (host, _project) = setup(vec![cc("a", None)]);
    let batch = FilesChanged { project: Some(ROOT.into()), modified: vec![".vscode/run.json".into()], ..FilesChanged::default() };
    Main.handle_events(&[Event::FilesChanged(batch)], &host.invocation());
    assert_eq!(keys(&last_tree(&host)), ["cfg:a"]);
}

#[test]
fn run_events_push_tree_only_on_change() {
    let (host, project) = setup(vec![cc("a", None)]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run", "cfg:a");
    assert_eq!(node(&last_tree(&host), "cfg:a")["description"], "Starting…");
    let op = RunState::load(ROOT).get("a").unwrap().op_id.clone();
    let before = host.view_messages().len();
    let started = Event::Other { kind: "run-started".into(), data: json!({"id":op,"config":"rcm-a","debug":false}).to_string() };
    Main.handle_events(&[started], &host.invocation());
    assert_eq!(host.view_messages().len(), before + 1);
    assert_eq!(node(&last_tree(&host), "cfg:a")["state"], "running");
    Main.handle_events(&[Event::Timer("other".into())], &host.invocation());
    assert_eq!(host.view_messages().len(), before + 1);
}

#[test]
fn ready_pushes_tree() {
    let (host, _project) = setup(vec![cc("a", None)]);
    send(&host, json!({"cmd":"ready"}));
    assert_eq!(keys(&last_tree(&host)), ["cfg:a"]);
    let (_, text) = host.view_messages().pop().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["ready"], true);
    // Other pushes carry no `ready`.
    send(&host, json!({"cmd":"toolbar","id":"refresh"}));
    let (_, text) = host.view_messages().pop().unwrap();
    assert!(serde_json::from_str::<Value>(&text).unwrap().get("ready").is_none());
}

#[test]
fn expansion_persisted() {
    let (host, project) = setup(vec![cc("d", Some("Backend")), cc("e", None)]);
    assert_eq!(node(&tree_model(&project), "grp:Backend")["expanded"], true);
    send(&host, json!({"cmd":"toggle","key":"grp:Backend","expanded":false}));
    let stored = host.storage().get(&format!("expanded/{}", fnv1a64_hex(ROOT))).cloned().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&stored).unwrap(), json!({"grp:Backend":"collapsed"}));
    send(&host, json!({"cmd":"ready"}));
    assert_eq!(node(&last_tree(&host), "grp:Backend")["expanded"], false);
    send(&host, json!({"cmd":"toggle","key":"grp:Backend","expanded":true}));
    assert_eq!(node(&tree_model(&project), "grp:Backend")["expanded"], true);
}

#[test]
fn edit_and_add_notify_until_editor_exists() {
    let (host, _project) = setup(vec![cc("a", None)]);
    action(&host, "edit", "cfg:a");
    send(&host, json!({"cmd":"toolbar","id":"add"}));
    assert_eq!(host.notifications().len(), 2);
}

#[test]
fn activate_subscribes_run_json() {
    let host = MockHost::install().with_capabilities(&["project.read", "events", "storage"]);
    Main.activate(&host.context("bigbasti.run-config-manager")).unwrap();
    assert_eq!(host.path_subscriptions().get("files-changed"), Some(&vec![".vscode/run.json".to_string()]));
}

const NPM_UNSUPPORTED: &str = "Running npm / Node.js configurations isn't supported in this build yet.";

fn infos(host: &MockHost) -> Vec<String> {
    host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Info).map(|n| n.body).collect()
}

fn errors(host: &MockHost) -> Vec<String> {
    host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Error).map(|n| n.body).collect()
}

#[test]
fn unsupported_type_is_an_info_notice() {
    let (host, project) = setup(vec![of_type("n", "npm"), of_type("s", "spring-boot")]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run", "cfg:n");
    action(&host, "restart", "cfg:s");
    assert_eq!(infos(&host), [NPM_UNSUPPORTED, "Running Spring Boot configurations isn't supported in this build yet."]);
    assert!(errors(&host).is_empty());
    assert!(RunState::load(ROOT).records.is_empty(), "no record left behind");
    assert!(host.configuration_runs().is_empty());
}

#[test]
fn group_run_reports_unsupported_types_as_info() {
    let mut n1 = of_type("n1", "npm");
    n1["group"] = json!("G");
    let mut n2 = of_type("n2", "npm");
    n2["group"] = json!("G");
    let (host, project) = setup(vec![n1, n2, cc("c", Some("G"))]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run-group-parallel", "grp:G");
    assert_eq!(host.configuration_runs().len(), 1, "the supported member starts");
    assert_eq!(infos(&host), [NPM_UNSUPPORTED], "one notice per type");
    assert!(errors(&host).is_empty());
}

#[test]
fn stop_failures_are_collected() {
    let targets = vec![("a".to_string(), "Cfg a".to_string()), ("b".to_string(), "Cfg b".to_string()), ("c".to_string(), "Cfg c".to_string())];
    let stopped = std::cell::RefCell::new(Vec::new());
    let out = super::commands::stop_each(&targets, |id| {
        stopped.borrow_mut().push(id.to_string());
        if id == "b" { Ok(()) } else { Err(format!("boom {id}")) }
    });
    assert_eq!(stopped.into_inner(), ["a", "b", "c"], "a failure does not stop the others");
    assert_eq!(out.unwrap_err(), "Stop Cfg a: boom a\nStop Cfg c: boom c");
    assert_eq!(super::commands::stop_each(&targets[1..2], |_| Ok(())), Ok(()));
}

#[test]
fn stop_errors_reach_the_user() {
    // A stop that fails is shown as an error notification (the reporting path of stop-all/stop-group).
    let (host, _project) = setup(vec![cc("a", Some("G"))]);
    super::commands::report_for_test("Stop Cfg a: boom\nRunning Go configurations isn't supported in this build yet.");
    assert_eq!(errors(&host), ["Stop Cfg a: boom"]);
    assert_eq!(infos(&host), ["Running Go configurations isn't supported in this build yet."]);
}

#[test]
fn event_pushes_go_to_the_invoking_window_project_only() {
    let (host, _project) = setup(vec![cc("a", None)]);
    host.add_project("/q");
    let changed = |root: &str| Event::FilesChanged(FilesChanged { project: Some(root.into()), modified: vec![".vscode/run.json".into()], ..FilesChanged::default() });
    // Invoked from /p's window: /q's tree would only reach /p's page (which drops it).
    Main.handle_events(&[changed("/q")], &host.invocation());
    assert!(host.view_messages().is_empty());
    Main.handle_events(&[changed(ROOT)], &host.invocation());
    assert_eq!(last_tree(&host)["root"], ROOT);
    // Without a window the post reaches every window: each changed project is pushed.
    host.set_project_root(None);
    Main.handle_events(&[changed("/q")], &host.invocation());
    assert_eq!(last_tree(&host)["root"], "/q");
}

// ---- the IDE's run configuration list (fix round 2) ----

use crate::runs::reload;

/// `/p` with configs `a` and `b`, the IDE's list still empty (start_run → NotFound), and a counter of
/// "Reload Run Configurations" runs. `granted`: the optional `ide.commands`.
fn unlisted(granted: bool) -> (MockHost, Project, std::rc::Rc<std::cell::Cell<u32>>) {
    let mut caps_list = vec!["project.read", "project.write", "events", "storage", "process:sh"];
    if granted {
        caps_list.push("ide.commands");
    }
    let host = MockHost::install().with_capabilities(&caps_list);
    host.set_project_root(Some(ROOT));
    caps::set(&caps_list.iter().map(|c| c.to_string()).collect::<Vec<_>>());
    platform::set_for_test(Platform::Mac);
    crate::runs::state::set_now_for_test(10_000);
    let file = json!({"version":"1.1.0","configurations":[cc("a", None), cc("b", None)]});
    host.add_file(".vscode/run.json", &serde_json::to_string_pretty(&file).unwrap());
    let reloads = std::rc::Rc::new(std::cell::Cell::new(0));
    let r = reloads.clone();
    host.on_command(reload::RELOAD_ACTION, move |_| {
        r.set(r.get() + 1);
        Ok(None)
    });
    let project = host.invocation().project().unwrap();
    (host, project, reloads)
}

fn retry_timer(attempt: u32) -> String {
    reload::retry_timer(ROOT, "a", attempt)
}

fn fire(host: &MockHost, timer: &str) {
    let e = host.fire_timer(timer).unwrap_or_else(|| panic!("timer {timer} not armed: {:?}", host.timers()));
    Main.handle_events(&[e], &host.invocation());
}

#[test]
fn unlisted_config_reloads_ide_list_and_retries() {
    let (host, project, reloads) = unlisted(true);
    action(&host, "run", "cfg:a");
    assert_eq!(reloads.get(), 1);
    assert_eq!(host.timers().get(&retry_timer(1)), Some(&reload::RETRY_MS));
    assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Preparing);
    assert_eq!(node(&last_tree(&host), "cfg:a")["description"], "Preparing…");
    assert!(host.notifications().is_empty() && host.notifications_with_actions().is_empty());
    // The IDE has reloaded by the time the timer fires.
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    fire(&host, &retry_timer(1));
    let rec = RunState::load(ROOT).get("a").cloned().unwrap();
    assert_eq!((rec.phase, rec.op_id.is_empty()), (RunPhase::Starting, false));
    assert_eq!(host.configuration_runs()[0].1, "rcm-a");
    assert_eq!(node(&last_tree(&host), "cfg:a")["description"], "Starting…");
    assert_eq!(reloads.get(), 1);
}

#[test]
fn unlisted_config_gives_up_after_three_retries() {
    let (host, _project, reloads) = unlisted(true);
    action(&host, "run", "cfg:a");
    for attempt in 1..=3 {
        fire(&host, &retry_timer(attempt));
    }
    assert!(!host.timers().contains_key(&retry_timer(4)));
    assert!(RunState::load(ROOT).get("a").is_none());
    let errors = errors(&host);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("after reloading"), "{errors:?}");
    assert_eq!(reloads.get(), 1);
}

#[test]
fn stopped_while_waiting_for_retry_does_not_start() {
    let (host, project, _reloads) = unlisted(true);
    action(&host, "run", "cfg:a");
    action(&host, "stop", "cfg:a");
    assert!(RunState::load(ROOT).get("a").is_none());
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    fire(&host, &retry_timer(1));
    assert!(host.configuration_runs().is_empty());
}

#[test]
fn unlisted_config_without_grant_shows_reload_hint() {
    let (host, _project, reloads) = unlisted(false);
    action(&host, "run", "cfg:a");
    assert_eq!(reloads.get(), 0);
    assert!(host.timers().is_empty());
    assert!(RunState::load(ROOT).records.is_empty());
    let hints = host.notifications_with_actions();
    assert_eq!(hints.len(), 1);
    let hint = format!("{:?}", hints[0]);
    assert!(hint.contains("Reload Run Configurations") && hint.contains("\"permissions\""), "{hint}");
    assert!(errors(&host).is_empty());
    // A group run shows the hint once, not per member.
    let (host, _project, _) = unlisted(false);
    let mut st_file = RunFile::parse(&host.invocation().project().unwrap().read_file(".vscode/run.json").unwrap()).unwrap();
    st_file.set_group("a", Some("G"));
    st_file.set_group("b", Some("G"));
    host.add_file(".vscode/run.json", &st_file.to_text());
    action(&host, "run-group-parallel", "grp:G");
    assert_eq!(host.notifications_with_actions().len(), 1);
    assert!(errors(&host).is_empty());
    // The button's command opens the permissions.
    Main.run_command("permissions", &host.invocation(), None).unwrap();
    assert_eq!(host.opened_permissions(), 1);
}

#[test]
fn run_json_change_reloads_ide_list_debounced() {
    let (host, _project, reloads) = unlisted(true);
    let changed = || Event::FilesChanged(FilesChanged { project: Some(ROOT.into()), modified: vec![".vscode/run.json".into()], ..FilesChanged::default() });
    Main.handle_events(&[changed()], &host.invocation());
    Main.handle_events(&[changed()], &host.invocation());
    assert_eq!(reloads.get(), 1, "debounced within 1 s");
    crate::runs::state::set_now_for_test(10_000 + reload::DEBOUNCE_MS);
    Main.handle_events(&[changed()], &host.invocation());
    assert_eq!(reloads.get(), 2);
    crate::runs::state::set_now_for_test(20_000);
    send(&host, json!({"cmd":"ready"}));
    assert_eq!(reloads.get(), 3, "opening the window reloads too");
}

#[test]
fn no_reload_without_grant_or_when_it_fails() {
    let (host, _project, reloads) = unlisted(false);
    let changed = Event::FilesChanged(FilesChanged { project: Some(ROOT.into()), modified: vec![".vscode/run.json".into()], ..FilesChanged::default() });
    Main.handle_events(&[changed], &host.invocation());
    send(&host, json!({"cmd":"ready"}));
    assert_eq!(reloads.get(), 0);
    // Granted, but the IDE action fails: logged, nothing breaks.
    let (host, _project, _) = unlisted(true);
    host.on_command(reload::RELOAD_ACTION, |_| Err(openidea_plugin::Error::Failed("boom".into())));
    send(&host, json!({"cmd":"ready"}));
    assert!(host.logs().iter().any(|(_, m)| m.contains("boom")));
    assert_eq!(keys(&last_tree(&host)), ["type:custom-command", "cfg:a", "cfg:b"]);
}

#[test]
fn run_with_dependencies_and_sequential_group_go_through_the_chain() {
    let mut a = cc("a", Some("G"));
    a["dependsOn"] = json!([{"ref":"rcm:b","delaySeconds":0}]);
    let (host, project) = setup(vec![a, cc("b", None), cc("c", Some("G"))]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run", "cfg:a");
    assert_eq!(host.configuration_runs().len(), 1);
    assert_eq!(node(&last_tree(&host), "cfg:a")["state"], "queued");
    action(&host, "stop", "cfg:a");
    assert!(RunState::load(ROOT).get("a").is_none(), "stopping a queued run drops it");
    let op = RunState::load(ROOT).get("b").unwrap().op_id.clone();
    let started = Event::Other { kind: "run-started".into(), data: json!({"id":op,"config":"rcm-b","debug":false}).to_string() };
    Main.handle_events(&[started], &host.invocation());
    assert_eq!(host.configuration_runs().len(), 1, "the cancelled root is not started");
    action(&host, "stop", "cfg:b");
    action(&host, "run-group-sequential", "grp:G");
    assert!(infos(&host).is_empty(), "no 'not available' notice");
    assert_eq!(node(&last_tree(&host), "cfg:c")["state"], "queued");
}
