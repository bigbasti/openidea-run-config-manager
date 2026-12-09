//! Editor dialog tests: the add/edit flows, the page's messages and the slow-detection timer.

use openidea_plugin::mock::MockHost;
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{Event, NotificationLevel, Plugin, ProcessOutput, Project};
use serde_json::{json, Value};

use super::*;
use crate::adapters::{register_for_test, Adapter, Detection, FieldError, StreamingPatch};
use crate::caps;
use crate::launch::{LaunchCtx, LaunchSpec};
use crate::model::{RunConfig, RunFile};
use crate::util::platform::{self, Platform};
use crate::Main;

const ROOT: &str = "/p";

/// A type that wants a folder, detects a context and streams a slow patch.
struct SlowGo;

impl Adapter for SlowGo {
    fn kind(&self) -> &'static str {
        "go"
    }
    fn label(&self) -> &'static str {
        "Go"
    }
    fn detect(&self, _project: &Project, folder: &str) -> Detection {
        Detection {
            defaults: json!({"type":"go","typeOptions":{"launchMode":"run","goPath":""}}),
            context: json!({"folder": folder, "x": 1}),
            pending: vec!["typeOptions.goPath".into()],
        }
    }
    fn detect_slow(&self, _project: &Project, _folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        emit(StreamingPatch {
            context_patch: json!({"goInstalls": ["/go"]}),
            defaults_patch: Some(json!({"typeOptions": {"goPath": "/go"}})),
            resolved: vec!["typeOptions.goPath".into()],
        });
    }
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        if cfg.opt_str("goPath").is_empty() {
            vec![FieldError { field_key: "typeOptions.goPath".into(), message: "Go is required".into() }]
        } else {
            vec![]
        }
    }
    fn launch(&self, _cfg: &RunConfig, _ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        Err("not in tests".into())
    }
}

static SLOW_GO: SlowGo = SlowGo;

fn cc(id: &str) -> Value {
    json!({"id":id,"name":format!("Cfg {id}"),"type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":"echo","cwd":"","shell":"default","interactive":false,"colorOutput":true}})
}

fn setup(configs: Option<Vec<Value>>) -> (MockHost, Project) {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "events", "storage", "process:sh"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    platform::set_for_test(Platform::Mac);
    if let Some(configs) = configs {
        let file = json!({"version":"1.1.0","configurations":configs});
        host.add_file(".vscode/run.json", &format!("{}\n", serde_json::to_string_pretty(&file).unwrap()));
    }
    register_for_test(&SLOW_GO);
    let project = host.invocation().project().expect("project");
    (host, project)
}

