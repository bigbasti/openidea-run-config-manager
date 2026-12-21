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
    // M3: a queued row can be stopped (and Stop All covers it).
    let queued = json!(["stop", "edit", "clone", "delete"]);
    let cases = [
        (RunPhase::Queued, None, Some("Queued"), &queued),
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
        assert_eq!(m["anyRunning"], *actions != idle, "{phase:?}");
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
fn failed_http_request_shows_its_status_class() {
    let (host, project) = setup(vec![of_type("h4", "http-request"), of_type("h5", "http-request"), of_type("h0", "http-request")]);
    for (id, status) in [("h4", Some(404)), ("h5", Some(503)), ("h0", None)] {
        set_phase(id, RunPhase::Failed, Some(22));
        let mut st = RunState::load(ROOT);
        let r = st.get_mut(id).unwrap();
        r.kind = "http-request".into();
        r.http_status = status;
        st.save();
    }
    push_tree(&project);
    let m = last_tree(&host);
    assert_eq!(node(&m, "cfg:h4")["description"], "4xx");
    assert_eq!(node(&m, "cfg:h5")["description"], "Failed");
    assert_eq!(node(&m, "cfg:h0")["description"], "Failed");
    assert!(node(&m, "cfg:h4")["tooltip"].as_str().unwrap().contains("The server answered HTTP 404."));
    assert!(node(&m, "cfg:h0")["tooltip"].as_str().unwrap().contains("Exited with code 22."));
}

#[test]
fn http_request_with_an_assert_script_says_so_in_its_tooltip() {
    let mut with = of_type("w", "http-request");
    with["typeOptions"] = json!({"assertScript": "return true"});
    let (host, project) = setup(vec![with, of_type("n", "http-request")]);
    push_tree(&project);
    let m = last_tree(&host);
    assert!(node(&m, "cfg:w")["tooltip"].as_str().unwrap().contains("Assert scripts aren't run in OpenIDEA yet"));
    assert!(!node(&m, "cfg:n")["tooltip"].as_str().unwrap().contains("Assert scripts"));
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

/// M3: Stop All cancels dependency chains that are still starting, and a Queued row has Stop.
#[test]
fn stop_all_cancels_chains_and_queued_rows_can_be_stopped() {
    let mut a = cc("a", None);
    a["dependsOn"] = json!([{"ref":"rcm:b","delaySeconds":0}]);
    let mut c = cc("c", None);
    c["dependsOn"] = json!([{"ref":"rcm:d","delaySeconds":0}]);
    let (host, project) = setup(vec![a, cc("b", None), c, cc("d", None)]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run", "cfg:a");
    action(&host, "run", "cfg:c");
    let queued = node(&last_tree(&host), "cfg:a");
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["actions"], json!(["stop", "edit", "clone", "delete"]));
    // Stop on the queued root cancels its chain.
    action(&host, "stop", "cfg:c");
    assert!(RunState::load(ROOT).get("c").is_none());
    host.answer_next_prompt(Some(&["ok"]));
    send(&host, json!({"cmd":"toolbar","id":"stop-all"}));
    assert!(host.storage().keys().all(|k| !k.starts_with("orch/")), "chains cancelled");
    let op_b = RunState::load(ROOT).get("b").unwrap().op_id.clone();
    let exit = Event::Other { kind: "run-exited".into(), data: json!({"id":op_b,"config":"rcm-b","status":143,"killed":true}).to_string() };
    Main.handle_events(&[exit], &host.invocation());
    assert_eq!(host.configuration_runs().len(), 2, "b and d only: a is not started after Stop All");
    assert!(host.notifications().iter().all(|n| n.level != openidea_plugin::NotificationLevel::Error), "no 'failed' toast");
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
    // I3: output that changes nothing shown costs no run-state reads beyond locating the run, and
    // no tree push.
    caps::set(&["process:sh".to_string(), "run.output".to_string()]);
    crate::util::calls::reset();
    for i in 0..10 {
        let out = Event::Other { kind: "run-output".into(), data: json!({"runId":op,"configId":"rcm-a","stream":"stdout","text":format!("x{i}\ny")}).to_string() };
        Main.handle_events(&[out], &host.invocation());
    }
    assert!(crate::util::calls::count("state_load") <= 10, "loads: {}", crate::util::calls::count("state_load"));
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
fn edit_opens_the_editor_dialog() {
    let (host, _project) = setup(vec![cc("a", None)]);
    action(&host, "edit", "cfg:a");
    assert_eq!(host.revealed_views(), ["editor"]);
    assert!(host.notifications().is_empty());
}

#[test]
fn activate_subscribes_run_json_and_openidea_run_toml() {
    let host = MockHost::install().with_capabilities(&["project.read", "events", "storage"]);
    Main.activate(&host.context("bigbasti.run-config-manager")).unwrap();
    let want: Vec<String> = [".vscode/run.json", ".openidea/run.toml", ".openidea/run.local.toml"].map(String::from).to_vec();
    assert_eq!(host.path_subscriptions().get("files-changed"), Some(&want));
}

const HTTP_UNSUPPORTED: &str = "Running HTTP Requests configurations isn't supported in this build yet.";

fn infos(host: &MockHost) -> Vec<String> {
    host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Info).map(|n| n.body).collect()
}

fn errors(host: &MockHost) -> Vec<String> {
    host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Error).map(|n| n.body).collect()
}

#[test]
fn unsupported_type_is_an_info_notice() {
    crate::adapters::hide_for_test("http-request");
    let (host, project) = setup(vec![of_type("n", "http-request"), of_type("s", "http-request")]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run", "cfg:n");
    action(&host, "restart", "cfg:s");
    assert_eq!(infos(&host), [HTTP_UNSUPPORTED, HTTP_UNSUPPORTED]);
    assert!(errors(&host).is_empty());
    assert!(RunState::load(ROOT).records.is_empty(), "no record left behind");
    assert!(host.configuration_runs().is_empty());
}

#[test]
fn group_run_reports_unsupported_types_as_info() {
    crate::adapters::hide_for_test("http-request");
    let mut n1 = of_type("n1", "http-request");
    n1["group"] = json!("G");
    let mut n2 = of_type("n2", "http-request");
    n2["group"] = json!("G");
    let (host, project) = setup(vec![n1, n2, cc("c", Some("G"))]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run-group-parallel", "grp:G");
    assert_eq!(host.configuration_runs().len(), 1, "the supported member starts");
    assert_eq!(infos(&host), [HTTP_UNSUPPORTED], "one notice per type");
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
    let (host, project) = setup(vec![cc("a", Some("G"))]);
    super::commands::report_for_test(&project, "Stop Cfg a: boom\nRunning Docker configurations isn't supported in this build yet.");
    assert_eq!(errors(&host), ["Stop Cfg a: boom"]);
    assert_eq!(infos(&host), ["Running Docker configurations isn't supported in this build yet."]);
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

// ---- configurations the IDE has not listed yet (fix round: hint + terminal fallback) ----

use crate::runs::unlisted;

/// `/p` with configs `a` and `b`, the IDE's list still empty (start_run → NotFound). `ide.commands`
/// is granted and "Reload Run Configurations" counted, to prove the plugin never runs it.
fn unlisted_host(p: Platform) -> (MockHost, Project, std::rc::Rc<std::cell::Cell<u32>>) {
    let caps_list = ["project.read", "project.write", "events", "storage", "process:sh", "process:powershell", "ide.commands"];
    let host = MockHost::install().with_capabilities(&caps_list);
    host.set_project_root(Some(ROOT));
    caps::set(&caps_list.iter().map(|c| c.to_string()).collect::<Vec<_>>());
    platform::set_for_test(p);
    crate::runs::state::set_now_for_test(10_000);
    let file = json!({"version":"1.1.0","configurations":[cc("a", Some("G")), cc("b", Some("G"))]});
    host.add_file(".vscode/run.json", &serde_json::to_string_pretty(&file).unwrap());
    let reloads = std::rc::Rc::new(std::cell::Cell::new(0));
    let r = reloads.clone();
    host.on_command("run.reloadConfigs", move |_| {
        r.set(r.get() + 1);
        Ok(None)
    });
    let project = host.invocation().project().unwrap();
    (host, project, reloads)
}

fn hints(host: &MockHost) -> Vec<openidea_plugin::mock::ActionNotification> {
    host.project_notifications().into_iter().map(|(root, n)| {
        assert_eq!(root, ROOT);
        n
    }).collect()
}

#[test]
fn unlisted_config_shows_one_hint_with_run_in_terminal() {
    let (host, _project, reloads) = unlisted_host(Platform::Mac);
    action(&host, "run", "cfg:a");
    assert_eq!(reloads.get(), 0, "never runs the IDE action (it deadlocks the host)");
    assert!(host.refreshed_run_configurations().contains(&Some(ROOT.to_string())), "asks the IDE to list it (API 1.24, asynchronous)");
    assert!(host.timers().is_empty(), "no retry timers");
    assert!(RunState::load(ROOT).records.is_empty(), "the Preparing record is removed");
    let h = hints(&host);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].notification.level, openidea_plugin::NotificationLevel::Info);
    assert_eq!(h[0].notification.title, "Run Configurations");
    assert_eq!(
        h[0].notification.body,
        "OpenIDEA is still loading \"Cfg a\". Start it again in a moment — or run it in a terminal now."
    );
    assert_eq!(h[0].actions.len(), 1);
    assert_eq!((h[0].actions[0].label.as_str(), h[0].actions[0].command.as_str()), ("Run in Terminal", unlisted::RUN_IN_TERMINAL));
    assert_eq!(h[0].actions[0].argument.as_deref(), Some("a"));
    assert!(errors(&host).is_empty() && infos(&host).is_empty());
    assert!(node(&last_tree(&host), "cfg:a").get("state").is_none());
}

#[test]
fn group_run_of_unlisted_configs_shows_one_hint() {
    for sequential in [false, true] {
        let (host, _project, reloads) = unlisted_host(Platform::Mac);
        action(&host, if sequential { "run-group-sequential" } else { "run-group-parallel" }, "grp:G");
        let h = hints(&host);
        assert_eq!(h.len(), 1, "sequential={sequential}: {h:?}");
        assert_eq!(reloads.get(), 0);
        assert!(errors(&host).is_empty(), "{:?}", errors(&host));
        if !sequential {
            assert!(h[0].notification.body.starts_with("OpenIDEA is still loading \"Cfg a\", \"Cfg b\"."), "{}", h[0].notification.body);
            assert_eq!(h[0].actions[0].argument.as_deref(), Some("a\nb"));
        }
    }
}

#[test]
fn a_run_json_change_refreshes_the_ides_list_without_the_reload_action() {
    let (host, _project, reloads) = unlisted_host(Platform::Mac);
    send(&host, json!({"cmd":"ready"}));
    assert!(host.refreshed_run_configurations().is_empty(), "nothing changed yet");
    let changed = Event::FilesChanged(FilesChanged { project: Some(ROOT.into()), modified: vec![".vscode/run.json".into()], ..FilesChanged::default() });
    Main.handle_events(&[changed], &host.invocation());
    assert_eq!(host.refreshed_run_configurations(), vec![Some(ROOT.to_string())]);
    assert_eq!(reloads.get(), 0);
    assert!(host.timers().is_empty());
}

fn script_of(p: Platform, ide_id: &str) -> String {
    crate::launch::scripts::script_path(ROOT, ide_id, p).unwrap()
}

#[test]
fn run_in_terminal_opens_a_terminal_session_per_platform() {
    for p in [Platform::Mac, Platform::Windows] {
        crate::util::calls::reset();
        let (host, _project, _) = unlisted_host(p);
        Main.run_command(unlisted::RUN_IN_TERMINAL, &host.invocation(), Some("a")).unwrap();
        let t = crate::util::calls::terminals();
        let script = script_of(p, "rcm-a");
        assert!(openidea_plugin::host::fs::read_bytes(&script).is_ok(), "the launch script is regenerated");
        let last = t.last().unwrap().clone();
        assert_eq!((last.0.as_str(), last.1.as_str(), last.2.as_str()), ("rcm:rcm-a", "Cfg a", p.shell_program()));
        assert_eq!(last.3, p.launcher_args(&script));
        let rec = RunState::load(ROOT).get("a").cloned().unwrap();
        assert!(rec.terminal);
        assert_eq!(rec.phase, RunPhase::Running);
        assert!(rec.op_id.starts_with("mock-terminal-"), "{}", rec.op_id);
        assert_eq!(node(&last_tree(&host), "cfg:a")["state"], "running");
        // The exit clears it.
        let exit = host.finish_terminal("rcm:rcm-a").unwrap();
        Main.handle_events(&[exit], &host.invocation());
        assert!(RunState::load(ROOT).get("a").is_none());
    }
}

#[test]
fn run_in_terminal_from_the_notification_runs_every_listed_config() {
    let (host, _project, _) = unlisted_host(Platform::Mac);
    Main.run_command(unlisted::RUN_IN_TERMINAL, &host.invocation(), Some("a\nb")).unwrap();
    let st = RunState::load(ROOT);
    assert!(st.get("a").unwrap().terminal && st.get("b").unwrap().terminal);
    // And from the tree's context menu.
    let (host, _project, _) = unlisted_host(Platform::Mac);
    action(&host, "run-in-terminal", "cfg:b");
    assert!(RunState::load(ROOT).get("b").unwrap().terminal);
}

#[test]
fn failed_terminal_exit_shows_failed_and_closed_tab_does_not() {
    let (host, _project, _) = unlisted_host(Platform::Mac);
    action(&host, "run-in-terminal", "cfg:a");
    let op = RunState::load(ROOT).get("a").unwrap().op_id.clone();
    let exit = |status: i32, closed: bool| Event::Other {
        kind: "terminal-exited".into(),
        data: json!({"id": op, "key": "rcm:rcm-a", "status": status, "closed": closed}).to_string(),
    };
    Main.handle_events(&[exit(2, false)], &host.invocation());
    // Shown failed once (the tree drops exited failures after rendering them), like a run exit.
    let n = node(&last_tree(&host), "cfg:a");
    assert_eq!(n["state"], "failed");
    action(&host, "run-in-terminal", "cfg:a");
    let op = RunState::load(ROOT).get("a").unwrap().op_id.clone();
    let closed = Event::Other { kind: "terminal-exited".into(), data: json!({"id": op, "key": "rcm:rcm-a", "status": 1, "closed": true}).to_string() };
    Main.handle_events(&[closed], &host.invocation());
    assert!(RunState::load(ROOT).get("a").is_none());
}

#[test]
fn stop_of_a_terminal_run_sends_ctrl_c() {
    let (host, _project, _) = unlisted_host(Platform::Mac);
    action(&host, "run-in-terminal", "cfg:a");
    action(&host, "stop", "cfg:a");
    assert_eq!(host.terminal_writes(), vec![("rcm:rcm-a".to_string(), "\u{3}".to_string())]);
    assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Stopping);
    assert!(host.stopped_runs().is_empty());
    // The Ctrl-C exit (130) after Stop is not a failure.
    let op = RunState::load(ROOT).get("a").unwrap().op_id.clone();
    let exit = Event::Other { kind: "terminal-exited".into(), data: json!({"id": op, "key": "rcm:rcm-a", "status": 130, "closed": false}).to_string() };
    Main.handle_events(&[exit], &host.invocation());
    assert!(RunState::load(ROOT).get("a").is_none());
    // A session the host no longer has (the plugin was reloaded): detached, never dropped silently.
    action(&host, "run-in-terminal", "cfg:a");
    host.finish_terminal("rcm:rcm-a");
    action(&host, "stop", "cfg:a");
    assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
    assert!(errors(&host).is_empty(), "{:?}", errors(&host));
}

#[test]
fn start_listing_and_tree_never_probe_or_run_ide_actions() {
    let sb = |id: &str, mode: &str, tool: &str| {
        json!({"id":id,"name":id,"type":"spring-boot","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
            "typeOptions":{"launchMode":mode,"buildTool":tool,"gradleCommand":"./gradlew","profiles":"","mainClass":"com.x.App",
            "classpath":"x.jar","jdkPath":"/opt/jdk","module":"","gradlePath":"","mavenPath":"","buildRoot":"/p","rebuildOnSave":true}})
    };
    let jv = |id: &str, mode: &str, tool: &str| {
        json!({"id":id,"name":id,"type":"java","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"-v","vmArgs":"-Xmx1g",
            "typeOptions":{"launchMode":mode,"buildTool":tool,"gradleCommand":"./gradlew","mainClass":"com.x.App","classpath":"x.jar",
            "customArgs":"verify","jdkPath":"/opt/jdk","module":"","gradlePath":"","mavenPath":"","buildRoot":"/p","debugPort":5005,"colorOutput":true,
            "rebuildOnSave":true,"recomputeClasspathOnRun":true}})
    };
    let qk = |id: &str, mode: &str| {
        json!({"id":id,"name":id,"type":"quarkus","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"--a","vmArgs":"-Xmx1g",
            "typeOptions":{"launchMode":mode,"buildTool":mode,"gradleCommand":"./gradlew","profile":"dev","jdkPath":"/opt/jdk","module":"",
            "gradlePath":"","mavenPath":"","buildRoot":"/p","debugPort":5005,"colorOutput":true}})
    };
    let mg = |id: &str| {
        json!({"id":id,"name":id,"type":"maven-goal","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
            "typeOptions":{"goal":"clean install -Pprod","jdkPath":"/opt/jdk","mavenPath":"/opt/maven","buildRoot":"/p","colorOutput":true}})
    };
    let gt = |id: &str, cmd: &str| {
        json!({"id":id,"name":id,"type":"gradle-task","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
            "typeOptions":{"task":"data:clearChecksums --tests \"a.*\"","gradleCommand":cmd,"jdkPath":"/opt/jdk","gradlePath":"/opt/gradle","buildRoot":"/p","colorOutput":true}})
    };
    // Tomcat: build, artifact re-selection, CATALINA_BASE and deployment all happen in the run's
    // own helper script; listing and start never touch the machine for them.
    let tc = |id: &str, tool: &str| {
        json!({"id":id,"name":id,"type":"tomcat","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
            "typeOptions":{"tomcatHome":"~/.rcm/tomcats/apache-tomcat-11.0.22","jdkPath":"/opt/jdk","httpPort":8181,"buildProjectPath":"","buildRoot":"",
            "buildTool":tool,"gradleCommand":"./gradlew","gradlePath":"","mavenPath":"","artifactPath":"/p/api/build/libs/api.war","artifactKind":"war",
            "applicationContext":"/","profiles":"dev","vmOptions":"-Xmx1g","reloadable":true,"rebuildOnSave":true,"colorOutput":true}})
    };
    // Python: the interpreter comes from `pythonPath` alone; nothing is probed to run it.
    let py = |id: &str, mode: &str, py: &str| {
        json!({"id":id,"name":id,"type":"python","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"--x","vmArgs":"-O",
            "typeOptions":{"launchMode":mode,"pythonPath":py,"scriptPath":"main.py","moduleName":"pkg.cli","framework":"fastapi",
            "frameworkCommand":"main:app --reload","pytestArgs":"-k smoke","customArgs":"-c pass","buildRoot":""}})
    };
    // Go: `go` comes from `goPath` alone; nothing is probed to run it.
    let go = |id: &str, mode: &str, go: &str| {
        json!({"id":id,"name":id,"type":"go","projectPath":"api","workspaceFolder":"p","env":{},"programArgs":"--x","vmArgs":"-trimpath",
            "typeOptions":{"launchMode":mode,"goPath":go,"packagePath":"./cmd/server","testArgs":"./...","outputPath":"./bin/server",
            "customArgs":"vet ./...","buildRoot":"","race":true,"colorOutput":true}})
    };
    // Docker: listing and tree never ask Docker; only a start looks the container up (the
    // auto-relink of `Adapter::prepare`, one `docker ps`).
    let dk = |id: &str| {
        json!({"id":id,"name":id,"type":"docker","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
            "typeOptions":{"containerId":"0123456789ab","containerName":"shop-db"}})
    };
    // HTTP request: a curl command (OAuth: plus a helper script); nothing is probed or asked.
    let hr = |id: &str, auth: &str| {
        json!({"id":id,"name":id,"type":"http-request","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
            "typeOptions":{"url":"https://example.test/${env:PATH_PART}","method":"POST","queryParams":[],"headers":[],"bodyKind":"json","bodyRaw":"{}",
            "authKind":auth,"authBasic":{"username":"u","password":"p"},"authBearer":{"token":"${env:TOK}"},
            "authApiKey":{"name":"k","value":"v","location":"query"},
            "authOAuthClientCredentials":{"tokenUrl":"https://auth.example.test/t","clientId":"c","clientSecret":"${env:SECRET}","scope":"","clientAuth":"header"},
            "timeoutMs":30000,"followRedirects":true,"verifyTls":true}})
    };
    let (host, project, reloads) = unlisted_host(Platform::Mac);
    // Env files outside the project and with `${userHome}`: read only by a start.
    let mut a = cc("a", None);
    a["envFiles"] = json!(["../outside.env", "${userHome}/.env"]);
    let scans = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let seen_scans = scans.clone();
    host.on_process("sh", move |args, _| {
        if args.last().is_some_and(|a| a.starts_with("lsof ")) {
            seen_scans.set(seen_scans.get() + 1);
        }
        let env = args.last().is_some_and(|a| a == "env");
        Ok(openidea_plugin::ProcessOutput { status: Some(0), stdout: if env { "HOME=/home/u\n".into() } else { "X=1\n".into() }, stderr: String::new() })
    });
    let file = json!({"version":"1.1.0","configurations":[sb("m","maven","maven"), sb("g","gradle","gradle"), sb("j","java-main","maven"), a,
        jv("jm","maven","maven"), jv("jg","gradle","gradle"), jv("jj","java-main","maven"), jv("jx","maven-custom","maven"), jv("jy","gradle-custom","gradle"), qk("qm","maven"), qk("qg","gradle"),
        mg("mg"), gt("gw", "./gradlew"), gt("gs", "gradle"), tc("tg", "gradle"), tc("tm", "maven"),
        py("ps", "script", "/p/api/.venv"), py("pm", "module", "~/.pyenv/versions/3.12.1"), py("pf", "framework", ""), py("pt", "pytest", "/usr"), py("pc", "custom", "/opt/homebrew/bin/python3.12"),
        go("gr", "run", "/usr/local/go"), go("gt", "test", ""), go("gb", "build", "~/sdk/go1.22.3"), go("gi", "install", ""), go("gc", "custom", "/opt/go"),
        dk("dk"), hr("hb", "bearer"), hr("ho", "oauth-client-credentials")]});
    host.add_file(".vscode/run.json", &serde_json::to_string_pretty(&file).unwrap());
    host.add_file("api/pom.xml", "<project/>");
    crate::util::calls::reset();
    let listed = crate::launch::scripts::execution_list(&project);
    assert_eq!(listed.iter().filter(|c| !c.launch.config.id.ends_with(".watch")).count(), 29);
    assert_eq!(listed.iter().filter(|c| c.launch.config.id.ends_with(".watch")).count(), 3, "Spring Boot and Gradle-built Tomcat watch");
    crate::view::push_tree(&project);
    assert_eq!(crate::util::calls::count("run_command"), 0, "listing and tree with outside env files");
    assert!(host.process_runs().is_empty());
    action(&host, "run", "cfg:m");
    host.set_execution_configurations(listed);
    for id in ["g", "j", "a", "jm", "jg", "jj", "jx", "jy", "qm", "qg", "mg", "gw", "gs", "tg", "tm", "ps", "pm", "pf", "pt", "pc", "gr", "gt", "gb", "gi", "gc"] {
        action(&host, "run", &format!("cfg:{id}"));
    }
    assert_eq!(host.configuration_runs().iter().filter(|r| !r.1.ends_with(".watch")).count(), 25);
    // Only the start of `a` probes: its outside env file, the shell environment, the home env file.
    // Besides, a start from the tree of a configuration with known ports lists the listening ports
    // once (the port-conflict check, `ports::guard`); nothing else.
    assert!(scans.get() > 0, "the configurations with ports were checked");
    assert_eq!(crate::util::calls::count("run_command"), 3 + scans.get());
    for call in ["start", "find_files", "sdks"] {
        assert_eq!(crate::util::calls::count(call), 0, "{call}");
    }
    assert_eq!(host.process_runs().len() as u32, 3 + scans.get());
    assert_eq!(reloads.get(), 0, "no execute_command");
    // The Docker start: one `docker ps` under a watched process, nothing else.
    crate::util::calls::reset();
    action(&host, "run", "cfg:dk");
    assert_eq!(crate::util::calls::count("start"), 1, "docker ps");
    for call in ["run_command", "find_files", "sdks"] {
        assert_eq!(crate::util::calls::count(call), 0, "{call}");
    }
    // The HTTP requests (the OAuth one writes its helper script): no probe, no IDE action.
    crate::util::calls::reset();
    action(&host, "run", "cfg:hb");
    action(&host, "run", "cfg:ho");
    for call in ["run_command", "start", "find_files", "sdks"] {
        assert_eq!(crate::util::calls::count(call), 0, "{call}");
    }
    assert_eq!(host.configuration_runs().iter().filter(|r| !r.1.ends_with(".watch")).count(), 28);
    assert_eq!(reloads.get(), 0, "no execute_command");
    // The tree carries the build menus, and the quick build actions probe nothing either (the
    // Python ones only look for the manifests in the project).
    crate::util::calls::reset();
    crate::view::push_tree(&project);
    let model = last_tree(&host);
    assert_eq!(node(&model, "cfg:m")["buildActions"][0], json!({"id":"maven.clean","label":"Maven: Clean"}));
    assert_eq!(node(&model, "cfg:gr")["buildActions"].as_array().unwrap().len(), 4);
    assert_eq!(node(&model, "cfg:dk")["buildActions"], json!([]));
    host.add_file("api/requirements.txt", "flask\n");
    for (id, a) in [("m", "maven.build"), ("g", "gradle.test"), ("jm", "maven.clean"), ("qg", "gradle.clean"), ("tg", "gradle.build"), ("ps", "python.upgrade"), ("pc", "python.freeze"), ("gr", "go.test"), ("gb", "go.modTidy")] {
        action(&host, &format!("build:{a}"), &format!("cfg:{id}"));
    }
    for call in ["run_command", "start", "find_files", "sdks"] {
        assert_eq!(crate::util::calls::count(call), 0, "build actions: {call}");
    }
    assert_eq!(crate::util::calls::terminals().len(), 9);
    assert_eq!(reloads.get(), 0, "no execute_command");
    assert!(errors(&host).is_empty(), "{:?}", errors(&host));
}

#[test]
fn tree_node_carries_build_actions() {
    let mut npm = of_type("n", "npm");
    npm["typeOptions"] = json!({"scriptName":"start","packageManager":"pnpm","nodePath":""});
    npm["projectPath"] = json!("web");
    let (host, project) = setup(vec![cc("a", None), npm]);
    let m = tree_model(&project);
    assert_eq!(node(&m, "cfg:a")["buildActions"], json!([]));
    assert_eq!(
        node(&m, "cfg:n")["buildActions"],
        json!([{"id":"npm.install","label":"npm: Install"},{"id":"npm.update","label":"npm: Update"},{"id":"npm.prune","label":"npm: Prune"}])
    );
    // A click opens the terminal tab; the second click focuses the same session.
    action(&host, "build:npm.install", "cfg:n");
    action(&host, "build:npm.install", "cfg:n");
    assert!(errors(&host).is_empty(), "{:?}", errors(&host));
    let t = crate::util::calls::terminals();
    assert_eq!(t.len(), 2);
    assert_eq!((t[0].0.as_str(), t[0].1.as_str()), ("action:rcm-n:npm.install", "Cfg n \u{b7} pnpm install"));
    assert_eq!(t[0].0, t[1].0);
    // A build action of a configuration without it is reported, not run.
    action(&host, "build:maven.clean", "cfg:a");
    assert_eq!(errors(&host).len(), 1);
    assert_eq!(crate::util::calls::terminals().len(), 2);
}

// ---- stuck records (fix round: empty op ids, Invalid from stop_run) ----

#[test]
fn stop_of_a_record_without_op_id_removes_it_without_stop_run() {
    let (host, _project) = setup(vec![cc("a", None)]);
    let mut st = RunState::load(ROOT);
    st.upsert(RunRecord::new("a", "rcm-a", RunPhase::Preparing));
    st.save();
    action(&host, "stop", "cfg:a");
    assert!(RunState::load(ROOT).get("a").is_none());
    assert!(host.stopped_runs().is_empty());
    assert!(errors(&host).is_empty());
}

fn warnings(host: &MockHost) -> Vec<String> {
    host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Warning).map(|n| n.body).collect()
}