fn tree(host: &MockHost, msg: Value) {
    Main.handle(crate::view::VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
}

fn page(host: &MockHost, msg: Value) {
    Main.handle(DIALOG, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
}

/// Every message posted to the dialog, decoded.
fn dialog_messages(host: &MockHost) -> Vec<Value> {
    host.view_messages()
        .into_iter()
        .filter(|(v, _)| v == DIALOG)
        .map(|(_, t)| serde_json::from_str(&t).unwrap())
        .collect()
}

fn last(host: &MockHost, cmd: &str) -> Value {
    dialog_messages(host).into_iter().rev().find(|m| m["cmd"] == cmd).unwrap_or_else(|| panic!("no {cmd} in {:#?}", dialog_messages(host)))
}

fn errors(host: &MockHost) -> Vec<String> {
    host.notifications().into_iter().filter(|n| n.level == NotificationLevel::Error).map(|n| n.body).collect()
}

fn add(host: &MockHost, kind: &str, folder: Option<&str>) {
    host.answer_next_prompt(Some(&[kind]));
    if let Some(f) = folder {
        host.answer_next_prompt(Some(&[f]));
    }
    tree(host, json!({"cmd":"toolbar","id":"add"}));
}

#[test]
fn add_opens_dialog_after_pick() {
    let (host, _p) = setup(None);
    add(&host, "custom-command", None);
    assert_eq!(host.revealed_views(), ["editor"]);
    let s = EditorSession::load().expect("session");
    assert_eq!(s.mode, Mode::Create);
    assert_eq!(s.kind, "custom-command");
    assert_eq!(s.folder, "");
    assert!(host.storage().contains_key(SESSION_KEY));
}

#[test]
fn add_dismissed_type_pick_opens_nothing() {
    let (host, _p) = setup(None);
    tree(&host, json!({"cmd":"toolbar","id":"add"}));
    assert!(host.revealed_views().is_empty());
    assert!(EditorSession::load().is_none());
}

#[test]
fn ready_posts_init_with_context() {
    let (host, _p) = setup(Some(vec![cc("other")]));
    add(&host, "go", Some("/p/api"));
    page(&host, json!({"cmd":"ready"}));
    let init = last(&host, "init");
    assert_eq!(init["mode"], "create");
    assert_eq!(init["kind"], "go");
    assert_eq!(init["context"]["x"], 1);
    assert_eq!(init["context"]["folder"], "api");
    assert_eq!(init["context"]["dependencyOptions"], json!([{"value":"rcm:other","label":"Cfg other","group":"Run configurations","description":"custom-command"}]));
    assert_eq!(init["pending"], json!(["typeOptions.goPath"]));
    assert_eq!(init["workspaceFolderPath"], ROOT);
    let cfg = &init["config"];
    assert_eq!(cfg["name"], "Api Go");
    assert_eq!(cfg["type"], "go");
    assert_eq!(cfg["projectPath"], "api");
    assert_eq!(cfg["workspaceFolder"], "p");
    assert_eq!(cfg["env"], json!({}));
    assert_eq!(cfg["programArgs"], "");
    assert_eq!(cfg["typeOptions"]["launchMode"], "run");
    assert!(!cfg["id"].as_str().unwrap().is_empty());
    assert!(host.timers().contains_key(SLOW_TIMER));
}

#[test]
fn slow_detection_posts_schema_update_on_timer() {
    let (host, _p) = setup(None);
    add(&host, "go", Some("/p"));
    page(&host, json!({"cmd":"ready"}));
    let ev = host.fire_timer(SLOW_TIMER).expect("timer");
    Main.handle_events(&[ev], &host.invocation());
    let upd = last(&host, "schemaUpdate");
    assert_eq!(upd["kind"], "go");
    assert_eq!(upd["context"]["x"], 1);
    assert_eq!(upd["context"]["goInstalls"], json!(["/go"]));
    assert_eq!(upd["pending"], json!([]));
    let patch = last(&host, "configPatch");
    assert_eq!(patch, json!({"cmd":"configPatch","patch":{"typeOptions":{"goPath":"/go"}},"force":false}));
    let tasks = host.tasks();
    assert_eq!(tasks.len(), 2, "fast detection on ready, slow detection on the timer");
    assert!(tasks.iter().all(|t| t.ended));
    // The merged context survives for later schema rebuilds.
    assert_eq!(EditorSession::load().unwrap().context["goInstalls"], json!(["/go"]));
}

#[test]
fn save_validation_errors_posted() {
    let (host, project) = setup(None);
    add(&host, "custom-command", None);
    page(&host, json!({"cmd":"ready"}));
    let mut cfg = last(&host, "init")["config"].clone();
    cfg["typeOptions"]["command"] = json!("  ");
    page(&host, json!({"cmd":"save","config":cfg}));
    assert_eq!(last(&host, "fieldErrors")["errors"], json!([{"fieldKey":"typeOptions.command","message":"Command is required"}]));
    assert!(project.read_file(".vscode/run.json").is_err(), "nothing written");
    assert!(dialog_messages(&host).iter().all(|m| m["cmd"] != "saved"));
}

#[test]
fn save_writes_and_closes() {
    let (host, project) = setup(Some(vec![cc("a")]));
    add(&host, "custom-command", None);
    page(&host, json!({"cmd":"ready"}));
    let mut cfg = last(&host, "init")["config"].clone();
    cfg["typeOptions"]["command"] = json!("make");
    cfg["group"] = json!("  Tools ");
    cfg["envFiles"] = json!([" .env ", ""]);
    page(&host, json!({"cmd":"save","config":cfg}));
    assert_eq!(last(&host, "saved"), json!({"cmd":"saved"}));
    let file = RunFile::parse(&project.read_file(".vscode/run.json").unwrap()).unwrap();
    let (configs, _) = file.configs();
    assert_eq!(configs.len(), 2);
    let saved = &configs[1];
    assert_eq!(saved.name(), "P Custom Command");
    assert_eq!(saved.opt_str("command"), "make");
    assert_eq!(saved.group(), Some("Tools"));
    assert_eq!(saved.env_files(), [".env"]);
    assert!(host.view_messages().iter().any(|(v, t)| v == crate::view::VIEW && t.contains("\"tree\"")), "tree pushed");
}

#[test]
fn edit_opens_stored_config_and_saves_in_place() {
    let (host, project) = setup(Some(vec![cc("a"), cc("b")]));
    tree(&host, json!({"cmd":"action","action":"edit","key":"cfg:a"}));
    assert_eq!(host.revealed_views(), ["editor"]);
    page(&host, json!({"cmd":"ready"}));
    let init = last(&host, "init");
    assert_eq!(init["mode"], "edit");
    assert_eq!(init["config"], cc("a"));
    let opts = init["context"]["dependencyOptions"].as_array().unwrap();
    assert_eq!(opts.len(), 1, "a config cannot depend on itself");
    let mut cfg = init["config"].clone();
    cfg["name"] = json!("Renamed");
    cfg["id"] = json!("forged");
    page(&host, json!({"cmd":"save","config":cfg}));
    let file = RunFile::parse(&project.read_file(".vscode/run.json").unwrap()).unwrap();
    assert_eq!(file.find("a").unwrap().name(), "Renamed");
    assert!(file.find("forged").is_none(), "the session's id wins");
    assert_eq!(file.configs().0.len(), 2);
}

/// M8: the configuration was deleted while its dialog was open: Save asks before it creates it
/// again, and saves nothing when the user declines.
#[test]
fn edit_save_of_a_config_deleted_meanwhile_asks_first() {
    for recreate in [false, true] {
        let (host, project) = setup(Some(vec![cc("a"), cc("b")]));
        tree(&host, json!({"cmd":"action","action":"edit","key":"cfg:a"}));
        page(&host, json!({"cmd":"ready"}));
        let cfg = last(&host, "init")["config"].clone();
        crate::store::ConfigStore::mutate(&project, |f| {
            f.remove("a");
            Ok(())
        })
        .unwrap();
        host.answer_next_prompt(if recreate { Some(&["ok"]) } else { None });
        page(&host, json!({"cmd":"save","config":cfg}));
        let file = RunFile::parse(&project.read_file(".vscode/run.json").unwrap()).unwrap();
        assert_eq!(file.find("a").is_some(), recreate, "recreate {recreate}");
        if recreate {
            last(&host, "saved");
        } else {
            assert!(last(&host, "error")["message"].as_str().unwrap().contains("no longer exists"));
            assert!(dialog_messages(&host).iter().all(|m| m["cmd"] != "saved"));
        }
    }
}

#[test]
fn fix_opens_raw_invalid_entry() {
    let bad = json!({"name":"Broken","type":"custom-command","typeOptions":{"command":"ls"},"x-keep":1});
    let (host, project) = setup(Some(vec![cc("a"), bad]));
    tree(&host, json!({"cmd":"action","action":"fix","key":"bad:1"}));
    page(&host, json!({"cmd":"ready"}));
    let init = last(&host, "init");
    assert_eq!(init["mode"], "edit");
    assert_eq!(init["config"]["name"], "Broken");
    assert_eq!(init["config"]["typeOptions"]["command"], "ls");
    assert_eq!(init["config"]["typeOptions"]["shell"], "default", "adapter defaults fill the gaps");
    let cfg = init["config"].clone();
    assert!(!cfg["id"].as_str().unwrap_or("").is_empty(), "a missing id is assigned");
    page(&host, json!({"cmd":"save","config":cfg}));
    let file = RunFile::parse(&project.read_file(".vscode/run.json").unwrap()).unwrap();
    let (configs, invalid) = file.configs();
    assert!(invalid.is_empty());
    assert_eq!(configs.len(), 2);
    assert_eq!(configs[1].name(), "Broken", "repaired in place");
    assert_eq!(file.raw_entry(1).unwrap()["x-keep"], 1);
}

#[test]
fn add_item_presets_group() {
    let (host, _p) = setup(Some(vec![]));
    host.answer_next_prompt(Some(&["new"]));
    host.answer_next_prompt(Some(&["custom-command"]));
    tree(&host, json!({"cmd":"action","action":"add-item","key":"grp:Backend/API"}));
    page(&host, json!({"cmd":"ready"}));
    assert_eq!(last(&host, "init")["config"]["group"], "Backend/API");
}

#[test]
fn folder_outside_project_rejected() {
    let (host, _p) = setup(None);
    add(&host, "go", Some("/elsewhere/api"));
    assert!(host.revealed_views().is_empty());
    assert!(EditorSession::load().is_none());
    assert_eq!(errors(&host).len(), 1, "{:?}", errors(&host));
}

#[test]
fn pick_folder_returns_root_relative_path() {
    let (host, _p) = setup(None);
    add(&host, "custom-command", None);
    host.answer_next_prompt(Some(&["/p/tools/scripts"]));
    page(&host, json!({"cmd":"pickFolder"}));
    assert_eq!(last(&host, "folderPicked")["path"], "tools/scripts");
    host.answer_next_prompt(Some(&["/p"]));
    page(&host, json!({"cmd":"pickFolder"}));
    assert_eq!(last(&host, "folderPicked")["path"], "");
    host.answer_next_prompt(Some(&["/opt/x"]));
    page(&host, json!({"cmd":"pickEnvFile"}));
    assert_eq!(last(&host, "envFilePicked")["path"], "/opt/x", "env files outside the root stay absolute");
}

#[test]
fn pick_folder_outside_project_rejected() {
    let (host, _p) = setup(None);
    add(&host, "custom-command", None);
    host.answer_next_prompt(Some(&["/opt/x"]));
    page(&host, json!({"cmd":"pickFolder"}));
    assert!(dialog_messages(&host).iter().all(|m| m["cmd"] != "folderPicked"));
    assert_eq!(last(&host, "error")["message"], "The project folder must be inside the project (/p).");
}

#[test]
fn pick_folder_outside_windows_root_rejected() {
    let (host, _p) = setup(None);
    host.set_project_root(Some("C:\\work"));
    platform::set_for_test(Platform::Windows);
    add(&host, "custom-command", None);
    host.answer_next_prompt(Some(&["C:\\Work\\api"]));
    page(&host, json!({"cmd":"pickFolder"}));
    assert_eq!(last(&host, "folderPicked")["path"], "api");
    host.answer_next_prompt(Some(&["D:\\other"]));
    page(&host, json!({"cmd":"pickFolder"}));
    assert_eq!(last(&host, "error")["message"], "The project folder must be inside the project (C:\\work).");
    assert_eq!(dialog_messages(&host).iter().filter(|m| m["cmd"] == "folderPicked").count(), 1);
}

#[test]
fn windows_paths_relative_to_root() {
    assert_eq!(relative_to_root(Platform::Windows, "C:\\work", "C:\\work\\api\\sub"), Some("api/sub".to_string()));
    assert_eq!(relative_to_root(Platform::Windows, "C:\\work", "c:\\WORK\\api"), Some("api".to_string()));
    assert_eq!(relative_to_root(Platform::Windows, "C:\\work", "C:\\workshop"), None);
    assert_eq!(relative_to_root(Platform::Mac, "/p", "/p"), Some(String::new()));
    assert_eq!(relative_to_root(Platform::Mac, "/p", "/px"), None);
}

#[test]
fn load_env_files_reports_each_file() {
    let (host, _p) = setup(None);
    host.add_file(".env", "A=1\nB=two\n");
    add(&host, "custom-command", None);
    page(&host, json!({"cmd":"loadEnvFiles","paths":[".env","missing.env"]}));
    let files = last(&host, "envFilesLoaded")["files"].clone();
    assert_eq!(files[0], json!({"path":".env","loaded":true,"count":2,"variables":{"A":"1","B":"two"}}));
    assert_eq!(files[1]["loaded"], false);
    assert_eq!(files[1]["error"], "missing");
}

#[test]
fn load_env_files_reads_files_outside_the_project_and_caches_them() {
    let (host, project) = setup(None);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s = seen.clone();
    host.on_process("sh", move |args, _stdin| {
        s.borrow_mut().push(args.last().cloned().unwrap_or_default());
        let ok = args.last().is_some_and(|a| a.contains("/shared.env"));
        Ok(ProcessOutput { status: Some(if ok { 0 } else { 1 }), stdout: if ok { "S=1\n".into() } else { String::new() }, stderr: String::new() })
    });
    add(&host, "custom-command", None);
    page(&host, json!({"cmd":"loadEnvFiles","paths":["../shared.env","../nope.env"]}));
    let files = last(&host, "envFilesLoaded")["files"].clone();
    assert_eq!(files[0], json!({"path":"../shared.env","loaded":true,"count":1,"variables":{"S":"1"}}));
    assert_eq!((files[1]["loaded"].clone(), files[1]["error"].clone()), (json!(false), json!("missing")));
    assert!(files[1]["errorDetail"].as_str().unwrap().contains("/nope.env"));
    assert_eq!(*seen.borrow(), ["cat -- '/shared.env'", "cat -- '/nope.env'"]);
    // The listing now has the text without probing.
    let vars = crate::vars::VarCtx { workspace_folder: ROOT.into(), cwd: ROOT.into(), platform: Platform::Mac };
    assert_eq!(crate::launch::env_files::read_cached(&project, "../shared.env", &vars, ROOT).unwrap(), "S=1\n");
}

#[test]
fn test_variables_uses_one_env_probe() {
    let (host, _p) = setup(None);
    host.add_file(".env", "FROM_FILE=1\n");
    host.on_process("sh", |_args, _stdin| Ok(ProcessOutput { status: Some(0), stdout: "HOME=/home/u\nPATH=/bin\n".into(), stderr: String::new() }));
    add(&host, "custom-command", None);
    let cfg = json!({"type":"custom-command","projectPath":"api","env":{"MINE":"x"},"envFiles":[".env"],
        "typeOptions":{"command":"echo ${PATH} ${env:NOPE} ${MINE} ${FROM_FILE} ${workspaceFolder} ${userHome} ${ZED}"}});
    page(&host, json!({"cmd":"testVariables","config":cfg}));
    let r = last(&host, "variablesTested");
    assert_eq!(r["unresolved"], json!(["ZED", "env:NOPE"]));
    assert_eq!(r["builtins"], json!({"workspaceFolder":"/p","userHome":"/home/u","cwd":"/p/api"}));
    assert_eq!(host.process_runs().len(), 1);
    assert_eq!(host.tasks().len(), 1);
}

#[test]
fn second_add_reinitialises_open_dialog() {
    let (host, _p) = setup(None);
    add(&host, "custom-command", None);
    page(&host, json!({"cmd":"ready"}));
    add(&host, "go", Some("/p"));
    assert_eq!(last(&host, "init")["kind"], "go", "the open dialog is re-initialised");
    assert_eq!(EditorSession::load().unwrap().kind, "go");
}

#[test]
fn closed_clears_session() {
    let (host, _p) = setup(None);
    add(&host, "custom-command", None);
    assert!(EditorSession::load().is_some());
    Main.handle(DIALOG, ViewEvent::Other { kind: "closed".into(), data: "{}".into() }, &host.invocation()).unwrap();
    assert!(EditorSession::load().is_none());
    assert!(!host.storage().contains_key(SESSION_KEY));
}

#[test]
fn ready_without_session_reports_error() {
    let (host, _p) = setup(None);
    page(&host, json!({"cmd":"ready"}));
    assert_eq!(last(&host, "close"), json!({"cmd":"close"}));
    assert!(errors(&host)[0].contains("Nothing to edit"), "{:?}", errors(&host));
    assert_eq!(host.notifications()[0].title, "Run Configurations");
}

#[test]
fn edit_of_vanished_config_notifies_and_closes() {
    let (host, project) = setup(Some(vec![cc("a")]));
    tree(&host, json!({"cmd":"action","action":"edit","key":"cfg:a"}));
    host.add_file(".vscode/run.json", "{\"version\":\"1.1.0\",\"configurations\":[]}");
    let _ = project;
    page(&host, json!({"cmd":"ready"}));
    assert!(dialog_messages(&host).iter().all(|m| m["cmd"] != "init"));
    assert_eq!(last(&host, "close"), json!({"cmd":"close"}));
    assert_eq!(errors(&host), ["Configuration not found: a"]);
}

#[test]
fn page_error_before_init_is_notified() {
    let (host, _p) = setup(None);
    add(&host, "custom-command", None);
    page(&host, json!({"cmd":"pageError","message":"No form for configuration type \"docker\" yet."}));
    assert_eq!(errors(&host), ["No form for configuration type \"docker\" yet."]);
}

#[test]
fn unused_timer_is_ignored_without_session() {
    let (host, _p) = setup(None);
    Main.handle_events(&[Event::Timer(SLOW_TIMER.into())], &host.invocation());
    assert!(dialog_messages(&host).is_empty());
}