#[test]
fn stop_run_invalid_detaches_the_record_with_a_warning() {
    let (host, _project) = setup(vec![cc("a", None)]);
    set_phase("a", RunPhase::Running, None);
    crate::util::calls::fail_next_stop(openidea_plugin::Error::Invalid("invalid run id".into()));
    action(&host, "stop", "cfg:a");
    assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
    assert!(errors(&host).is_empty(), "{:?}", errors(&host));
    assert_eq!(warnings(&host), ["Couldn't stop \"Cfg a\": OpenIDEA no longer links this run to the plugin (the plugin was reloaded). Use the Stop button in the Run tool window."]);
}

#[test]
fn detached_row_offers_stop_and_forget() {
    let mut parent = cc("p", None);
    parent["dependsOn"] = json!([{"ref":"rcm:a","delaySeconds":0}]);
    let (host, _project) = setup(vec![cc("a", None), parent]);
    set_phase("a", RunPhase::Detached, None);
    send(&host, json!({"cmd":"toolbar","id":"refresh"}));
    let model = last_tree(&host);
    let n = node(&model, "cfg:a");
    assert_eq!(n["state"], "detached");
    assert_eq!(n["description"], "May be detached \u{2014} if Stop doesn't work, use the Run tool window");
    assert_eq!(n["actions"], json!(["restart", "stop", "forget", "edit", "clone", "delete"]));
    assert!(n["tooltip"].as_str().unwrap().contains("Run tool window"));
    assert_eq!(model["anyRunning"], true, "Stop All covers it");
    let dep = node(&model, "dep:p:0");
    assert_eq!(dep["description"], "custom-command \u{b7} detached");
    assert_eq!(dep["actions"], json!(["stop"]));
    // Stop goes to the host first; the mock no longer has `op-a`: it stays detached with the hint.
    action(&host, "stop", "cfg:a");
    assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached);
    assert_eq!(warnings(&host).len(), 1);
    // Stop All includes it.
    host.answer_next_prompt(Some(&["ok"]));
    send(&host, json!({"cmd":"toolbar","id":"stop-all"}));
    assert_eq!(warnings(&host).len(), 2, "Stop All tried it too");
    action(&host, "forget", "cfg:a");
    assert!(RunState::load(ROOT).get("a").is_none());
    assert!(node(&last_tree(&host), "cfg:a").get("state").is_none());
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

// ---- auto-create ----

/// Project `/p` with two npm modules `a` and `b`, listed by `ls`; the scan root is the project.
fn auto_create_setup() -> (MockHost, Project) {
    let (host, project) = setup(vec![]);
    for m in ["a", "b"] {
        host.add_dir(m);
        host.add_file(&format!("{m}/package.json"), r#"{"scripts":{"start":"node x.js"}}"#);
    }
    host.on_process("sh", |args, _| {
        let out = if args.last().map(String::as_str) == Some("ls -1A -- '/p' 2>/dev/null") { "a\nb\n" } else { "" };
        Ok(openidea_plugin::ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    (host, project)
}

#[test]
fn auto_create_inserts_only_picked() {
    let (host, project) = auto_create_setup();
    // Found, in order: root (nothing), a, b. The key of a pick is the index in that list.
    host.answer_next_prompt(Some(&["/p"]));
    host.answer_next_prompt(Some(&["1"]));
    send(&host, json!({"cmd":"toolbar","id":"auto-create"}));
    let configs = file(&project).configs().0;
    assert_eq!(configs.iter().map(|c| c.project_path().to_string()).collect::<Vec<_>>(), ["b"]);
    assert_eq!(configs[0].name(), "B Web");
    assert!(host.notifications().iter().any(|n| n.body.contains("Created 1")), "{:?}", host.notifications());
    assert_eq!(keys(&last_tree(&host)).len(), 1);
}

#[test]
fn auto_create_dismissed_pick_changes_nothing() {
    let (host, project) = auto_create_setup();
    host.answer_next_prompt(Some(&["/p"]));
    host.answer_next_prompt(None);
    send(&host, json!({"cmd":"toolbar","id":"auto-create"}));
    assert!(file(&project).configs().0.is_empty());
}

#[test]
fn auto_create_command_does_the_same_and_scans_inside_a_task() {
    let (host, project) = auto_create_setup();
    host.answer_next_prompt(Some(&["/p"]));
    host.answer_next_prompt(Some(&["0", "1"]));
    Main.run_command("auto-create", &host.invocation(), None).unwrap();
    assert_eq!(file(&project).configs().0.len(), 2);
    assert_eq!(host.tasks().len(), 1, "one task for the scan");
    assert_eq!(host.tasks()[0].reports.len(), 3, "a report per folder");
}

#[test]
fn auto_create_without_modules_says_so() {
    let (host, project) = setup(vec![]);
    host.answer_next_prompt(Some(&["/p"]));
    send(&host, json!({"cmd":"toolbar","id":"auto-create"}));
    assert!(file(&project).configs().0.is_empty());
    assert!(host.notifications().iter().any(|n| n.body.contains("no recognised")), "{:?}", host.notifications());
}

#[test]
fn auto_create_outside_the_project_is_refused() {
    let (host, _project) = auto_create_setup();
    host.answer_next_prompt(Some(&["/elsewhere"]));
    send(&host, json!({"cmd":"toolbar","id":"auto-create"}));
    assert!(host.notifications().iter().any(|n| n.body.contains("must be inside the project")), "{:?}", host.notifications());
}

#[test]
fn listing_and_tree_never_scan_for_modules() {
    let (host, _project) = auto_create_setup();
    send(&host, json!({"cmd":"ready"}));
    send(&host, json!({"cmd":"toolbar","id":"refresh"}));
    assert!(host.tasks().is_empty() && host.process_runs().is_empty(), "scanning only happens on the auto-create command");
}

#[test]
fn incomplete_auto_created_config_shows_in_the_tree_and_run_reports_the_problem() {
    let (host, project) = setup(vec![]);
    host.add_dir("lib");
    host.add_file("lib/pom.xml", "<project/>");
    host.on_process("sh", |args, _| {
        let out = if args.last().map(String::as_str) == Some("ls -1A -- '/p' 2>/dev/null") { "lib\n" } else { "" };
        Ok(openidea_plugin::ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    host.answer_next_prompt(Some(&["/p"]));
    host.answer_next_prompt(Some(&["0"]));
    send(&host, json!({"cmd":"toolbar","id":"auto-create"}));
    let cfgs = file(&project).configs().0;
    assert_eq!((cfgs.len(), cfgs[0].kind(), cfgs[0].name()), (1, "java", "Lib Java"));
    let key = format!("cfg:{}", cfgs[0].id());
    assert_eq!(keys(&last_tree(&host)), [key.clone()], "the tree lists it");
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    action(&host, "run", &key);
    let e = errors(&host).join("\n");
    assert!(e.contains("Lib Java is incomplete: mainClass is required"), "Run says what is missing: {e}");
    assert!(host.configuration_runs().is_empty(), "nothing was started");
    assert_eq!(keys(&last_tree(&host)), [key], "and the tree is still there");
}

#[test]
fn reattached_row_is_green_with_the_reattached_label() {
    use crate::runs::state::{Control, Proc};
    let mut parent = cc("p", None);
    parent["dependsOn"] = json!([{"ref":"rcm:a","delaySeconds":0}]);
    let (host, _project) = setup(vec![cc("a", None), of_type("d", "docker"), parent]);
    let mut st = RunState::load(ROOT);
    let mut a = RunRecord::new("a", "rcm-a", RunPhase::Running);
    a.op_id = "op-a".into();
    a.control = Some(Control::Pid { main: Proc { pid: 7, start: "s".into() }, watch: None });
    let mut d = RunRecord::new("d", "rcm-d", RunPhase::Running);
    d.op_id = "op-d".into();
    d.kind = "docker".into();
    d.control = Some(Control::Docker { id: "c1".into() });
    st.upsert(a);
    st.upsert(d);
    st.save();
    send(&host, json!({"cmd":"toolbar","id":"refresh"}));
    let model = last_tree(&host);
    let n = node(&model, "cfg:a");
    assert_eq!(n["state"], "running");
    assert_eq!(n["reattached"], true);
    assert_eq!(n["description"], "Reattached");
    assert_eq!(n["actions"], json!(["restart", "stop", "edit", "clone", "delete"]));
    assert!(n["tooltip"].as_str().unwrap().contains("Reattached to a process"), "{n}");
    assert_eq!(model["anyRunning"], true);
    assert_eq!(node(&model, "dep:p:0")["description"], "custom-command \u{b7} running");
    // A container that runs is simply running.
    let d = node(&model, "cfg:d");
    assert_eq!(d["state"], "running");
    assert!(d.get("reattached").is_none() && d.get("description").is_none(), "{d}");
}

#[test]
fn ready_schedules_the_reattach_check_without_probing() {
    let (host, _project) = setup(vec![cc("a", None)]);
    let mut st = RunState::load(ROOT);
    let mut a = RunRecord::new("a", "rcm-a", RunPhase::Detached);
    a.op_id = "op-a".into();
    a.launch_nonce = "n".into();
    st.upsert(a);
    st.save();
    host.add_external_file(&crate::launch::scripts::pid_path(ROOT, "rcm-a").unwrap(), "pid=7\nstart=s\nnonce=n\n");
    crate::util::calls::reset();
    send(&host, json!({"cmd":"ready"}));
    send(&host, json!({"cmd":"toolbar","id":"refresh"}));
    assert!(host.process_runs().is_empty());
    assert_eq!(crate::util::calls::count("run_command") + crate::util::calls::count("start"), 0);
    assert!(host.timers().contains_key(crate::runs::reattach::CHECK_TIMER), "{:?}", host.timers());
    assert_eq!(RunState::load(ROOT).get("a").unwrap().phase, RunPhase::Detached, "checked later, by the timer");
}

// ---- drag and drop (`handleDrop` of the VS Code tree provider) ----

fn stored(project: &Project) -> Vec<(String, Option<String>)> {
    let text = project.read_file(".vscode/run.json").unwrap();
    RunFile::parse(&text).unwrap().configs().0.iter().map(|c| (c.id().to_string(), c.group().map(str::to_string))).collect()
}

fn order(v: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
    v.iter().map(|(i, g)| (i.to_string(), g.map(str::to_string))).collect()
}

#[test]
fn dropping_a_config_on_a_config_inserts_it_before_in_its_folder() {
    let (host, project) = setup(vec![cc("a", None), cc("b", Some("X")), cc("c", Some("X"))]);
    send(&host, json!({"cmd":"drop","source":"cfg:a","target":"cfg:c"}));
    assert_eq!(stored(&project), order(&[("b", Some("X")), ("a", Some("X")), ("c", Some("X"))]));
    assert!(keys(&last_tree(&host)).contains(&"cfg:a".to_string()), "the tree is posted again");
}

#[test]
fn dropping_a_config_on_a_folder_bucket_dep_or_empty_space() {
    let (host, project) = setup(vec![cc("a", None), cc("b", Some("X")), cc("c", None)]);
    send(&host, json!({"cmd":"drop","source":"cfg:a","target":"grp:X"}));
    assert_eq!(stored(&project), order(&[("b", Some("X")), ("c", None), ("a", Some("X"))]));
    send(&host, json!({"cmd":"drop","source":"cfg:a","target":null}));
    assert_eq!(stored(&project), order(&[("b", Some("X")), ("c", None), ("a", None)]));
    send(&host, json!({"cmd":"drop","source":"cfg:b","target":"type:custom-command"}));
    assert_eq!(stored(&project), order(&[("c", None), ("a", None), ("b", None)]));
    send(&host, json!({"cmd":"drop","source":"cfg:c","target":"dep:a:0"}));
    assert_eq!(stored(&project), order(&[("a", None), ("b", None), ("c", None)]), "a dependency row is not its configuration");
}

#[test]
fn dropping_a_config_on_itself_writes_nothing() {
    let (host, project) = setup(vec![cc("a", Some("X")), cc("b", None)]);
    let before = project.read_file(".vscode/run.json").unwrap();
    send(&host, json!({"cmd":"drop","source":"cfg:a","target":"cfg:a"}));
    assert_eq!(project.read_file(".vscode/run.json").unwrap(), before);
}

#[test]
fn dropping_a_folder_nests_it_or_moves_it_to_the_top_level() {
    let (host, project) = setup(vec![cc("a", Some("API")), cc("b", Some("Backend"))]);
    send(&host, json!({"cmd":"drop","source":"grp:API","target":"grp:Backend"}));
    assert_eq!(stored(&project), order(&[("a", Some("Backend/API")), ("b", Some("Backend"))]));
    assert!(keys(&last_tree(&host)).contains(&"grp:Backend/API".to_string()));
    send(&host, json!({"cmd":"drop","source":"grp:Backend/API","target":"cfg:b"}));
    assert_eq!(stored(&project), order(&[("a", Some("API")), ("b", Some("Backend"))]));
}

#[test]
fn dropping_a_folder_into_its_own_subtree_is_an_error() {
    let (host, project) = setup(vec![cc("a", Some("A/B"))]);
    send(&host, json!({"cmd":"drop","source":"grp:A","target":"grp:A/B"}));
    assert_eq!(stored(&project), order(&[("a", Some("A/B"))]));
    let n = host.notifications();
    assert!(n.last().is_some_and(|n| n.body.contains("Move folder failed") && n.body.contains("descendants")), "{n:?}");
}

// ---- debug ----

#[test]
fn debuggable_rows_get_a_debug_action() {
    let npm = json!({"id":"n","name":"Web","type":"npm","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
        "typeOptions":{"scriptName":"dev","packageManager":"npm","nodePath":""}});
    let (host, _project) = setup(vec![npm, cc("c", None)]);
    send(&host, json!({"cmd":"ready"}));
    let m = last_tree(&host);
    assert_eq!(node(&m, "cfg:n")["actions"], json!(["run", "debug", "edit", "clone", "delete"]));
    assert_eq!(node(&m, "cfg:c")["actions"], json!(["run", "edit", "clone", "delete"]));
}

#[test]
fn a_debug_run_is_marked_and_the_action_starts_it() {
    let npm = json!({"id":"n","name":"Web","type":"npm","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"",
        "typeOptions":{"scriptName":"dev","packageManager":"npm","nodePath":""}});
    let (host, project) = setup(vec![npm]);
    host.set_execution_configurations(crate::launch::scripts::execution_list(&project));
    send(&host, json!({"cmd":"action","action":"debug","key":"cfg:n"}));
    let runs = host.configuration_run_options();
    assert_eq!(runs.len(), 1);
    assert!(runs[0].3.debug);
    let mut st = RunState::load(ROOT);
    st.get_mut("n").unwrap().phase = RunPhase::Running;
    st.save();
    crate::view::tree::push_tree(&project);
    let row = node(&last_tree(&host), "cfg:n");
    assert_eq!((row["debugging"].clone(), row["description"].clone()), (json!(true), json!("Debug")));
}

// ---- OpenIDEA's own run configurations (`.openidea/run.toml`) ----

const RUN_TOML: &str = r#"
[[configurations]]
id = "user:server"
name = "Server"
kind = "npm"
command = "npm"

[[configurations]]
name = "Lint"
command = "make lint"
folder = "Checks"
"#;

/// `/p` with one plugin configuration and two OpenIDEA ones; `ide.commands` granted when `commands`.
/// The returned log records every IDE action run as `<id> <arg>`.
fn native_host(commands: bool) -> (MockHost, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
    let mut caps_list = vec!["project.read", "project.write", "events", "storage", "process:sh"];
    if commands {
        caps_list.push("ide.commands");
    }
    let host = MockHost::install().with_capabilities(&caps_list);
    host.set_project_root(Some(ROOT));
    caps::set(&caps_list.iter().map(|c| c.to_string()).collect::<Vec<_>>());
    platform::set_for_test(Platform::Mac);
    let file = json!({"version":"1.1.0","configurations":[cc("a", None)]});
    host.add_file(".vscode/run.json", &serde_json::to_string_pretty(&file).unwrap());
    host.add_file(".openidea/run.toml", RUN_TOML);
    host.add_file(".openidea/run.local.toml", "[[configurations]]\nid = \"user:mine\"\nname = \"Mine\"\nkind = \"gradle\"\n");
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    for id in ["run.runConfig", "run.debugConfig", "run.stop"] {
        let l = log.clone();
        host.on_command(id, move |arg| {
            l.borrow_mut().push(format!("{id} {}", arg.unwrap_or("-")));
            Ok(None)
        });
    }
    (host, log)
}

#[test]
fn native_configs_are_grouped_last() {
    let (host, _log) = native_host(true);
    let project = host.invocation().project().unwrap();
    let model = tree_model(&project);
    assert_eq!(keys(&model), ["cfg:a", "oi-group", "oi:user:server", "oi:user:lint", "oi:user:mine"]);
    let group = node(&model, "oi-group");
    assert_eq!(group["kind"], "native-group");
    assert_eq!(group["label"], "OpenIDEA Run Configs");
    assert_eq!(group["description"], "(3)");
    assert_eq!(group["expanded"], true);
    let server = node(&model, "oi:user:server");
    assert_eq!(server["kind"], "native");
    assert_eq!(server["parent"], "oi-group");
    assert_eq!(server["icon"], "npm");
    assert_eq!(server["actions"], json!(["run", "debug", "stop"]));
    let lint = node(&model, "oi:user:lint");
    assert_eq!(lint["description"], "shell · Checks");
    assert_eq!(lint["actions"], json!(["run", "stop"]), "a shell command has no debugger");
    assert!(node(&model, "oi:user:mine")["tooltip"].as_str().unwrap().contains("run.local.toml"));
}

#[test]
fn no_native_group_without_run_toml() {
    let (_host, project) = setup(vec![cc("a", None)]);
    assert_eq!(keys(&tree_model(&project)), ["cfg:a"]);
}

#[test]
fn native_shown_even_without_run_json() {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "events", "storage", "process:sh"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    host.add_file(".openidea/run.toml", RUN_TOML);
    let project = host.invocation().project().unwrap();
    let model = tree_model(&project);
    assert_eq!(model["status"]["kind"], "missing");
    assert_eq!(keys(&model)[0], "oi-group");
}

#[test]
fn native_actions_run_ide_actions() {
    let (host, log) = native_host(true);
    action(&host, "run", "oi:user:server");
    action(&host, "debug", "oi:user:server");
    action(&host, "restart", "oi:user:lint");
    action(&host, "stop", "oi:user:lint");
    assert_eq!(
        *log.borrow(),
        ["run.runConfig user:server", "run.debugConfig user:server", "run.runConfig user:lint", "run.stop -"]
    );
    action(&host, "edit", "oi:user:mine");
    action(&host, "edit-native", "oi-group");
    assert_eq!(host.opened_edit_configurations(), [Some("user:mine".to_string()), None]);
    assert!(host.configuration_runs().is_empty(), "never through the plugin's own run API");
    assert!(RunState::load(ROOT).records.is_empty());
}

#[test]
fn native_run_without_ide_commands_points_to_permissions() {
    let (host, log) = native_host(false);
    action(&host, "run", "oi:user:server");
    assert!(log.borrow().is_empty());
    let h: Vec<_> = host.project_notifications().into_iter().map(|(_, n)| n).collect();
    assert_eq!(h.len(), 1);
    assert!(h[0].notification.body.contains("ide.commands"));
    assert_eq!(h[0].actions[0].command, "permissions");
}

#[test]
fn native_action_failure_is_reported() {
    let (host, _log) = native_host(true);
    host.on_command("run.runConfig", |_| Err(openidea_plugin::Error::Failed("boom".into())));
    action(&host, "run", "oi:user:server");
    let errors: Vec<_> = host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Error).collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].body, "Run: boom");
}

#[test]
fn run_toml_change_pushes_the_tree_without_relisting() {
    let (host, _log) = native_host(true);
    let before = host.view_messages().len();
    let batch = FilesChanged { project: Some(ROOT.into()), generation: None, created: vec![], modified: vec![format!("{ROOT}/.openidea/run.toml")], removed: vec![] };
    Main.handle_events(&[Event::FilesChanged(batch)], &host.invocation());
    assert!(host.view_messages().len() > before, "the tree is pushed");
    assert!(host.refreshed_run_configurations().is_empty(), "run.toml is not the plugin's list");
}

#[test]
fn toolbar_toggles_openidea_configs_per_project() {
    let (host, _log) = native_host(true);
    let project = host.invocation().project().unwrap();
    let model = tree_model(&project);
    assert_eq!((model["nativeCount"].clone(), model["showNative"].clone()), (json!(3), json!(true)), "shown by default");
    send(&host, json!({"cmd":"toolbar","id":"toggle-native"}));
    let model = last_tree(&host);
    assert_eq!(model["showNative"], false);
    assert_eq!(model["nativeCount"], 3, "the button stays: the count is still known");
    assert_eq!(keys(&model), ["cfg:a"]);
    send(&host, json!({"cmd":"toolbar","id":"toggle-native"}));
    let model = last_tree(&host);
    assert_eq!(model["showNative"], true);
    assert!(keys(&model).contains(&"oi-group".to_string()));
}
